//! The screen saver on screen: `[screensaver] name` once the idle timer reaches `[idle] blank_after`
//! (`idle::blank`), or any saver with its page's options for Reprise Settings' Preview button until the next input. Each output
//! gets a tree in `layers.saver`, above the lock screen (so Photos runs as Blank under it): a black rect
//! and what the saver draws over it, stepped by one timer at `saver::STEP_MS` (30 a second) while
//! something moves.
//!
//! Per-step cost: Starfield and Mystify hand their marks to a stroke node the GPU draws at the
//! output's resolution; the logo moves one buffer and uploads again only when its colour changes; Photos uploads a picture
//! once and then only moves the new one's opacity during the fade; Blank runs no timer.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reprisefx::{Stroke, Strokes};
use reprisekit::saver::{Kind, Mark, STEP_MS, Saver};
use reprisescene::{BufferId, CustomElement, CustomNode, Input, RectId, TreeId};
use smithay::{
    backend::renderer::gles::GlesRenderer,
    input::pointer::CursorImageStatus,
    output::Output,
    reexports::calloop::{
        RegistrationToken, channel,
        timer::{TimeoutAction, Timer},
    },
    utils::{Logical, Physical, Point, Rectangle, Scale, Size},
};

use crate::compositor::State;
use crate::glass::GlassCtx;
use crate::raster::Canvas;
use crate::wallpaper::{Missed, Wanted};
use repriseconf::config::ScreensaverConfig;

/// Input this soon after Preview starts a saver is the click that asked for it, not a wish to stop.
const PREVIEW_GRACE: Duration = Duration::from_millis(800);

#[derive(Default)]
pub struct SaverState {
    run: Option<Run>,
    generation: u64,
    /// The input being handled met a Preview, running or ended by it: its keys reach no program.
    holds_keys: bool,
}

struct Run {
    kind: Kind,
    grace_until: Option<Instant>,
    outs: Vec<Out>,
    timer: Option<RegistrationToken>,
    photos: Option<RegistrationToken>,
    photo_tx: Option<channel::Sender<Decoded>>,
    album: Album,
    /// The saver asked for; a Preview's restart keeps its options and folder.
    saver: ScreensaverConfig,
    last: Instant,
    generation: u64,
}

/// The pictures Photos shows, listed once for a run's outputs, on the first decode thread to ask.
/// An empty listing is not kept, as a drive may come later, unless its HEICs were left out.
/// Dropped with the run, it ends a listing or a decode under way.
#[derive(Default)]
struct Album(Arc<Listed>);

#[derive(Default)]
struct Listed {
    pictures: Mutex<Arc<Vec<PathBuf>>>,
    /// The order the run's outputs share, so no picture comes again on any before all have shown.
    order: Mutex<reprisefs::pictures::Shuffle>,
    /// `pictures` lacks the folder's HEICs, for want of their decoder.
    heic_left_out: AtomicBool,
    ended: AtomicBool,
}

impl Listed {
    fn under(&self, folder: &Path) -> Arc<Vec<PathBuf>> {
        let mut pictures = self.pictures.lock().unwrap_or_else(|e| e.into_inner());
        if pictures.is_empty() && !self.heic_left_out.load(Ordering::Relaxed) {
            let go_on = || !self.ended.load(Ordering::Relaxed);
            *pictures = Arc::new(reprisefs::pictures::photos_under(folder, go_on));
        }
        pictures.clone()
    }

    /// Leaves the HEICs out for the rest of the run, which without their decoder would each cost a
    /// round one of its tries. What stays.
    fn without_heic(&self) -> Arc<Vec<PathBuf>> {
        let mut pictures = self.pictures.lock().unwrap_or_else(|e| e.into_inner());
        let stays = |p: &&PathBuf| !reprisefs::pictures::is_heic(p);
        *pictures = Arc::new(pictures.iter().filter(stays).cloned().collect());
        self.heic_left_out.store(true, Ordering::Relaxed);
        pictures.clone()
    }
}

impl Drop for Album {
    fn drop(&mut self) {
        self.0.ended.store(true, Ordering::Relaxed);
    }
}

struct Decoded {
    generation: u64,
    out: usize,
    round: Round,
}

/// One decode round of [`decode_next`].
struct Round {
    /// The folder listed: the one set, or Pictures.
    folder: Option<PathBuf>,
    /// There was no picture to try, as opposed to none that decoded in time.
    empty: bool,
    /// The folder's HEICs were left out for want of their decoder.
    heic_left_out: bool,
    path: Option<PathBuf>,
    picture: Option<Canvas>,
}

struct Out {
    tree: TreeId,
    _black: RectId,
    saver: Saver,
    /// Starfield and Mystify: the marks the stroke node draws, and its commit.
    marks: Option<(SharedMarks, Rc<Strokes>)>,
    logo: Option<(BufferId, Option<usize>)>,
    shown: Option<BufferId>,
    incoming: Option<BufferId>,
    current: Option<PathBuf>,
}

/// Start `kind` with `[screensaver]`'s options on every output of the desktop's (`console::on_desk`),
/// replacing any saver running.
pub fn start(state: &mut State, kind: Kind) {
    let saver = ScreensaverConfig {
        kind,
        ..state.config.screensaver.clone()
    };
    begin(state, saver, false);
}

/// Settings' Preview: `saver` as its page holds it, until the next input after a moment.
pub fn preview(state: &mut State, saver: ScreensaverConfig) {
    begin(state, saver, true);
}

/// Under the desktop's lock Photos runs as Blank: the saver draws above the lock.
fn begin(state: &mut State, saver: ScreensaverConfig, preview: bool) {
    let kind = match saver.kind {
        Kind::Photos if state.desktop_locked() => Kind::Blank,
        kind => kind,
    };
    stop(state);
    state.saver.generation += 1;
    let generation = state.saver.generation;
    log::info!(
        "screen saver: {}{}",
        kind.name(),
        if preview { " (preview)" } else { "" }
    );
    let outputs: Vec<Output> = (state.scene.outputs().iter())
        .filter(|o| crate::console::on_desk(state, o))
        .cloned()
        .collect();
    let mut outs = Vec::new();
    for (i, o) in outputs.into_iter().enumerate() {
        let b = state.layout_box(Some(&o));
        if b.width <= 0 {
            continue;
        }
        let tree = state.scene.tree_create(state.layers.saver);
        state.scene.set_position(tree, b.x, b.y);
        let black = state
            .scene
            .rect_create(tree, (b.width, b.height), [0.0, 0.0, 0.0, 1.0]);
        let seed = generation as u32 ^ (i as u32 + 1).wrapping_mul(0x9E37_79B9);
        let scale = state.draw_scale_at(Some(&o)).max(1);
        let saver = Saver::new(
            kind,
            &saver.options,
            b.width as u32,
            b.height as u32,
            seed,
            &state.text,
        )
        .at_scale(&state.text, scale);
        let marks = matches!(kind, Kind::Starfield | Kind::Mystify).then(|| {
            let marks = Rc::new(RefCell::new(Vec::new()));
            let strokes = Rc::new(Strokes::default());
            let node = state.scene.custom_create(
                tree,
                Box::new(MarksNode {
                    ctx: state.glass.clone(),
                    marks: marks.clone(),
                    strokes: strokes.clone(),
                    extent: Size::from((b.width, b.height)),
                }),
            );
            state.scene.set_input(node, Input::Passthrough);
            (marks, strokes)
        });
        let logo = (kind == Kind::Logo).then(|| (state.scene.buffer_create(tree), None));
        outs.push(Out {
            tree,
            _black: black,
            saver,
            marks,
            logo,
            shown: None,
            incoming: None,
            current: None,
        });
    }
    state.saver.run = Some(Run {
        kind,
        grace_until: preview.then(|| Instant::now() + PREVIEW_GRACE),
        outs,
        timer: None,
        photos: None,
        photo_tx: None,
        album: Album::default(),
        saver,
        last: Instant::now(),
        generation,
    });
    if kind == Kind::Photos {
        listen_for_photos(state);
    }
    tick(state);
    state.widgets_cover_changed();
}

/// The desktop locked: running Photos turns Blank.
pub fn locked(state: &mut State) {
    if state
        .saver
        .run
        .as_ref()
        .is_some_and(|r| r.kind == Kind::Photos)
    {
        restart(state);
    }
}

/// Starts the running saver again as the same kind: a Preview with its page's options, an idle
/// saver with `[screensaver]`'s as they are now.
fn restart(state: &mut State) {
    let Some(run) = &state.saver.run else {
        return;
    };
    let preview = run.grace_until.is_some();
    let options = match preview {
        true => run.saver.clone(),
        false => state.config.screensaver.clone(),
    };
    let saver = ScreensaverConfig {
        kind: run.kind,
        ..options
    };
    begin(state, saver, preview);
}

pub fn running(state: &State) -> bool {
    state.saver.run.is_some()
}

static HIDDEN: CursorImageStatus = CursorImageStatus::Hidden;

/// The pointer an output draws: none while a saver covers the screen; the first input that stops it brings it back.
pub fn cursor<'a>(saver: &SaverState, cursor: &'a CursorImageStatus) -> &'a CursorImageStatus {
    if saver.run.is_some() { &HIDDEN } else { cursor }
}

pub fn stop(state: &mut State) {
    let Some(run) = state.saver.run.take() else {
        return;
    };
    if let Some(t) = run.timer {
        state.handle.remove(t);
    }
    if let Some(t) = run.photos {
        state.handle.remove(t);
    }
    for o in run.outs {
        state.scene.destroy(o.tree);
    }
    state.redraw_all();
    state.widgets_cover_changed();
}

/// Called before every input is handled: ends the saver, unless it is a Preview still in its grace.
pub fn activity(state: &mut State) {
    let (ends, holds_keys) = meets(state.saver.run.as_ref(), Instant::now());
    state.saver.holds_keys = holds_keys;
    if ends {
        stop(state);
    }
}

/// Whether the key being handled met a Preview, which keeps it from the focused program.
pub fn holds_keys(state: &State) -> bool {
    state.saver.holds_keys
}

/// What an input at `now` does to `run`: whether it ends it, and whether its keys are held back.
fn meets(run: Option<&Run>, now: Instant) -> (bool, bool) {
    let Some(run) = run else {
        return (false, false);
    };
    let grace = run.grace_until.is_some_and(|t| now < t);
    (!grace, run.grace_until.is_some())
}

pub fn outputs_changed(state: &mut State) {
    restart(state);
}

/// One step: move every output's saver on by the time since the last, show it, and arm the timer for the next change.
fn tick(state: &mut State) {
    let Some(run) = state.saver.run.as_mut() else {
        return;
    };
    run.timer = None;
    if state.idle.steps.screen_off {
        return;
    }
    let ms = run.last.elapsed().as_millis() as u64;
    run.last = Instant::now();
    for o in &mut run.outs {
        o.saver.advance(ms);
    }
    show(state);
    request_photos(state);
    let Some(run) = state.saver.run.as_mut() else {
        return;
    };
    let wait = match run.kind {
        Kind::Blank => None,
        Kind::Photos => run
            .outs
            .iter()
            .filter_map(|o| o.saver.photo_wait_ms())
            .min(),
        _ => Some(STEP_MS),
    };
    let Some(wait) = wait else {
        return;
    };
    let timer = Timer::from_duration(Duration::from_millis(wait));
    match state.handle.insert_source(timer, |_, _, state| {
        tick(state);
        TimeoutAction::Drop
    }) {
        Ok(t) => {
            if let Some(run) = state.saver.run.as_mut() {
                run.timer = Some(t);
            }
        }
        Err(e) => log::warn!("screen saver timer: {}", e.error),
    }
}

fn show(state: &mut State) {
    let Some(mut run) = state.saver.run.take() else {
        return;
    };
    let scene = &mut state.scene;
    for o in &mut run.outs {
        if let Some((marks, strokes)) = &o.marks {
            *marks.borrow_mut() = o.saver.marks();
            strokes.changed();
        }
        if let Some((buf, uploaded)) = &mut o.logo {
            let color = o.saver.logo_color();
            if *uploaded != color
                && let Some(word) = o.saver.logo()
            {
                crate::output::upload_scaled(scene, *buf, &word, o.saver.scale());
                *uploaded = color;
            }
            if let Some((x, y)) = o.saver.logo_at() {
                scene.set_position(*buf, x, y);
            }
        }
        if o.shown.is_some() || o.incoming.is_some() {
            match (o.saver.photo_fade(), o.incoming) {
                (Some(level), Some(buf)) => scene.set_opacity(buf, level),
                (None, Some(buf)) => {
                    scene.set_opacity(buf, 1.0);
                    if let Some(old) = o.shown.replace(buf) {
                        scene.destroy(old);
                    }
                    o.incoming = None;
                }
                _ => {}
            }
        }
    }
    state.saver.run = Some(run);
    state.redraw_all();
}

type SharedMarks = Rc<RefCell<Vec<Mark>>>;

/// Starfield's or Mystify's marks over one output, in logical units from the tree's corner.
struct MarksNode {
    ctx: Rc<GlassCtx>,
    marks: SharedMarks,
    strokes: Rc<Strokes>,
    extent: Size<i32, Logical>,
}

impl CustomNode<GlesRenderer> for MarksNode {
    fn size(&self) -> Size<i32, Logical> {
        self.extent
    }

    /// Strokes blend over the black rect under them and read no texture.
    fn reads_beneath(&self, _scale: f64) -> Option<Vec<Rectangle<i32, Logical>>> {
        Some(Vec::new())
    }

    fn elements(
        &self,
        renderer: &mut GlesRenderer,
        location: Point<f64, Physical>,
        scale: Scale<f64>,
        alpha: f32,
    ) -> Vec<CustomElement<GlesRenderer>> {
        let Some(fx) = self.ctx.stroke_fx(renderer) else {
            return Vec::new();
        };
        let geometry = Rectangle::new(
            location.to_i32_round(),
            self.extent.to_f64().to_physical(scale).to_i32_round(),
        );
        let strokes = to_physical(
            &self.marks.borrow(),
            scale,
            location - geometry.loc.to_f64(),
        );
        vec![CustomElement::new(
            self.strokes.element(&fx, geometry, &strokes, alpha),
        )]
    }
}

/// `marks` (logical) as strokes in physical pixels from the element's corner, which lies `shift`
/// before the node's own.
fn to_physical(marks: &[Mark], scale: Scale<f64>, shift: Point<f64, Physical>) -> Vec<Stroke> {
    let (sx, sy) = (scale.x as f32, scale.y as f32);
    let (dx, dy) = (shift.x as f32, shift.y as f32);
    let at = |p: (f32, f32)| [p.0 * sx + dx, p.1 * sy + dy];
    marks
        .iter()
        .map(|m| {
            let c = |v: u8| f32::from(v) / 255.0;
            let color = [c(m.color.r), c(m.color.g), c(m.color.b), 1.0];
            if m.from == m.to {
                return Stroke::dot(at(m.from), m.width * sx, color);
            }
            Stroke {
                from: at(m.from),
                to: at(m.to),
                width: m.width * sx,
                color,
            }
        })
        .collect()
}

fn listen_for_photos(state: &mut State) {
    let (tx, rx) = channel::channel::<Decoded>();
    let inserted = state.handle.insert_source(rx, |event, _, state| {
        let channel::Event::Msg(d) = event else {
            return;
        };
        let Some(run) = state.saver.run.as_mut() else {
            return;
        };
        if run.generation != d.generation {
            return;
        }
        let Some(o) = run.outs.get_mut(d.out) else {
            return;
        };
        let Some(picture) = d.round.picture else {
            if let Some(t) = run.timer.take() {
                state.handle.remove(t);
            }
            // Advances by the round's own time while still asked, which no hold counts.
            tick(state);
            let Some(run) = state.saver.run.as_mut() else {
                return;
            };
            let Some(o) = run.outs.get_mut(d.out) else {
                return;
            };
            o.saver.photo_missed();
            if let Some(t) = run.timer.take() {
                state.handle.remove(t);
            }
            tick(state);
            let Some(o) = (state.saver.run.as_mut()).and_then(|r| r.outs.get_mut(d.out)) else {
                return;
            };
            if !d.round.empty || o.current.is_some() {
                log::info!("screen saver: no picture decoded this round");
                return;
            }
            log::info!("screen saver: no pictures to show");
            if d.round.heic_left_out {
                o.saver.no_heic_decoder(&state.text);
            } else {
                let folder = d.round.folder.map(|f| f.display().to_string());
                o.saver.no_photos(&state.text, folder.as_deref());
            }
            if let (Some(note), Some((x, y))) = (o.saver.note(), o.saver.note_at()) {
                let buf = state.scene.buffer_create(o.tree);
                crate::output::upload_scaled(&mut state.scene, buf, note, o.saver.scale());
                state.scene.set_position(buf, x, y);
                if let Some(old) = o.shown.replace(buf) {
                    state.scene.destroy(old);
                }
            }
            state.redraw_all();
            return;
        };
        o.current = d.round.path;
        o.saver.photo_shown_by_host();
        let buf = state.scene.buffer_create(o.tree);
        crate::output::upload_scaled(&mut state.scene, buf, &picture, o.saver.scale());
        state.scene.set_opacity(buf, 0.0);
        if let Some(old) = o.incoming.replace(buf) {
            state.scene.destroy(old);
        }
        if let Some(t) = run.timer.take() {
            state.handle.remove(t);
        }
        run.last = Instant::now();
        tick(state);
    });
    match inserted {
        Ok(t) => {
            if let Some(run) = state.saver.run.as_mut() {
                run.photos = Some(t);
                run.photo_tx = Some(tx);
            }
        }
        Err(e) => log::warn!("screen saver photos: {}", e.error),
    }
}

fn request_photos(state: &mut State) {
    let Some(run) = state.saver.run.as_mut() else {
        return;
    };
    let folder = run.saver.folder.clone();
    let Some(tx) = run.photo_tx.clone() else {
        return;
    };
    for (i, o) in run.outs.iter_mut().enumerate() {
        if !o.saver.take_photo_request() {
            continue;
        }
        let (w, h) = o.saver.size();
        let s = o.saver.scale() as u32;
        let (w, h) = (w * s, h * s);
        let current = o.current.clone();
        let (tx, folder, generation) = (tx.clone(), folder.clone(), run.generation);
        let album = run.album.0.clone();
        let spawned = std::thread::Builder::new()
            .name("saver-photo".into())
            .spawn(move || {
                let round = decode_next(&album, folder.as_deref(), current.as_deref(), w, h);
                let _ = tx.send(Decoded {
                    generation,
                    out: i,
                    round,
                });
            });
        if let Err(e) = spawned {
            log::warn!("screen saver photos: no decode thread: {e}");
        }
    }
}

/// On a thread: pick the picture after `current` under `folder` (Pictures when None) in `album`'s
/// random order and decode it fitted to `w` x `h`. A file that does not decode is skipped, up to 8
/// tries within one [`DECODE_DEADLINE`](reprisekit::wallpaper::DECODE_DEADLINE), and every HEIC
/// once one finds its decoder missing.
fn decode_next(
    album: &Listed,
    folder: Option<&Path>,
    current: Option<&Path>,
    w: u32,
    h: u32,
) -> Round {
    let folder = folder
        .map(Path::to_path_buf)
        .or_else(|| reprisefs::places::user_dir("PICTURES", "Pictures"));
    let mut list = folder
        .as_deref()
        .map(|f| album.under(f))
        .unwrap_or_default();
    let (path, picture) = pick_fitted(
        &mut list,
        album,
        current,
        reprisekit::wallpaper::DECODE_DEADLINE,
        |path, wanted| crate::wallpaper::load_fit(path, w, h, wanted),
    );
    Round {
        folder,
        empty: list.is_empty(),
        heic_left_out: album.heic_left_out.load(Ordering::Relaxed),
        path,
        picture,
    }
}

/// The first of up to 8 picks of `album`'s order from `list` after `current` that `load` decodes,
/// given what is left of `budget` as its deadline and the run's end as its stop; no try starts with
/// under a second left or after that end. The HEICs leave `list` and `album` once their decoder is
/// missing.
fn pick_fitted(
    list: &mut Arc<Vec<PathBuf>>,
    album: &Listed,
    current: Option<&Path>,
    budget: Duration,
    mut load: impl FnMut(&Path, Wanted) -> Result<Canvas, Missed>,
) -> (Option<PathBuf>, Option<Canvas>) {
    let by = Instant::now() + budget;
    let ended = || album.ended.load(Ordering::Relaxed);
    for _ in 0..list.len().min(8) {
        let left = by.saturating_duration_since(Instant::now());
        if left < Duration::from_secs(1) || ended() {
            break;
        }
        let picked = (album.order.lock().unwrap_or_else(|e| e.into_inner())).next(
            list,
            current,
            reprisefs::pictures::roll(),
        );
        let Some(path) = picked else {
            break;
        };
        let wanted = Wanted {
            deadline: left,
            stop: &ended,
        };
        match load(&path, wanted) {
            Ok(picture) => return (Some(path), Some(picture)),
            Err(Missed::NoHeicDecoder) => *list = album.without_heic(),
            Err(Missed::Undecoded) => {}
        }
    }
    (None, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::input::pointer::CursorIcon;

    #[test]
    fn a_run_lists_its_pictures_once_there_are_any_and_stops_listing_when_it_ends() {
        let folder = crate::harness::scratch().join("saver-album");
        let album = Album::default();
        assert!(album.0.under(&folder).is_empty());
        std::fs::create_dir_all(&folder).unwrap();
        let a = folder.join("a.png");
        std::fs::write(&a, b"").unwrap();
        assert_eq!(
            *album.0.under(&folder),
            std::slice::from_ref(&a),
            "asked again"
        );
        std::fs::write(folder.join("b.png"), b"").unwrap();
        assert_eq!(*album.0.under(&folder), [a], "the first pictures stay");

        let album = Album::default();
        let listed = album.0.clone();
        drop(album);
        assert!(listed.under(&folder).is_empty(), "no folder is read");
    }

    #[test]
    fn photo_tries_share_one_deadline() {
        let mut list = Arc::new((0..8).map(|i| format!("{i}.jxl").into()).collect());
        let album = Listed::default();
        let mut given = Vec::new();
        let budget = Duration::from_millis(2500);
        let picked = pick_fitted(&mut list, &album, None, budget, |_, wanted| {
            given.push(wanted.deadline);
            std::thread::sleep(Duration::from_millis(800));
            Err(Missed::Undecoded)
        });
        assert_eq!(picked, (None, None));
        assert_eq!(given.len(), 2, "two tries fit in 2.5 s: {given:?}");
        assert!(given[0] <= budget && given[1] < given[0], "{given:?}");
        let mut tries = 0;
        let picked = pick_fitted(&mut list, &album, None, budget, |_, _| {
            tries += 1;
            match tries {
                3 => Ok(Canvas::new(1, 1)),
                _ => Err(Missed::Undecoded),
            }
        });
        assert_eq!(tries, 3);
        assert!(picked.0.is_some() && picked.1.is_some());
    }

    #[test]
    fn the_runs_end_stops_the_decode_under_way_and_the_round() {
        let mut list = Arc::new((0..8).map(|i| format!("{i}.tif").into()).collect());
        let album = Album::default();
        let listed = album.0.clone();
        let mut run = Some(album);
        let mut tries = 0;
        let budget = Duration::from_secs(60);
        let picked = pick_fitted(&mut list, &listed, None, budget, |_, wanted| {
            tries += 1;
            assert!(!(wanted.stop)());
            run.take();
            assert!((wanted.stop)());
            Err(Missed::Undecoded)
        });
        assert_eq!((picked, tries), ((None, None), 1));
    }

    #[test]
    fn a_missing_heic_decoder_costs_one_try_and_the_run_goes_on_without_heics() {
        let heics = (0..50).map(|i| PathBuf::from(format!("{i}.HEIC")));
        let all: Vec<PathBuf> = heics.chain(["a.jpg".into()]).collect();
        let album = Listed::default();
        for round in 0..20 {
            let mut list = Arc::new(all.clone());
            *album.pictures.lock().unwrap() = list.clone();
            let load = |p: &Path, _: Wanted| match p.ends_with("a.jpg") {
                true => Ok(Canvas::new(1, 1)),
                false => Err(Missed::NoHeicDecoder),
            };
            let (path, _) = pick_fitted(&mut list, &album, None, Duration::from_secs(60), load);
            assert_eq!(path, Some("a.jpg".into()), "round {round}");
        }
        *album.pictures.lock().unwrap() = Arc::new(all);
        album.without_heic();
        assert_eq!(**album.pictures.lock().unwrap(), [PathBuf::from("a.jpg")]);
    }

    #[test]
    fn a_run_shows_every_picture_before_one_comes_again_past_one_that_does_not_decode() {
        let all: Vec<PathBuf> = (0..6).map(|i| PathBuf::from(format!("{i}.jxl"))).collect();
        let (mut list, album) = (Arc::new(all.clone()), Listed::default());
        let budget = Duration::from_secs(60);
        let mut current: Option<PathBuf> = None;
        for round in 0..5 {
            let mut shown: Vec<PathBuf> = (0..5)
                .map(|_| {
                    let load = |p: &Path, _: Wanted| match p == all[2] {
                        true => Err(Missed::Undecoded),
                        false => Ok(Canvas::new(1, 1)),
                    };
                    let (path, _) =
                        pick_fitted(&mut list, &album, current.as_deref(), budget, load);
                    assert_ne!(path, current, "round {round}: never twice in a row");
                    current = path;
                    current.clone().expect("a picture decodes")
                })
                .collect();
            shown.sort();
            shown.dedup();
            assert_eq!(shown.len(), 5, "round {round}: each good picture once");
        }
    }

    fn running(kind: Kind) -> SaverState {
        SaverState {
            run: Some(Run {
                kind,
                grace_until: None,
                outs: Vec::new(),
                timer: None,
                photos: None,
                photo_tx: None,
                album: Album::default(),
                saver: ScreensaverConfig::default(),
                last: Instant::now(),
                generation: 1,
            }),
            generation: 1,
            holds_keys: false,
        }
    }

    #[test]
    fn a_folder_of_heics_without_their_decoder_is_listed_once_and_names_the_library() {
        let folder = crate::harness::scratch().join("saver-heics");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.heic"), b"").unwrap();
        let album = Listed::default();
        let mut list = album.under(&folder);
        let budget = Duration::from_secs(60);
        let picked = pick_fitted(&mut list, &album, None, budget, |_, _| {
            Err(Missed::NoHeicDecoder)
        });
        assert_eq!(picked, (None, None));
        assert!(list.is_empty());
        std::fs::write(folder.join("b.jpg"), b"").unwrap();
        assert!(album.under(&folder).is_empty(), "not read again");
        let round = decode_next(&album, Some(&folder), None, 8, 6);
        assert!(round.empty && round.heic_left_out);
    }

    #[test]
    fn a_round_that_left_the_heics_out_says_what_to_install() {
        let mut h = photos_harness();
        start(&mut h.state, Kind::Photos);
        let note = |s: &State| Some(s.saver.run.as_ref()?.outs[0].saver.note()?.pixels.clone());
        h.until("the empty folder's line", |s| note(s).is_some());
        let options = &h.state.config.screensaver.options;
        let mut says = Saver::new(Kind::Photos, options, 800, 600, 1, &h.state.text);
        says.no_heic_decoder(&h.state.text);
        let want = says.note().map(|n| n.pixels.clone());
        assert_ne!(note(&h.state), want);
        let run = h.state.saver.run.as_ref().unwrap();
        let round = Round {
            folder: None,
            empty: true,
            heic_left_out: true,
            path: None,
            picture: None,
        };
        let decoded = Decoded {
            generation: run.generation,
            out: 0,
            round,
        };
        run.photo_tx.as_ref().unwrap().send(decoded).unwrap();
        h.until("the line on HEICs", |s| note(s) == want);
    }

    fn photos_harness() -> crate::harness::Harness {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 800, 600);
        let folder = crate::harness::scratch().join("saver-photos");
        std::fs::create_dir_all(&folder).unwrap();
        h.state.config.screensaver.folder = Some(folder);
        h
    }

    fn kind(h: &crate::harness::Harness) -> Option<Kind> {
        h.state.saver.run.as_ref().map(|r| r.kind)
    }

    #[test]
    fn photos_with_an_empty_folder_show_a_line_saying_so() {
        let mut h = photos_harness();
        start(&mut h.state, Kind::Photos);
        let noted = |h: &crate::harness::Harness| {
            let outs = h
                .state
                .saver
                .run
                .as_ref()
                .map(|r| &r.outs[..])
                .unwrap_or(&[]);
            !outs.is_empty()
                && outs
                    .iter()
                    .all(|o| o.saver.note().is_some() && o.shown.is_some())
        };
        for _ in 0..250 {
            if noted(&h) {
                break;
            }
            h.run_for(20);
        }
        assert!(
            noted(&h),
            "each output shows the line instead of plain black"
        );
    }

    #[test]
    fn a_round_without_a_picture_keeps_the_photo_on_screen() {
        let mut h = photos_harness();
        let folder = crate::harness::scratch().join("saver-photos-broken");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("broken.jpg"), b"no picture").unwrap();
        h.state.config.screensaver.folder = Some(folder.clone());
        start(&mut h.state, Kind::Photos);
        let run = h.state.saver.run.as_ref().unwrap();
        let (tx, generation) = (run.photo_tx.clone().unwrap(), run.generation);
        let send = |round| {
            tx.send(Decoded {
                generation,
                out: 0,
                round,
            })
            .unwrap()
        };
        let shown = folder.join("shown.jpg");
        send(Round {
            folder: Some(folder.clone()),
            empty: false,
            heic_left_out: false,
            path: Some(shown.clone()),
            picture: Some(Canvas::new(800, 600)),
        });
        h.until("the photo", |s| {
            s.saver
                .run
                .as_ref()
                .is_some_and(|r| r.outs[0].current.is_some())
        });
        let out = |h: &crate::harness::Harness| {
            let o = &h.state.saver.run.as_ref().unwrap().outs[0];
            (
                [o.shown, o.incoming],
                o.current.clone(),
                o.saver.note().is_some(),
            )
        };
        let (before, _, _) = out(&h);
        for empty in [false, true] {
            send(Round {
                folder: Some(folder.clone()),
                empty,
                heic_left_out: false,
                path: None,
                picture: None,
            });
            h.wait_out(60);
            let (after, current, noted) = out(&h);
            assert!(!noted, "empty {empty}: no line over a photo");
            assert_eq!(
                current,
                Some(shown.clone()),
                "empty {empty}: the photo stays"
            );
            assert!(
                after.iter().flatten().all(|b| before.contains(&Some(*b))),
                "empty {empty}: no buffer replaces the photo's"
            );
        }
    }

    #[test]
    fn a_slow_round_without_a_picture_waits_one_hold_before_the_next() {
        let mut h = photos_harness();
        h.state.config.screensaver.options.photo_seconds = 3;
        start(&mut h.state, Kind::Photos);
        let run = h.state.saver.run.as_mut().unwrap();
        run.last -= Duration::from_secs(15);
        h.until("the empty folder's round", |s| {
            s.saver
                .run
                .as_ref()
                .is_some_and(|r| r.outs[0].saver.note().is_some())
        });
        let wait = h.state.saver.run.as_ref().unwrap().outs[0]
            .saver
            .photo_wait_ms();
        assert!(
            wait.is_some_and(|ms| ms > 2000),
            "the next round is one 3 s hold away, not asked at once: {wait:?}"
        );
    }

    #[test]
    fn preview_shows_the_photos_of_the_folder_it_was_given() {
        let mut h = photos_harness();
        let pending = crate::harness::scratch().join("saver-preview-pending");
        std::fs::create_dir_all(&pending).unwrap();
        let picture = pending.join("one.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 40, 40, 255]))
            .save(&picture)
            .unwrap();
        let saver = ScreensaverConfig {
            kind: Kind::Photos,
            folder: Some(pending),
            ..h.state.config.screensaver.clone()
        };
        preview(&mut h.state, saver);
        h.until("the given folder's photo", |s| {
            s.saver
                .run
                .as_ref()
                .is_some_and(|r| r.outs[0].current.as_ref() == Some(&picture))
        });
    }

    #[test]
    fn an_output_change_starts_an_idle_saver_again_with_the_settings_now_and_a_preview_with_its_own()
     {
        let mut h = photos_harness();
        let folder = |h: &crate::harness::Harness| {
            (h.state.saver.run.as_ref()).and_then(|r| r.saver.folder.clone())
        };
        start(&mut h.state, Kind::Starfield);
        let moved = crate::harness::scratch().join("saver-photos-moved");
        h.state.config.screensaver.folder = Some(moved.clone());
        outputs_changed(&mut h.state);
        assert_eq!(kind(&h), Some(Kind::Starfield));
        assert_eq!(
            folder(&h),
            Some(moved),
            "the idle saver reads the folder set now"
        );
        let page = crate::harness::scratch().join("saver-photos-page");
        let saver = ScreensaverConfig {
            kind: Kind::Starfield,
            folder: Some(page.clone()),
            ..h.state.config.screensaver.clone()
        };
        preview(&mut h.state, saver);
        outputs_changed(&mut h.state);
        assert_eq!(
            folder(&h),
            Some(page),
            "the Preview keeps its page's folder"
        );
    }

    #[test]
    fn photos_started_under_the_lock_show_blank() {
        let mut h = photos_harness();
        crate::lockview::lock(&mut h.state);
        start(&mut h.state, Kind::Photos);
        assert_eq!(kind(&h), Some(Kind::Blank));
    }

    #[test]
    fn the_lock_turns_running_photos_blank() {
        let mut h = photos_harness();
        start(&mut h.state, Kind::Photos);
        assert_eq!(kind(&h), Some(Kind::Photos));
        crate::lockview::lock(&mut h.state);
        assert_eq!(
            kind(&h),
            Some(Kind::Blank),
            "no picture shows above the lock"
        );
        start(&mut h.state, Kind::Starfield);
        assert_eq!(
            kind(&h),
            Some(Kind::Starfield),
            "the other savers show no files"
        );
    }

    #[test]
    fn marks_reach_physical_pixels_at_the_output_scale_and_stars_snap() {
        use reprisekit::theme::Color;
        let m = Mark {
            from: (10.0, 20.0),
            to: (30.0, 20.0),
            width: 2.0,
            color: Color::rgb(255, 0, 51),
        };
        let s = to_physical(&[m], Scale::from(2.0), Point::from((0.5, -0.25)));
        assert_eq!(
            s,
            vec![Stroke {
                from: [20.5, 39.75],
                to: [60.5, 39.75],
                width: 4.0,
                color: [1.0, 0.0, 0.2, 1.0],
            }]
        );
        let star = Mark { to: m.from, ..m };
        assert_eq!(
            to_physical(&[star], Scale::from(1.5), Point::from((0.0, 0.0)))[0],
            Stroke::dot([15.0, 30.0], 3.0, [1.0, 0.0, 0.2, 1.0]),
            "a star is a dot on whole pixels"
        );
    }

    #[test]
    fn a_window_under_starfield_or_mystify_asks_no_frames_until_it_stops() {
        use crate::harness::{Harness, TestClient, Toplevel};
        fn asks(h: &mut Harness, c: &mut TestClient, t: Toplevel) -> bool {
            crate::backend::take_asks();
            h.draw_self(c, t, 0xff40_4040);
            (crate::backend::take_asks().iter())
                .any(|(_, a)| matches!(a, crate::backend::Ask::Commit(_)))
        }
        let mut h = Harness::new();
        h.output("TEST-1", 800, 600);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "printer", 200, 100);
        for kind in [Kind::Starfield, Kind::Mystify] {
            start(&mut h.state, kind);
            assert!(!asks(&mut h, &mut c, t), "under {kind:?}");
            stop(&mut h.state);
            assert!(asks(&mut h, &mut c, t), "after {kind:?} stops");
        }
    }

    #[test]
    fn a_running_saver_hides_the_pointer_and_its_end_shows_it() {
        let arrow = CursorImageStatus::Named(CursorIcon::Default);
        assert!(matches!(
            cursor(&running(Kind::Starfield), &arrow),
            CursorImageStatus::Hidden
        ));
        assert!(matches!(
            cursor(&SaverState::default(), &arrow),
            CursorImageStatus::Named(CursorIcon::Default)
        ));
    }

    #[test]
    fn a_preview_holds_keys_through_its_grace_and_the_input_that_ends_it() {
        let now = Instant::now();
        let mut preview = running(Kind::Logo);
        preview.run.as_mut().unwrap().grace_until = Some(now + PREVIEW_GRACE);
        let run = preview.run.as_ref();
        assert_eq!(
            meets(run, now),
            (false, true),
            "in the grace: kept up, keys held"
        );
        assert_eq!(
            meets(run, now + PREVIEW_GRACE),
            (true, true),
            "after it: ended, keys held"
        );
        let idle = running(Kind::Logo);
        assert_eq!(
            meets(idle.run.as_ref(), now),
            (true, false),
            "an idle saver passes its keys"
        );
        assert_eq!(meets(None, now), (false, false));
    }
}
