//! `org.freedesktop.impl.portal.Screenshot` version 3: every output at its place in
//! the layout, the output or window picked in the share dialog for an interactive call or a
//! Window target, the area dragged in the compositor's region select for an Area target, or the
//! focused window for an Active Window target, as a PNG returned as a `file://` URI. A pick or a
//! drag is the consent; the rest ask through the Access prompt unless the frontend's permission
//! store settled it ([`plan`]). The files are a hand-over to the app, kept in the runtime dir for
//! `KEEP` up to `MAX_KEPT_BYTES`. Only an interactive call's share dialog waits: the seconds its
//! Delay box sets after Take, the box starting at `[screenshot] delay` ([`offers_delay`]). A wait
//! that ends with the desktop locked takes nothing. PickColor opens the compositor's colour picker
//! and needs no prompt; the click is the consent.

use crate::stills::{Output, grab, grab_framed};
use crate::wayland::{Target, Wayland};
use reprisekit::controls::colorpick::Still;
use reprisekit::raster::Rect;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime};
use zbus::{ObjectPath, OwnedVariant, Variant};

/// Long enough for an app that reads the file only when it sends it, as a chat attaches on send.
const KEEP: Duration = Duration::from_secs(60 * 60);
/// The most bytes the kept screenshots may hold: the runtime dir is a small tmpfs.
const MAX_KEPT_BYTES: u64 = 256 << 20;
/// Screenshot's `target` values; AvailableTargets is the union of those served.
const TARGET_SCREEN: u32 = 1;
const TARGET_WINDOW: u32 = 2;
const TARGET_AREA: u32 = 4;
const TARGET_ACTIVE_WINDOW: u32 = 8;
const AVAILABLE_TARGETS: u32 = TARGET_SCREEN | TARGET_WINDOW | TARGET_AREA | TARGET_ACTIVE_WINDOW;

/// The most pixels a desktop picture may have: 256 MiB of ARGB, two 8K outputs side by side.
const MAX_PIXELS: u64 = 1 << 26;

pub struct Screenshot {
    pub frontend: crate::Frontend,
    pub link: Option<crate::inputlink::Link>,
    pub ask: Ask,
    /// The desktop's lock, as the Inhibit monitor follows it.
    pub lock: crate::inhibit::Shared,
}

/// The permit dialog, [`crate::permit::ask`] outside tests.
pub type Ask = fn(
    crate::permit::Kind,
    &str,
    Vec<String>,
    bool,
    Option<String>,
    Arc<AtomicBool>,
) -> crate::permit::Answer;

#[zbus::interface(name = "org.freedesktop.impl.portal.Screenshot")]
impl Screenshot {
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        3
    }

    #[zbus(property)]
    fn available_targets(&self) -> u32 {
        AVAILABLE_TARGETS
    }

    async fn screenshot(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        handle: ObjectPath<'_>,
        app_id: String,
        parent_window: String,
        options: HashMap<String, Variant<'_>>,
        #[zbus(object_server)] server: &zbus::ObjectServer,
    ) -> zbus::fdo::Result<(u32, HashMap<String, OwnedVariant>)> {
        let asker = self.frontend.check(&hdr).await?;
        log::info!("Screenshot for {app_id:?}");
        let request = crate::Served::new(server, &handle, &asker, &app_id).await?;
        let answer = self
            .shoot(&request, &app_id, &parent_window, &options)
            .await;
        request.end().await;
        Ok(answer)
    }

    async fn pick_color(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        handle: ObjectPath<'_>,
        app_id: String,
        _parent_window: String,
        _options: HashMap<String, Variant<'_>>,
        #[zbus(object_server)] server: &zbus::ObjectServer,
    ) -> zbus::fdo::Result<(u32, HashMap<String, OwnedVariant>)> {
        let asker = self.frontend.check(&hdr).await?;
        log::info!("PickColor for {app_id:?}");
        let request = crate::Served::new(server, &handle, &asker, &app_id).await?;
        let pick = crate::inputlink::live(&self.link).and_then(|l| l.pick_color(&app_id));
        let answer = match pick {
            Some(pick) => picked(heard(&request, &pick).await),
            None => {
                log::warn!("PickColor: the compositor has no colour picker");
                (crate::RESPONSE_OTHER, HashMap::new())
            }
        };
        request.end().await;
        Ok(answer)
    }
}

impl Screenshot {
    /// The answer to a Screenshot call, `request` served throughout: cancelled once it closes.
    async fn shoot(
        &self,
        request: &crate::Served<'_>,
        app_id: &str,
        parent_window: &str,
        options: &HashMap<String, Variant<'_>>,
    ) -> (u32, HashMap<String, OwnedVariant>) {
        let plan = match plan(options) {
            Ok(p) => p,
            Err(e) => {
                log::info!("Screenshot for {app_id:?}: {e}");
                return (crate::RESPONSE_OTHER, HashMap::new());
            }
        };
        let delay = match offers_delay(&plan, options) {
            true => Some(blocking::unblock(|| repriseconf::current().screenshot.delay).await),
            false => None,
        };
        let chosen = self
            .choose(plan, request, app_id, parent_window, delay)
            .await;
        let (shot, wait) = match chosen {
            _ if request.closed() => {
                log::info!("Screenshot for {app_id:?} closed");
                return (crate::RESPONSE_CANCELLED, HashMap::new());
            }
            Ok(Some(chosen)) => chosen,
            Ok(None) => {
                log::info!("Screenshot for {app_id:?} denied");
                return (crate::RESPONSE_CANCELLED, HashMap::new());
            }
            Err(e) => {
                log::warn!("Screenshot: {e}");
                return (crate::RESPONSE_OTHER, HashMap::new());
            }
        };
        if wait > 0 {
            let waited = async {
                async_io::Timer::after(Duration::from_secs(wait.into())).await;
                Some(())
            };
            if futures_lite::future::or(waited, closed(request))
                .await
                .is_none()
            {
                log::info!("Screenshot for {app_id:?} closed during its delay");
                return (crate::RESPONSE_CANCELLED, HashMap::new());
            }
            if self.lock.known_locked() {
                log::info!("Screenshot for {app_id:?}: the desktop locked during its delay");
                return (crate::RESPONSE_CANCELLED, HashMap::new());
            }
        }
        if request.closed() {
            log::info!("Screenshot for {app_id:?} closed");
            return (crate::RESPONSE_CANCELLED, HashMap::new());
        }
        // Lock mode may have begun since the pick.
        let desk =
            crate::inputlink::live(&self.link).and_then(crate::inputlink::Link::lock_mode_screens);
        if let Shot::Of(t) = &shot
            && let Some(t) = crate::off_desk([t], desk.as_deref())
        {
            log::info!("Screenshot for {app_id:?}: {t:?} shows only this computer's lock now");
            return (crate::RESPONSE_OTHER, HashMap::new());
        }
        match blocking::unblock(move || take(shot, desk.as_deref())).await {
            Ok(path) => {
                let mut r = HashMap::new();
                let uri = format!("file://{}", path.display());
                r.insert(
                    "uri".to_string(),
                    Variant::from(uri).try_to_owned().expect("string"),
                );
                (crate::RESPONSE_OK, r)
            }
            Err(e) => {
                log::warn!("Screenshot: {e}");
                (crate::RESPONSE_OTHER, HashMap::new())
            }
        }
    }

    /// What `plan` takes once the user picked it or allowed it, and the seconds to wait first:
    /// those set in the share dialog's Delay box, offered from `delay`, else 0. None for a
    /// cancel, a no or a closed `request`, Err for nothing to take.
    async fn choose(
        &self,
        plan: Plan,
        request: &crate::Served<'_>,
        app_id: &str,
        parent_window: &str,
        delay: Option<u8>,
    ) -> Result<Option<(Shot, u8)>, String> {
        let link = crate::inputlink::live(&self.link);
        let shot = match plan {
            Plan::Pick(types) => {
                let owner = self.owner(request, parent_window).await;
                let parent = owner.handle.clone();
                let id = app_id.to_string();
                let desk = link.and_then(crate::inputlink::Link::lock_mode_screens);
                let picked = request.ask(None, move |c| pick(&id, parent, c, types, delay, desk));
                return picked.await.unwrap_or(Ok(None));
            }
            Plan::Area => {
                let id = app_id.to_string();
                let name = blocking::unblock(move || crate::remotedesktop::display_name(&id)).await;
                if request.closed() {
                    return Ok(None);
                }
                match link.and_then(|l| l.pick_area(&name, app_id)) {
                    Some(p) => heard(request, &p).await.map(Shot::Area),
                    None => return Err("the compositor has no region select".into()),
                }
            }
            Plan::Desktop { ask } => {
                let denied = ask && !self.allowed(request, app_id, parent_window).await;
                (!denied).then_some(Shot::Desktop)
            }
            Plan::ActiveWindow { ask } => {
                let Some(query) = link.and_then(|l| l.active_window()) else {
                    return Err("the compositor names no active window".into());
                };
                // Asked before a prompt, which would take the focus.
                let Some(window) = query.answer().await else {
                    return Err("no window has the focus".into());
                };
                let denied = ask && !self.allowed(request, app_id, parent_window).await;
                (!denied).then_some(Shot::Of(Target::Toplevel(window)))
            }
        };
        Ok(shot.map(|s| (s, 0)))
    }

    /// The parent `parent_window` names, resolved only where a box comes up: it owns the box
    /// while held.
    async fn owner(
        &self,
        request: &crate::Served<'_>,
        parent_window: &str,
    ) -> crate::dialog::Parent {
        crate::dialog::Parent::resolve(&self.frontend, &self.link, request.handle(), parent_window)
            .await
    }

    /// Whether the user allows `app_id`'s screenshot in the Access prompt, which offers no
    /// Remember; false without a prompt once `request` is closed.
    async fn allowed(
        &self,
        request: &crate::Served<'_>,
        app_id: &str,
        parent_window: &str,
    ) -> bool {
        let owner = self.owner(request, parent_window).await;
        let parent = owner.handle.clone();
        let (id, ask) = (app_id.to_string(), self.ask);
        let asked = request.ask(None, move |cancel| {
            let kind = crate::permit::Kind::Screenshot;
            ask(kind, &id, Vec::new(), false, parent, cancel).allowed()
        });
        asked.await == Some(true)
    }
}

/// `pick`'s answer while `request` is served; None once the frontend closes it or the asker
/// leaves the bus.
async fn heard<T>(
    request: &crate::Served<'_>,
    pick: &crate::inputlink::PickHandle<T>,
) -> Option<T> {
    futures_lite::future::or(pick.answer(), closed(request)).await
}

/// None once the frontend closes the request.
async fn closed<T>(request: &crate::Served<'_>) -> Option<T> {
    while !request.closed() {
        async_io::Timer::after(Duration::from_millis(100)).await;
    }
    None
}

/// PickColor's answer to a pick of 0xRRGGBB, None for a cancel: the channels are 0-1.
fn picked(rgb: Option<u32>) -> (u32, HashMap<String, OwnedVariant>) {
    let Some(rgb) = rgb else {
        return (crate::RESPONSE_CANCELLED, HashMap::new());
    };
    let [_, r, g, b] = rgb.to_be_bytes();
    let unit = |v: u8| f64::from(v) / 255.0;
    let color = Variant::from((unit(r), unit(g), unit(b)));
    let mut out = HashMap::new();
    out.insert("color".to_string(), color.try_to_owned().expect("struct"));
    (crate::RESPONSE_OK, out)
}

/// How a Screenshot call chooses what it takes, and so where its consent comes from.
#[derive(Debug, PartialEq, Eq)]
enum Plan {
    /// The screen or window, of the `SOURCE_*` kinds, the user picks in the share picker.
    Pick(u32),
    /// The area the user drags in the compositor's region select.
    Area,
    /// Every screen (the client's in lock mode), after the Access prompt when `ask`.
    Desktop { ask: bool },
    /// The focused window, after the Access prompt when `ask`.
    ActiveWindow { ask: bool },
}

/// An interactive call picks in the share picker, and a Window target always does; an Area
/// target always drags. A Screen target or none takes every screen, and an Active Window
/// target the focused window, both asking as [`needs_consent`] says. Err for a `target` not in
/// `AVAILABLE_TARGETS`.
fn plan(options: &HashMap<String, Variant<'_>>) -> Result<Plan, String> {
    let interactive = matches!(options.get("interactive"), Some(Variant::Bool(true)));
    let ask = needs_consent(options);
    match options.get("target") {
        None if interactive => Ok(Plan::Pick(crate::SOURCE_MONITOR | crate::SOURCE_WINDOW)),
        Some(Variant::U32(TARGET_SCREEN)) if interactive => Ok(Plan::Pick(crate::SOURCE_MONITOR)),
        None | Some(Variant::U32(TARGET_SCREEN)) => Ok(Plan::Desktop { ask }),
        Some(Variant::U32(TARGET_WINDOW)) => Ok(Plan::Pick(crate::SOURCE_WINDOW)),
        Some(Variant::U32(TARGET_AREA)) => Ok(Plan::Area),
        Some(Variant::U32(TARGET_ACTIVE_WINDOW)) => Ok(Plan::ActiveWindow { ask }),
        Some(v) => Err(format!("target {v} is not served")),
    }
}

/// Whether the call's share dialog shows a Delay box, the only wait a Screenshot call makes:
/// an interactive pick. A drag, a prompt or a non-interactive Window target's pick takes the
/// picture at once.
fn offers_delay(plan: &Plan, options: &HashMap<String, Variant<'_>>) -> bool {
    let interactive = matches!(options.get("interactive"), Some(Variant::Bool(true)));
    interactive && matches!(plan, Plan::Pick(_))
}

/// What [`take`] captures.
#[derive(Debug)]
enum Shot {
    /// Every output in one picture.
    Desktop,
    Of(Target),
    /// The window with this identifier, with its frame.
    Framed(String),
    /// An area in logical layout coordinates.
    Area(Rect),
}

/// False only when the frontend already settled the `screenshot`
/// permission: a non-interactive call with `permission_store_checked`.
fn needs_consent(options: &HashMap<String, Variant<'_>>) -> bool {
    let flag = |key| matches!(options.get(key), Some(Variant::Bool(true)));
    flag("interactive") || !flag("permission_store_checked")
}

/// The screen ([`crate::on_desk`] for `desk`) or window, of the `types` kinds, the user picks for
/// `app_id`, with its frame when "Include the window frame" is ticked, and the seconds set
/// in the Delay box offered from `delay`; None on Cancel or a frontend Close, Err when no picker
/// could be shown. A window picked remembers the frame box for the next one. Blocking.
fn pick(
    app_id: &str,
    parent: Option<String>,
    cancel: Arc<AtomicBool>,
    types: u32,
    delay: Option<u8>,
    desk: Option<Vec<String>>,
) -> Result<Option<(Shot, u8)>, String> {
    let Some(turn) = crate::picker::turn(&cancel) else {
        return Ok(None);
    };
    let mut wl = Wayland::connect()?;
    let types = match wl.can_capture_toplevels() {
        true => types,
        false => types & !crate::SOURCE_WINDOW,
    };
    if types == 0 {
        return Err("the compositor captures no windows".into());
    }
    let outputs = crate::on_desk(wl.numbered_outputs(), desk.as_deref());
    let toplevels = wl.toplevels();
    let mut entries = crate::share_entries(types, &outputs, &toplevels);
    let frame =
        (wl.can_capture_framed() && entries.iter().any(|e| !e.screen)).then(frame_remembered);
    drop(wl);
    if entries.is_empty() {
        return Err("nothing to pick from".into());
    }
    crate::set_window_icons(
        &mut entries,
        &toplevels,
        &crate::app_windows(),
        crate::dialog::has_icon(),
    );
    let picked = crate::picker::pick(
        turn,
        crate::picker::Purpose::Screenshot,
        &crate::remotedesktop::display_name(app_id),
        crate::inputlink::Asks::Permission(app_id.into()),
        entries,
        None,
        delay.map_or(crate::picker::Extra::Nothing, crate::picker::Extra::Delay),
        frame,
        parent,
        cancel,
    );
    Ok(picked.map(|p| {
        let shot = match p.target {
            Target::Toplevel(id) => {
                if frame.is_some() {
                    remember_frame(p.frame);
                }
                match p.frame {
                    true => Shot::Framed(id),
                    false => Shot::Of(Target::Toplevel(id)),
                }
            }
            t => Shot::Of(t),
        };
        (shot, p.delay)
    }))
}

/// Where the Screenshot box keeps "Include the window frame" ticked: present while it is.
fn frame_path() -> Option<PathBuf> {
    Some(reprisexdg::state_home()?.join("reprise-portal/screenshot-frame"))
}

fn frame_remembered() -> bool {
    frame_path().is_some_and(|p| p.exists())
}

fn remember_frame(on: bool) {
    let Some(p) = frame_path() else { return };
    let done = match on {
        true => reprisefs::ops::write_atomic(&p, b""),
        false => match std::fs::remove_file(&p) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            r => r,
        },
    };
    if let Err(e) = done {
        log::warn!("screenshot frame choice: {}: {e}", p.display());
    }
}

/// Capture `shot` from the outputs [`crate::on_desk`] for `desk` and write it out; blocking. An
/// area leaves out the pointer that dragged it.
fn take(shot: Shot, desk: Option<&[String]>) -> Result<PathBuf, String> {
    let shot = match shot {
        Shot::Of(t) => grab(&mut Wayland::connect()?, &t, true)?,
        Shot::Framed(id) => grab_framed(&mut Wayland::connect()?, &id)?,
        Shot::Desktop => desktop(&crate::stills::capture(true, desk)?)?,
        Shot::Area(r) => area_of(&crate::stills::capture(false, desk)?, r)?,
    };
    let dir = shot_dir()?;
    let now = SystemTime::now();
    prune(&dir, now, KEEP);
    let secs = now
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (file, path) = reprisefs::ops::create_new_numbered(&dir, &format!("Screenshot {secs}.png"))
        .map_err(|e| e.to_string())?;
    if let Err(e) = write_png(file, &shot) {
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    Ok(path)
}

/// `$XDG_RUNTIME_DIR/reprise-portal/screenshots`, made 0700 when missing.
fn shot_dir() -> Result<PathBuf, String> {
    use std::os::unix::fs::DirBuilderExt;
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").ok_or("no XDG_RUNTIME_DIR")?;
    let dir = Path::new(&runtime).join("reprise-portal/screenshots");
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

/// Delete the files in `dir` last written more than `keep` before `now`, then the oldest until
/// the rest fit in [`MAX_KEPT_BYTES`].
fn prune(dir: &Path, now: SystemTime, keep: Duration) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let files = entries
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            let modified = meta.modified().ok()?;
            meta.is_file().then(|| (e.path(), modified, meta.len()))
        })
        .collect();
    for path in doomed(files, now, keep, MAX_KEPT_BYTES) {
        let _ = std::fs::remove_file(path);
    }
}

/// Which of `files` (path, last written, bytes) [`prune`] deletes: those older than `keep`, then
/// the oldest of the rest until their total is at most `cap`.
fn doomed(
    mut files: Vec<(PathBuf, SystemTime, u64)>,
    now: SystemTime,
    keep: Duration,
    cap: u64,
) -> Vec<PathBuf> {
    files.sort_by_key(|&(_, modified, _)| std::cmp::Reverse(modified));
    let mut total = 0u64;
    let mut out = Vec::new();
    for (path, modified, len) in files {
        let old = now.duration_since(modified).is_ok_and(|age| age > keep);
        if !old {
            total = total.saturating_add(len);
        }
        if old || total > cap {
            out.push(path);
        }
    }
    out
}

/// The desktop picture's size and each output's place in it: the layout's
/// bounding box at the scale of the output with the most pixels per
/// logical pixel, each place's edges rounded so neighbours meet.
fn arrange(outputs: &[(Rect, (u32, u32))]) -> ((u32, u32), Vec<Rect>) {
    let (scale, (left, top)) = frame(outputs);
    let right = outputs.iter().map(|(r, _)| r.right()).max().unwrap_or(0);
    let bottom = outputs.iter().map(|(r, _)| r.bottom()).max().unwrap_or(0);
    let at = |v: i32, origin: i32| at_scale(v - origin, scale);
    let places = outputs
        .iter()
        .map(|(r, _)| {
            let (x, y) = (at(r.x, left), at(r.y, top));
            Rect::new(x, y, at(r.right(), left) - x, at(r.bottom(), top) - y)
        })
        .collect();
    let size = (at(right, left).max(0) as u32, at(bottom, top).max(0) as u32);
    (size, places)
}

/// The desktop picture's pixels per logical pixel, the finest any output has, and the layout's
/// top-left, where it starts.
fn frame(outputs: &[(Rect, (u32, u32))]) -> (f64, (i32, i32)) {
    let scale = outputs
        .iter()
        .filter(|(r, _)| r.width > 0)
        .map(|(r, (w, _))| f64::from(*w) / f64::from(r.width))
        .fold(1.0f64, f64::max);
    let left = outputs.iter().map(|(r, _)| r.x).min().unwrap_or(0);
    let top = outputs.iter().map(|(r, _)| r.y).min().unwrap_or(0);
    (scale, (left, top))
}

fn at_scale(v: i32, scale: f64) -> i32 {
    (f64::from(v) * scale).round() as i32
}

/// Each output's layout box and still size.
fn geometry(outputs: &[Output]) -> Vec<(Rect, (u32, u32))> {
    (outputs.iter())
        .map(|o| (o.layout, (o.still.width, o.still.height)))
        .collect()
}

/// The part of the desktop picture under `area` (layout coordinates), at its scale; Err for an
/// area on no output's place.
fn area_of(outputs: &[Output], area: Rect) -> Result<Still, String> {
    let whole = desktop(outputs)?;
    let (scale, (left, top)) = frame(&geometry(outputs));
    let (x, y) = (
        at_scale(area.x - left, scale),
        at_scale(area.y - top, scale),
    );
    let r = Rect::new(
        x,
        y,
        at_scale(area.right() - left, scale) - x,
        at_scale(area.bottom() - top, scale) - y,
    )
    .intersect(&Rect::new(0, 0, whole.width as i32, whole.height as i32));
    if r.is_empty() {
        return Err(format!("the area {area:?} is on no screen"));
    }
    let mut pixels = Vec::with_capacity(r.width as usize * r.height as usize);
    for row in r.y..r.bottom() {
        let start = row as usize * whole.width as usize + r.x as usize;
        pixels.extend_from_slice(&whole.pixels[start..start + r.width as usize]);
    }
    Ok(Still {
        logical: (area.width, area.height),
        width: r.width as u32,
        height: r.height as u32,
        pixels,
    })
}

/// Every output's still drawn at its place in one picture, black between
/// them; a still of another size than its place is resampled to it.
fn desktop(outputs: &[Output]) -> Result<Still, String> {
    let ((w, h), places) = arrange(&geometry(outputs));
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(format!("no desktop picture {w}x{h}"));
    }
    let mut pixels = vec![0xff00_0000u32; w as usize * h as usize];
    for (o, place) in outputs.iter().zip(places) {
        blit(&mut pixels, (w, h), &o.still, place);
    }
    Ok(Still {
        logical: (w as i32, h as i32),
        width: w,
        height: h,
        pixels,
    })
}

/// `still` nearest-neighbour scaled into `place` of a `size` picture.
fn blit(pixels: &mut [u32], size: (u32, u32), still: &Still, place: Rect) {
    if place.width <= 0 || place.height <= 0 || still.width == 0 || still.height == 0 {
        return;
    }
    let (pw, ph) = (place.width as u64, place.height as u64);
    for dy in 0..place.height {
        let y = place.y + dy;
        if y < 0 || y >= size.1 as i32 {
            continue;
        }
        let sy = (dy as u64 * u64::from(still.height) / ph) as usize;
        for dx in 0..place.width {
            let x = place.x + dx;
            if x < 0 || x >= size.0 as i32 {
                continue;
            }
            let sx = (dx as u64 * u64::from(still.width) / pw) as usize;
            pixels[y as usize * size.0 as usize + x as usize] =
                still.pixels[sy * still.width as usize + sx];
        }
    }
}

/// `shot` as a PNG: RGB, or RGBA when a pixel is not opaque (a framed window's round corners).
fn write_png(file: impl std::io::Write, shot: &Still) -> Result<(), String> {
    let alpha = shot.pixels.iter().any(|p| p >> 24 != 0xff);
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), shot.width, shot.height);
    enc.set_color(match alpha {
        true => png::ColorType::Rgba,
        false => png::ColorType::Rgb,
    });
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    let mut data = Vec::with_capacity(shot.pixels.len() * 4);
    for px in &shot.pixels {
        let [a, r, g, b] = px.to_be_bytes();
        data.extend_from_slice(&[r, g, b]);
        if alpha {
            data.push(a);
        }
    }
    writer.write_image_data(&data).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pick_answers_with_unit_channels_and_a_cancel_with_nothing() {
        let (code, r) = picked(Some(0x0080_00ff));
        assert_eq!(code, crate::RESPONSE_OK);
        let (red, green, blue): (f64, f64, f64) = r["color"].clone().try_into().unwrap();
        assert!((red - 128.0 / 255.0).abs() < 1e-9);
        assert_eq!((green, blue), (0.0, 1.0));
        assert_eq!(r["color"].value_signature(), "(ddd)");
        assert_eq!(picked(None), (crate::RESPONSE_CANCELLED, HashMap::new()));
    }

    fn opts(pairs: &[(&str, bool)]) -> HashMap<String, Variant<'static>> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), Variant::from(*v)))
            .collect()
    }

    fn still(w: u32, h: u32, colour: u32) -> Still {
        Still {
            logical: (w as i32, h as i32),
            width: w,
            height: h,
            pixels: vec![colour; (w * h) as usize],
        }
    }

    #[test]
    fn outputs_side_by_side_sit_at_their_layout_places() {
        let (size, places) = arrange(&[
            (Rect::new(0, 0, 1920, 1080), (1920, 1080)),
            (Rect::new(1920, 200, 1280, 1024), (1280, 1024)),
        ]);
        assert_eq!(size, (3200, 1224));
        assert_eq!(
            places,
            [
                Rect::new(0, 0, 1920, 1080),
                Rect::new(1920, 200, 1280, 1024)
            ]
        );
    }

    #[test]
    fn the_picture_takes_the_finest_scale_and_starts_at_the_layouts_corner() {
        // A 4K panel at scale 2 left of a 1080p screen at scale 1.
        let (size, places) = arrange(&[
            (Rect::new(-1920, 0, 1920, 1080), (3840, 2160)),
            (Rect::new(0, 0, 1920, 1080), (1920, 1080)),
        ]);
        assert_eq!(size, (7680, 2160));
        assert_eq!(
            places,
            [Rect::new(0, 0, 3840, 2160), Rect::new(3840, 0, 3840, 2160)]
        );
        // At 1.5 the rounded edges of neighbours still meet.
        let (size, places) = arrange(&[
            (Rect::new(0, 0, 1281, 721), (1922, 1082)),
            (Rect::new(1281, 0, 1281, 721), (1922, 1082)),
        ]);
        assert_eq!(places[0].right(), places[1].x);
        assert_eq!(size.0 as i32, places[1].right());
    }

    #[test]
    fn the_desktop_picture_holds_each_output_and_black_between() {
        let outputs = [
            Output {
                layout: Rect::new(0, 0, 4, 2),
                still: still(8, 4, 0xffff_0000),
            },
            Output {
                layout: Rect::new(4, 1, 2, 2),
                still: still(2, 2, 0xff00_00ff),
            },
        ];
        let shot = desktop(&outputs).unwrap();
        assert_eq!((shot.width, shot.height), (12, 6));
        let at = |x: usize, y: usize| shot.pixels[y * 12 + x];
        assert_eq!(at(0, 0), 0xffff_0000);
        assert_eq!(at(7, 3), 0xffff_0000);
        assert_eq!(at(8, 0), 0xff00_0000, "above the second output");
        assert_eq!(at(8, 2), 0xff00_00ff);
        assert_eq!(at(11, 5), 0xff00_00ff);
        assert_eq!(at(0, 5), 0xff00_0000, "under the first output");
    }

    #[test]
    fn outputs_far_apart_in_the_layout_make_no_desktop_picture() {
        let one = |x: i32| Output {
            layout: Rect::new(x, 0, 1, 1),
            still: still(1, 1, 0xffff_ffff),
        };
        assert!(desktop(&[one(0), one(4095)]).is_ok());
        let far = desktop(&[one(0), one(1 << 26)]);
        assert!(far.is_err(), "a picture past MAX_PIXELS is refused");
    }

    #[test]
    fn pruning_deletes_only_screenshots_older_than_the_keep() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let write = |name: &str, age: u64| {
            let p = dir.path().join(name);
            let f = std::fs::File::create(&p).unwrap();
            f.set_modified(now - Duration::from_secs(age)).unwrap();
            p
        };
        let fresh = write("fresh.png", 10 * 60);
        let edge = write("edge.png", 60 * 60 - 5);
        let stale = write("stale.png", 60 * 60 + 5);
        let sub = dir.path().join("folder");
        std::fs::create_dir(&sub).unwrap();
        prune(dir.path(), now, KEEP);
        assert!(fresh.exists() && edge.exists() && sub.exists());
        assert!(!stale.exists());
    }

    #[test]
    fn pruning_keeps_the_folder_under_its_byte_cap() {
        let now = SystemTime::now();
        let file = |name: &str, age: u64, len: u64| {
            (PathBuf::from(name), now - Duration::from_secs(age), len)
        };
        let files = vec![
            file("middle.png", 20, 40),
            file("newest.png", 10, 50),
            file("oldest.png", 30, 30),
        ];
        assert_eq!(
            doomed(files.clone(), now, KEEP, 100),
            [PathBuf::from("oldest.png")]
        );
        assert_eq!(
            doomed(files.clone(), now, KEEP, 49),
            [
                PathBuf::from("newest.png"),
                PathBuf::from("middle.png"),
                PathBuf::from("oldest.png")
            ]
        );
        assert!(doomed(files, now, KEEP, 120).is_empty());
    }

    fn with_target(pairs: &[(&str, bool)], target: u32) -> HashMap<String, Variant<'static>> {
        let mut o = opts(pairs);
        o.insert("target".into(), Variant::U32(target));
        o
    }

    #[test]
    fn only_an_interactive_pick_offers_a_delay() {
        let waits = |options: HashMap<String, Variant<'static>>| {
            offers_delay(&plan(&options).unwrap(), &options)
        };
        let interactive = [("interactive", true), ("permission_store_checked", true)];
        let checked = [("permission_store_checked", true)];
        for t in [TARGET_SCREEN, TARGET_WINDOW] {
            assert!(waits(with_target(&interactive, t)), "target {t}");
        }
        assert!(waits(opts(&interactive)), "no target");
        for t in [TARGET_AREA, TARGET_ACTIVE_WINDOW] {
            assert!(
                !waits(with_target(&interactive, t)),
                "interactive target {t}"
            );
        }
        for pairs in [&[][..], &checked] {
            assert!(!waits(opts(pairs)), "non-interactive {pairs:?}");
            for t in [
                TARGET_SCREEN,
                TARGET_WINDOW,
                TARGET_AREA,
                TARGET_ACTIVE_WINDOW,
            ] {
                assert!(
                    !waits(with_target(pairs, t)),
                    "non-interactive {pairs:?} {t}"
                );
            }
        }
    }

    #[test]
    fn a_pick_or_a_drag_is_the_consent_and_the_rest_ask_unless_the_store_settled_it() {
        let both = crate::SOURCE_MONITOR | crate::SOURCE_WINDOW;
        let checked = [("permission_store_checked", true)];
        let interactive = [("interactive", true), ("permission_store_checked", true)];
        let rows = [
            (opts(&[]), Plan::Desktop { ask: true }),
            (opts(&checked), Plan::Desktop { ask: false }),
            (opts(&interactive), Plan::Pick(both)),
            (with_target(&[], TARGET_SCREEN), Plan::Desktop { ask: true }),
            (
                with_target(&checked, TARGET_SCREEN),
                Plan::Desktop { ask: false },
            ),
            (
                with_target(&interactive, TARGET_SCREEN),
                Plan::Pick(crate::SOURCE_MONITOR),
            ),
            (
                with_target(&checked, TARGET_WINDOW),
                Plan::Pick(crate::SOURCE_WINDOW),
            ),
            (
                with_target(&interactive, TARGET_WINDOW),
                Plan::Pick(crate::SOURCE_WINDOW),
            ),
            (with_target(&[], TARGET_AREA), Plan::Area),
            (with_target(&checked, TARGET_AREA), Plan::Area),
            (with_target(&interactive, TARGET_AREA), Plan::Area),
            (
                with_target(&[], TARGET_ACTIVE_WINDOW),
                Plan::ActiveWindow { ask: true },
            ),
            (
                with_target(&checked, TARGET_ACTIVE_WINDOW),
                Plan::ActiveWindow { ask: false },
            ),
            (
                with_target(&interactive, TARGET_ACTIVE_WINDOW),
                Plan::ActiveWindow { ask: true },
            ),
        ];
        for (options, want) in rows {
            assert_eq!(plan(&options), Ok(want), "{options:?}");
        }
        for unserved in [0, 16, TARGET_SCREEN | TARGET_WINDOW] {
            assert!(
                plan(&with_target(&[], unserved)).is_err(),
                "target {unserved}"
            );
        }
    }

    #[test]
    fn an_area_is_cut_from_the_desktop_picture_at_its_finest_scale() {
        // A 4x2 screen at scale 2 with a 2x2 one at scale 1 right of it, one lower.
        let outputs = [
            Output {
                layout: Rect::new(0, 0, 4, 2),
                still: still(8, 4, 0xffff_0000),
            },
            Output {
                layout: Rect::new(4, 1, 2, 2),
                still: still(2, 2, 0xff00_00ff),
            },
        ];
        let (red, blue) = (0xffff_0000, 0xff00_00ff);
        let shot = area_of(&outputs, Rect::new(3, 1, 2, 1)).unwrap();
        assert_eq!((shot.width, shot.height), (4, 2));
        assert_eq!(shot.pixels, [red, red, blue, blue, red, red, blue, blue]);
        let shot = area_of(&outputs, Rect::new(-2, 0, 3, 1)).unwrap();
        assert_eq!((shot.width, shot.height), (2, 2), "clipped to the picture");
        assert!(area_of(&outputs, Rect::new(-9, 0, 3, 1)).is_err());
    }

    /// The Screenshot answers to each of `calls` from a portal served on `bus` with `link`.
    fn answers(
        bus: &crate::lockmode::tests::Bus,
        link: Option<crate::inputlink::Link>,
        calls: &[HashMap<String, Variant<'static>>],
    ) -> Vec<u32> {
        zbus::block_on(async {
            let caller = crate::lockmode::tests::connect(bus).await;
            caller.request_name(crate::FRONTEND).await.unwrap();
            let frontend = crate::Frontend::default();
            frontend.set(caller.unique_name().map(|n| n.to_string()));
            let shots = Screenshot {
                frontend: frontend.clone(),
                link,
                ask: never_asked,
                lock: crate::inhibit::shared().0,
            };
            let portal = zbus::connection::Builder::address(bus.1.as_str())
                .serve_at(crate::PATH, shots)
                .build()
                .await
                .unwrap();
            let _ = frontend.conn.set(portal.clone());
            let dest = portal.unique_name().unwrap().to_string();
            let mut codes = Vec::new();
            for (n, options) in calls.iter().enumerate() {
                let handle = format!("{}1_1/t{n}", crate::REQUEST_PREFIX);
                let handle = ObjectPath::try_from(handle).unwrap();
                let reply = caller
                    .call_method(
                        Some(dest.as_str()),
                        crate::PATH,
                        Some("org.freedesktop.impl.portal.Screenshot"),
                        "Screenshot",
                        &(handle, "org.example.App", "", options),
                    )
                    .await
                    .unwrap();
                let (code, _): (u32, HashMap<String, OwnedVariant>) =
                    reply.body().deserialize().unwrap();
                codes.push(code);
            }
            codes
        })
    }

    #[test]
    fn a_cancelled_drag_answers_cancelled_and_no_focused_window_takes_nothing() {
        use crate::inputlink::tests::{fake_answers, link_on};
        let Some(bus) = crate::lockmode::tests::bus() else {
            eprintln!("no dbus-daemon; skipped");
            return;
        };
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        let compositor = fake_answers(theirs, None, "");
        let checked = [("permission_store_checked", true)];
        let calls = [
            with_target(&checked, TARGET_AREA),
            with_target(&checked, TARGET_ACTIVE_WINDOW),
        ];
        let codes = answers(&bus, Some(link_on(ours)), &calls);
        assert_eq!(codes, [crate::RESPONSE_CANCELLED, crate::RESPONSE_OTHER]);
        compositor.join().unwrap();
        assert_eq!(
            answers(&bus, None, &calls),
            [crate::RESPONSE_OTHER, crate::RESPONSE_OTHER],
            "without the compositor's link"
        );
    }

    fn never_asked(
        _: crate::permit::Kind,
        _: &str,
        _: Vec<String>,
        _: bool,
        _: Option<String>,
        _: Arc<AtomicBool>,
    ) -> crate::permit::Answer {
        panic!("no prompt in this test");
    }

    static FOCUSED: crate::tests::Gate = crate::tests::Gate::new();
    static ASKED_AFTER_FOCUSED: AtomicBool = AtomicBool::new(false);

    fn noted_allowed(
        _: crate::permit::Kind,
        _: &str,
        _: Vec<String>,
        _: bool,
        _: Option<String>,
        _: Arc<AtomicBool>,
    ) -> crate::permit::Answer {
        ASKED_AFTER_FOCUSED.store(true, std::sync::atomic::Ordering::SeqCst);
        crate::permit::Answer::Allow { remember: false }
    }

    #[test]
    fn a_close_while_the_focused_window_is_asked_for_shows_no_prompt_and_answers_cancelled() {
        use crate::inputlink::tests::{fake_held_window, link_on};
        let Some(bus) = crate::lockmode::tests::bus() else {
            eprintln!("no dbus-daemon; skipped");
            return;
        };
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        let compositor = fake_held_window(theirs, &FOCUSED, "w7");
        zbus::block_on(async {
            let (client, portal) = crate::tests::portal_with(&bus, |frontend| Screenshot {
                frontend,
                link: Some(link_on(ours)),
                ask: noted_allowed,
                lock: crate::inhibit::shared().0,
            })
            .await;
            let handle = format!("{}1_1/s", crate::REQUEST_PREFIX);
            let shot = zruntime::spawn({
                let (client, portal, handle) = (client.clone(), portal.clone(), handle.clone());
                async move {
                    let handle = ObjectPath::try_from(handle.as_str()).unwrap();
                    let options = with_target(&[], TARGET_ACTIVE_WINDOW);
                    let body = (handle, "org.example.App", "", options);
                    let reply = crate::tests::call_portal(
                        &client,
                        &portal,
                        "Screenshot",
                        "Screenshot",
                        &body,
                    );
                    let reply = reply.await.unwrap();
                    let (code, _): (u32, HashMap<String, OwnedVariant>) =
                        reply.body().deserialize().unwrap();
                    code
                }
            });
            assert!(
                FOCUSED.reached().await,
                "the call asks for the focused window"
            );
            let closed = crate::tests::close_request(&client, &portal, &handle).await;
            assert!(closed.is_ok(), "the Close is answered: {closed:?}");
            FOCUSED.open();
            assert_eq!(shot.await.unwrap(), crate::RESPONSE_CANCELLED);
            assert!(
                !ASKED_AFTER_FOCUSED.load(std::sync::atomic::Ordering::SeqCst),
                "no prompt comes up for the closed request"
            );
            assert!(
                !crate::tests::request_served(&portal, &handle).await,
                "no Request object stays behind"
            );
        });
        assert!(compositor.join().unwrap(), "the query is let go");
    }

    #[test]
    fn a_pick_that_shows_no_picker_answers_other_and_not_cancelled() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            eprintln!("no dbus-daemon; skipped");
            return;
        };
        let calls = [
            opts(&[("interactive", true)]),
            with_target(&[], TARGET_WINDOW),
        ];
        assert_eq!(
            answers(&bus, None, &calls),
            [crate::RESPONSE_OTHER, crate::RESPONSE_OTHER],
            "with no compositor to list screens and windows from"
        );
    }

    static ASKED_PARENT: std::sync::Mutex<Option<Option<String>>> = std::sync::Mutex::new(None);

    fn noted_parent_denied(
        _: crate::permit::Kind,
        _: &str,
        _: Vec<String>,
        _: bool,
        parent: Option<String>,
        _: Arc<AtomicBool>,
    ) -> crate::permit::Answer {
        *ASKED_PARENT.lock().unwrap() = Some(parent);
        crate::permit::Answer::Deny
    }

    #[test]
    fn an_x11_programs_prompt_is_owned_by_its_window_exported_for_its_pid() {
        use crate::inputlink::tests::{fake_x11_export, link_on};
        let Some(bus) = crate::lockmode::tests::bus() else {
            eprintln!("no dbus-daemon; skipped");
            return;
        };
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        let compositor = fake_x11_export(theirs, "abc");
        zbus::block_on(async {
            let (client, portal) = crate::tests::portal_with(&bus, |frontend| Screenshot {
                frontend,
                link: Some(link_on(ours)),
                ask: noted_parent_denied,
                lock: crate::inhibit::shared().0,
            })
            .await;
            let sender = client.unique_name().unwrap().trim_start_matches(':');
            let handle = format!("{}{}/s", crate::REQUEST_PREFIX, sender.replace('.', "_"));
            let handle = ObjectPath::try_from(handle.as_str()).unwrap();
            let body = (handle, "org.example.App", "x11:3a00007", opts(&[]));
            let reply =
                crate::tests::call_portal(&client, &portal, "Screenshot", "Screenshot", &body);
            let (code, _): (u32, HashMap<String, OwnedVariant>) =
                reply.await.unwrap().body().deserialize().unwrap();
            assert_eq!(code, crate::RESPONSE_CANCELLED);
        });
        assert_eq!(
            *ASKED_PARENT.lock().unwrap(),
            Some(Some("abc".to_string())),
            "the prompt imports the handle the compositor exported"
        );
        assert_eq!(
            compositor.join().unwrap(),
            (0x3a0_0007, std::process::id(), true),
            "the window is exported for the calling pid and let go once the call ends"
        );
    }

    #[test]
    fn only_a_store_checked_non_interactive_call_skips_the_prompt() {
        assert!(needs_consent(&opts(&[])));
        assert!(needs_consent(&opts(&[("interactive", true)])));
        assert!(needs_consent(&opts(&[("permission_store_checked", false)])));
        assert!(needs_consent(&opts(&[
            ("interactive", true),
            ("permission_store_checked", true)
        ])));
        assert!(!needs_consent(&opts(&[("permission_store_checked", true)])));
        assert!(!needs_consent(&opts(&[
            ("interactive", false),
            ("permission_store_checked", true)
        ])));
    }

    #[test]
    fn a_shot_without_a_prompt_exports_no_x11_parent() {
        use crate::inputlink::tests::{fake_compositor, link_on, put_string, request, send};
        let Some(bus) = crate::lockmode::tests::bus() else {
            eprintln!("no dbus-daemon; skipped");
            return;
        };
        let (ours, mut theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        // Names no focused window; returns the requests that came before that ask.
        let compositor = std::thread::spawn(move || {
            let input = fake_compositor(&mut theirs, 2, 14);
            let mut before = Vec::new();
            loop {
                let (object, opcode, body) = request(&mut theirs).unwrap();
                if object != input {
                    continue;
                }
                if opcode == 13 {
                    let mut none = Vec::new();
                    put_string(&mut none, "");
                    send(
                        &mut theirs,
                        u32::from_ne_bytes(body[..4].try_into().unwrap()),
                        0,
                        &none,
                    );
                    return before;
                }
                before.push(opcode);
            }
        });
        zbus::block_on(async {
            let (client, portal) = crate::tests::portal_with(&bus, |frontend| Screenshot {
                frontend,
                link: Some(link_on(ours)),
                ask: never_asked,
                lock: crate::inhibit::shared().0,
            })
            .await;
            let sender = client.unique_name().unwrap().trim_start_matches(':');
            let handle = format!("{}{}/s", crate::REQUEST_PREFIX, sender.replace('.', "_"));
            let handle = ObjectPath::try_from(handle.as_str()).unwrap();
            let options = with_target(&[("permission_store_checked", true)], TARGET_ACTIVE_WINDOW);
            let body = (handle, "org.example.App", "x11:3a00007", options);
            let reply =
                crate::tests::call_portal(&client, &portal, "Screenshot", "Screenshot", &body);
            let (code, _): (u32, HashMap<String, OwnedVariant>) =
                reply.await.unwrap().body().deserialize().unwrap();
            assert_eq!(code, crate::RESPONSE_OTHER, "no window has the focus");
        });
        assert_eq!(
            compositor.join().unwrap(),
            Vec::<u32>::new(),
            "nothing is exported before the active window is asked for"
        );
    }
}
