//! Sounds and Audio Devices: the Reprise volume control.
//!
//! One process: a tray speaker that follows the default sink, the volume popup a click on it opens, and the properties sheet Adjust Audio Properties opens. A double click, Open Volume Control and the sheet's Volume... buttons start reprise-volume, the mixer window. `--tray` starts with the sheet hidden (what the autostart entry uses); closing the sheet hides it again, only Exit in the tray menu quits.
//!
//! Each unmuted, enabled device row meters its device through a recorder only while the sheet is shown, not suspended, on its Audio page; hiding, suspending, another page or the device leaving stops it.

/// The icon size of the sheet's program list rows at the forms' text size.
fn list_icon_px(ctx: &Ctx) -> i32 {
    reprisekit::controls::listbox::icon_px(&ctx.forms().controls())
}

/// The icon size of the sheet's device rows at the forms' text size.
fn device_icon_px(ctx: &Ctx) -> i32 {
    reprisekit::controls::listbox::tall_icon_px(&ctx.forms().controls())
}

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("sound");

pub mod appicons;
mod connect;
mod mpris;
mod sheet;
mod tray;

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use repriseapp::keys::{dialog_key, sheet_input};
use repriseapp::oneshot::{self, NoticeBox};
use repriseapp::tip::Rest;
use repriseapp::{App, BTN_LEFT, Child, Ctx, Event, PointerInput, Reply, WinId};
use repriseaudio as pipewire;
use repriseaudio::meters::Meters;
use repriseconf::config::OnConnect;
use reprisekit::access::{ROOT, Tree};
use reprisekit::controls::form;
use reprisekit::controls::propsheet;
use reprisekit::controls::tooltip;
use reprisekit::controls::volumepopup::{self, VolumePopup};
use reprisekit::controls::{listbox, peakmeter};
use reprisekit::icontheme::IconCache;
use reprisekit::look::Paint;
use reprisekit::raster::{Canvas, Rect, ReportedTip};
use reprisekit::taskbar::Edge;
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;
use reprisekit::tr;

const VOLUME_CONTROL: &str = "reprise-volume";
/// What the popup's settings link starts.
const SOUND_SETTINGS: [&str; 3] = ["reprise-settings", "--page", "sound"];
const FLYOUT_WIN: WinId = WinId::named("flyout");
/// Master's icon in the popup, as the Volume Control window shows it.
const SPEAKER: &str = "audio-volume-high";
/// The device rows' meters redraw at most this often.
const METER_FRAME: Duration = Duration::from_millis(100);

#[derive(Default)]
struct Sound {
    tray: Option<reprisetray::TrayHandle>,
    msgs: Option<std::sync::mpsc::Receiver<reprisetray::Msg>>,
    snapshots: Option<pipewire::Watch>,
    snapshot: pipewire::Snapshot,
    /// What the tray item last showed: icon name, tip, mute and [`Sound::speaker_missing`].
    tray_state: Option<(Option<&'static str>, String, bool, bool)>,
    /// The icon theme has no [`tray::NO_DEVICE_BASE`], so the no-device icon is Reprise's speaker.
    speaker_missing: bool,
    /// A snapshot has arrived; until then the tray keeps its start state.
    snapped: bool,
    no_device: tray::NoDeviceHold,
    /// Built on first use: `Sheet::new` needs the icon cache, which does
    /// not exist until `repriseapp::run` has a `Ctx`.
    sheet: Option<sheet::Sheet>,
    /// The sheet was built before an event gave us a `&mut Ctx` to read
    /// the icons from, so it is drawing Reprise's own and wants rebuilding.
    iconless: bool,
    hidden: bool,
    /// `--tray` was given: the sheet starts hidden and the tray item is
    /// the only way to it, so a tray that will not start is fatal.
    tray_only: bool,
    error: NoticeBox,
    /// The renderer and forms theme the box and window are sized with:
    /// `children` and `initial_size` have no `Ctx`, so they are kept from
    /// `start` and the last event.
    dialog_text: Option<Rc<TextRenderer>>,
    forms: Theme,
    /// The client size last asked for the main window.
    asked: (i32, i32),
    gate: tray::ClickGate,
    /// The click `gate` waits on came by key, so the popup it opens shows its focus mark.
    gate_by_key: bool,
    waker: Option<repriseapp::Waker>,
    flyout: Option<Open>,
    app_icons: appicons::Resolver,
    /// The icons of the programs playing now, by `App::key`: the sheet's
    /// list and the popup's columns both show them.
    icons: BTreeMap<String, appicons::AppIcon>,
    /// Master's icon in the popup.
    speaker: Option<Canvas>,
    /// The last volume the tray wheel or the popup wrote per node. The
    /// snapshot lags a write, so while it settles this stands in for the
    /// snapshot's own volume, and a wheel burst or key repeat on either
    /// path counts on from it.
    recent: pipewire::Recent<u32, f64>,
    players: Option<reprisebus::mpris::Watch>,
    playing: mpris::Pick,
    /// `[sounds] allow_boost`, reread when the config file changes.
    boost: bool,
    /// `[sounds] on_connect`, reread with `boost`.
    on_connect: OnConnect,
    arrivals: connect::Arrivals,
    config: Option<repriseconf::ConfigWatch>,
    /// The recorders behind the device rows' meters; `None` before the event loop starts.
    meters: Option<Meters>,
    /// A recorder woke the loop: [`Sound::wake`] leaves its redraws to [`Sound::meter_reply`].
    metered: Arc<AtomicBool>,
    /// The compositor suspended the sheet's window: nothing of it shows.
    suspended: bool,
    /// When the meters last redrew the sheet.
    meters_drawn: Option<Instant>,
    /// A device row's meter light at the last draw, device px; 0 before one.
    meter_px: i32,
}

struct Open {
    at: (i32, i32),
    edge: Edge,
    popup: VolumePopup,
    /// The column whose cut name the pointer rests on, and whether its tip is up.
    tip: Option<(Rest<usize>, bool)>,
    /// The last draw asked for the next frame to move a meter.
    framed: bool,
    /// The panel the last draw laid out ([`repriseapp::Flyout::panel`]).
    panel: Option<Rect>,
    by_key: bool,
}

const TIP_DELAY: Duration = Duration::from_millis(tooltip::SHOW_MS as u64);

impl Open {
    /// The pointer moved to `at` (`None`: it left or pressed): a cut name under it starts a rest
    /// for its tip. Whether a shown tip went away, and whether one waits on ticks.
    fn rest(
        &mut self,
        lay: &volumepopup::Layout,
        ctx: &Ctx,
        at: Option<(i32, i32)>,
    ) -> (bool, bool) {
        let (was, up) = match self.tip {
            Some((r, up)) => (Some(r), up),
            None => (None, false),
        };
        let rest = at.and_then(|(x, y)| {
            let on = volumepopup::cut_name(&self.popup, &ctx.forms(), &ctx.text, lay, x, y);
            Rest::moved(was, on.map(|(i, _)| i), (x, y), up, Instant::now())
        });
        let kept = up && rest == was;
        self.tip = rest.map(|r| (r, kept));
        (up && !kept, rest.is_some() && !kept)
    }

    /// The tip that is up: the whole name under the pointer now, as a snapshot may have moved
    /// the columns.
    fn shown_tip(&self, lay: &volumepopup::Layout, ctx: &Ctx) -> Option<ReportedTip> {
        let Some((rest, true)) = self.tip else {
            return None;
        };
        let (x, y) = rest.at;
        let (_, text) = volumepopup::cut_name(&self.popup, &ctx.forms(), &ctx.text, lay, x, y)?;
        Some(ReportedTip { text, at: rest.at })
    }

    /// A tick while a tip waits: it comes up once the rest lasted [`TIP_DELAY`].
    fn tick(&mut self) -> Reply {
        match &mut self.tip {
            Some((r, up)) if !*up => {
                if r.due(Instant::now(), TIP_DELAY) {
                    *up = true;
                    Reply::redraw()
                } else {
                    Reply {
                        tick: true,
                        ..Reply::none()
                    }
                }
            }
            _ => Reply::none(),
        }
    }
}

fn interval(ctx: &Ctx) -> Duration {
    Duration::from_millis(ctx.theme.metrics.double_click_ms.max(0) as u64)
}

/// The popup's trackbar positions, on to 150 % with `boost`.
fn scale(boost: bool) -> pipewire::Scale {
    pipewire::Scale::new(volumepopup::STEPS - 1, boost)
}

/// The playback nodes louder than 100 %: what turning boost off brings back down.
fn over_full(snap: &pipewire::Snapshot) -> Vec<u32> {
    let sinks = snap.sinks.iter().map(|d| (d.id, d.volume));
    let streams = snap
        .apps
        .iter()
        .flat_map(|a| a.streams.iter().map(|s| (s.id, s.channels.volume())));
    sinks
        .chain(streams)
        .filter(|&(_, v)| v > 1.0 + 0.5 / 100.0)
        .map(|(id, _)| id)
        .collect()
}

/// What a stream is called when nobody named it, in lower case: by a player for all it plays, or by
/// a sound library.
const UNNAMED: [&str; 5] = [
    "playback",
    "playback stream",
    "audio stream",
    "audiostream",
    "playstream",
];

/// How the popup's columns and the sheet's list name `app`: its program, then what it plays, unless
/// that is [`UNNAMED`].
fn app_name(app: &pipewire::App) -> String {
    let program = without_version(&app.label);
    let named = |m: &&str| !UNNAMED.contains(&m.to_lowercase().as_str());
    match app.media.as_deref().filter(named) {
        Some(media) => tr!("apps-stream", program = program, media = media),
        None => program.to_string(),
    }
}

/// `label` without the version at its end: "VLC media player (LibVLC 3.0.24)" is VLC media player.
fn without_version(label: &str) -> &str {
    let split = label.strip_suffix(')').and_then(|l| l.rsplit_once(" ("));
    let version = |w: &str| w.starts_with(|c: char| c.is_ascii_digit()) && w.contains('.');
    match split {
        Some((name, added)) if added.rsplit(' ').next().is_some_and(version) => name,
        _ => label,
    }
}

fn pick(list: &[pipewire::Device], name: Option<&str>) -> Option<usize> {
    name.and_then(|n| list.iter().position(|d| d.name == n))
        .or_else(|| (!list.is_empty()).then_some(0))
}

/// The popup's view of a snapshot: master is the tray's sink, programs
/// carry their large icon from `icons` (keyed by `App::key`).
fn mix(
    snap: &pipewire::Snapshot,
    icons: &BTreeMap<String, appicons::AppIcon>,
    boost: bool,
) -> volumepopup::Mix {
    let track_pos = |v| scale(boost).pos(v);
    let output = pick(&snap.sinks, snap.default_sink.as_deref());
    let master = output.map_or_else(Default::default, |i| volumepopup::Level {
        pos: track_pos(snap.sinks[i].volume),
        mute: snap.sinks[i].mute,
        live: true,
        icon: None,
    });
    let labels = |list: &[pipewire::Device]| list.iter().map(device_name).collect();
    volumepopup::Mix {
        master,
        outputs: labels(&snap.sinks),
        output,
        inputs: labels(&snap.sources),
        input: pick(&snap.sources, snap.default_source.as_deref()),
        playing: None,
        boost,
        metered: false,
        apps: snap
            .apps
            .iter()
            .map(|a| volumepopup::AppLevel {
                key: a.key.clone(),
                label: app_name(a),
                icon: icons.get(&a.key).and_then(|i| i.large.clone()),
                pos: track_pos(a.volume),
                mute: a.mute,
                output: snap.output_of(a),
            })
            .collect(),
    }
}

/// The popup grows with the text size as the program's forms do.
fn flyout_layout(f: &Open, ctx: &Ctx) -> volumepopup::Layout {
    volumepopup::layout(
        &f.popup,
        &ctx.forms(),
        &ctx.text,
        ctx.anchor(),
        f.edge,
        Rect::new(0, 0, ctx.size.0, ctx.size.1),
    )
}

impl Sound {
    fn default_sink(&self) -> Option<&pipewire::Device> {
        self.snapshot.default_output()
    }

    fn push_state(&mut self, now: Instant, icons: &IconCache) {
        let level = self.default_sink().map(|d| (d.volume, d.mute));
        let level = match self.no_device.settle(level, now) {
            tray::Settled::Show(level) => level,
            tray::Settled::Keep { wake_in } => {
                if let (Some(after), Some(w)) = (wake_in, self.waker.clone()) {
                    std::thread::spawn(move || {
                        std::thread::sleep(after);
                        w.wake();
                    });
                }
                return;
            }
        };
        if level.is_none() {
            self.speaker_missing = !icons.has(tray::NO_DEVICE_BASE);
        }
        let mute = level.is_some_and(|(_, mute)| mute);
        let next = (
            tray::icon_name(level),
            tray::tooltip_text(level),
            mute,
            self.speaker_missing,
        );
        // `pw-dump -m` reports every property change, most of which move
        // neither the icon nor the tooltip; re-sending would emit a
        // NewIcon / NewToolTip the tray then redraws for nothing.
        if self.tray_state.as_ref() == Some(&next) {
            return;
        }
        if let Some(tray) = &self.tray {
            let icon = tray::icon(next.0, self.speaker_missing);
            tray.set_state(tray::shown(icon, next.1.clone(), mute, level.is_some()));
        }
        self.tray_state = Some(next);
    }

    /// Build the sheet, or rebuild one built without icons; `icons` is None when `draw` beat the first event.
    fn build(&mut self, icons: Option<sheet::Icons>) -> bool {
        if self.sheet.is_some() && !(self.iconless && icons.is_some()) {
            return false;
        }
        self.iconless = icons.is_none();
        let tab = self.sheet.as_ref().map(|s| s.sheet.tabs.open);
        let mut s = sheet::Sheet::new(
            &self.snapshot,
            icons.unwrap_or_default(),
            self.on_connect,
            self.boost,
        );
        // A rebuild keeps the tab the tray menu picked.
        if let Some(tab) = tab {
            s.open(tab);
        }
        self.sheet = Some(s);
        true
    }

    fn push_app_icons(&mut self, ctx: &mut Ctx) {
        let (small, large) = (list_icon_px(ctx), volumepopup::icon_px(ctx.forms().text));
        self.icons = (self.app_icons).icons(&self.snapshot.apps, &ctx.icons, (small, large));
        self.speaker = ctx.icons.get(SPEAKER, large);
        if let Some(s) = &mut self.sheet {
            s.set_app_icons(self.icons.clone());
        }
    }

    fn written(&self, ids: &[u32]) -> Option<f64> {
        ids.iter().find_map(|id| self.recent.get(id))
    }

    /// The mix the popup is built and synced from: the snapshot's, with
    /// each channel's unsettled write over its volume, and the player's
    /// track.
    fn popup_mix(&self) -> volumepopup::Mix {
        let mut m = mix(&self.snapshot, &self.icons, self.boost);
        let track_pos = |v| scale(self.boost).pos(v);
        m.master.icon = self.speaker.clone();
        m.playing = self.playing.as_ref().map(|(_, np)| np.clone());
        m.metered = self.meters.as_ref().is_some_and(|m| !m.missing());
        if m.master.live
            && let Some(v) = self.written(&self.nodes(&volumepopup::Channel::Master))
        {
            m.master.pos = track_pos(v);
        }
        for a in &mut m.apps {
            if let Some(v) = self.written(&self.nodes(&volumepopup::Channel::App(a.key.clone()))) {
                a.pos = track_pos(v);
            }
        }
        m
    }

    fn note_volume(&mut self, ch: &volumepopup::Channel, v: f64) -> Vec<u32> {
        let ids = self.nodes(ch);
        let now = Instant::now();
        for &id in &ids {
            self.recent.note(id, v, now);
        }
        ids
    }

    /// The default sink and the volume a wheel burst of `steps` puts it
    /// at, 5 % a step, counted from its last write while that settles.
    fn wheel_volume(&self, steps: i32) -> Option<(u32, f64)> {
        let d = self.default_sink()?;
        let base = self.recent.get(&d.id).unwrap_or(d.volume);
        Some((
            d.id,
            pipewire::stepped(base, 0.05 * f64::from(steps), self.boost),
        ))
    }

    /// The node ids a channel's writes go to: the default sink for master,
    /// every stream of a program.
    fn nodes(&self, ch: &volumepopup::Channel) -> Vec<u32> {
        match ch {
            volumepopup::Channel::Master => self.default_sink().map(|d| d.id).into_iter().collect(),
            volumepopup::Channel::App(k) => self
                .snapshot
                .apps
                .iter()
                .find(|a| &a.key == k)
                .map(pipewire::App::ids)
                .unwrap_or_default(),
        }
    }

    fn ensure(&mut self, ctx: &mut Ctx) {
        let px = device_icon_px(ctx);
        let icons = |ctx: &mut Ctx| sheet::Icons {
            speaker: ctx.icons.get(sheet::SPEAKER_ICON, px),
            mic: ctx.icons.get(sheet::MIC_ICON, px),
            px,
        };
        if self.sheet.is_some() && !self.iconless {
            if self.sheet.as_ref().is_some_and(|s| s.icon_px() != px) {
                let icons = icons(ctx);
                if let Some(s) = &mut self.sheet {
                    s.set_icons(icons);
                }
                self.push_app_icons(ctx);
            }
            return;
        }
        let icons = icons(ctx);
        if self.build(Some(icons)) {
            self.push_app_icons(ctx);
        }
    }

    /// The nodes the device rows meter: none unless the sheet shows on its Audio page.
    fn meter_targets(&self) -> Vec<pipewire::meters::Target> {
        match &self.sheet {
            Some(s) if !self.hidden && !self.suspended => s.meter_targets(),
            _ => Vec::new(),
        }
    }

    /// The nodes the open popup meters, by column key: the default sink's monitor for master,
    /// one stream for each program in view.
    fn popup_targets(&self) -> Vec<(Option<String>, pipewire::meters::Target)> {
        let Some(f) = &self.flyout else {
            return Vec::new();
        };
        let snap = &self.snapshot;
        (f.popup.shown())
            .filter(|c| c.meter.is_some())
            .filter_map(|c| {
                let t = match &c.key {
                    None => pipewire::meters::Target::monitor(snap, self.default_sink()?),
                    Some(k) => {
                        pipewire::meters::Target::app(snap, snap.apps.iter().find(|a| &a.key == k)?)
                    }
                }?;
                Some((c.key.clone(), t))
            })
            .collect()
    }

    /// Starts and stops recorders to match the popup's targets `popup` and the sheet's,
    /// restarting ended ones. The popup's come first, so the recorder cap drops the sheet's.
    fn keep_meters(&mut self, popup: &[(Option<String>, pipewire::meters::Target)], now: Instant) {
        let mut targets: Vec<_> = popup.iter().map(|&(_, t)| t).collect();
        for t in self.meter_targets() {
            if !targets.contains(&t) {
                targets.push(t);
            }
        }
        if let Some(m) = &mut self.meters {
            m.keep(&targets, now);
        }
    }

    /// Moves the popup's meters on to the levels read now from `targets`; true when what one
    /// draws changed.
    fn feed_popup(
        &mut self,
        targets: &[(Option<String>, pipewire::meters::Target)],
        now: Instant,
    ) -> bool {
        let (Some(f), Some(m)) = (&mut self.flyout, &self.meters) else {
            return false;
        };
        f.popup.feed(now, |key| {
            let (_, t) = targets.iter().find(|(k, _)| k.as_deref() == key)?;
            m.level(*t, now)
        })
    }

    /// Hands the sheet the meters' levels, each on a whole pixel of its light; true when a meter
    /// moved.
    fn read_levels(&mut self, now: Instant) -> bool {
        let Some(m) = &self.meters else {
            return false;
        };
        let levels = (!m.missing()).then(|| {
            (self.meter_targets().into_iter())
                .filter_map(|t| Some((t, peakmeter::step(m.level(t, now)?, self.meter_px))))
                .collect()
        });
        self.sheet.as_mut().is_some_and(|s| s.set_levels(levels))
    }

    /// After an event on `win`: the recorders follow what the sheet and the popup show, a redraw
    /// of the sheet takes fresh levels, and a tick redraws moved meters once [`METER_FRAME`]
    /// passed since their last redraw. The popup reads its levels on every event. The sheet
    /// ticks while a recorder runs, the popup while a meter is not silent or a recorder waits.
    fn meter_reply(&mut self, win: WinId, tick: bool, reply: &mut Reply, now: Instant) {
        let popup = self.popup_targets();
        self.keep_meters(&popup, now);
        // Moving meters draw their own frames; one at rest that a new level moved wakes the panel.
        if self.feed_popup(&popup, now) && self.flyout.as_ref().is_some_and(|f| !f.framed) {
            match win == FLYOUT_WIN {
                true => reply.redraw = true,
                false => reply.redraw_wins.push(FLYOUT_WIN),
            }
        }
        let drawn = reply.redraw_all || (win == repriseapp::MAIN && reply.redraw);
        let due = (self.meters_drawn).is_none_or(|t| now.duration_since(t) >= METER_FRAME);
        if drawn || (tick && due) {
            if self.read_levels(now) && !drawn {
                reply.redraw = true;
            }
            if reply.redraw || drawn {
                self.meters_drawn = Some(now);
            }
        }
        if !self.meters.as_ref().is_some_and(Meters::active) {
            return;
        }
        let sheet = !self.meter_targets().is_empty();
        // A silent popup reads levels again when a recorder wakes it: a level rising or its end.
        let retrying = self.meters.as_ref().is_some_and(Meters::retrying);
        let popup = !popup.is_empty()
            && (retrying || self.flyout.as_ref().is_some_and(|f| !f.popup.silent()));
        for (on, w) in [(sheet, repriseapp::MAIN), (popup, FLYOUT_WIN)] {
            match (on, win == w) {
                (false, _) => {}
                (true, true) => reply.tick = true,
                (true, false) => reply.tick_wins.push(w),
            }
        }
    }

    fn outcome(&mut self, out: sheet::Outcome) -> Reply {
        match out {
            sheet::Outcome::None => Reply::none(),
            sheet::Outcome::Redraw => Reply::redraw(),
            sheet::Outcome::Apply(changes) => {
                self.apply(&changes);
                Reply::redraw()
            }
            sheet::Outcome::ApplyAndClose(changes) => {
                // A failed OK keeps the sheet up with the picks pending.
                if self.apply(&changes) {
                    self.hidden = true;
                }
                Reply::redraw()
            }
            sheet::Outcome::Close => {
                self.hidden = true;
                Reply::redraw()
            }
            sheet::Outcome::VolumeControl { record } => {
                let mut argv = vec![VOLUME_CONTROL.into()];
                if record {
                    argv.push("--record".into());
                }
                Reply {
                    spawn: vec![argv],
                    ..Reply::none()
                }
            }
        }
    }

    /// Write `changes` through PipeWire's tools and the config file. When a tool cannot run,
    /// the sheet gets the last snapshot back as its baseline and a box says so.
    fn apply(&mut self, changes: &[sheet::Change]) -> bool {
        for change in changes {
            if let sheet::Change::Profile(id, index) = *change
                && (self.snapshot.cards.iter())
                    .any(|c| c.id == id && c.off && c.off_index != Some(index))
            {
                self.arrivals.asked(id);
            }
        }
        if let Err(program) = write(&self.snapshot, changes) {
            if let Some(s) = &mut self.sheet {
                s.unapplied(&self.snapshot);
            }
            self.error.show(
                &tr!("error-title"),
                tr!("write-failed", program = program.to_string()),
                None,
            );
            return false;
        }
        for change in changes {
            let sheet::Change::OnConnect(choice) = *change else {
                continue;
            };
            if let Err(e) = repriseconf::save_sounds_on_connect(choice) {
                self.error.show(
                    &tr!("error-title"),
                    tr!("save-failed", error = e.to_string()),
                    None,
                );
                return false;
            }
            self.on_connect = choice;
            if let Some(s) = &mut self.sheet {
                s.saved_connect(choice);
            }
        }
        true
    }

    /// Set the defaults a device that has just connected takes.
    fn connected(&mut self, now: Instant) {
        let run = self.snapshots.as_ref().map_or(0, pipewire::Watch::run);
        for d in (self.arrivals).update(&self.snapshot, run, self.on_connect, now) {
            log::info!("an audio device connected: {} is the default now", d.name);
            pipewire::set_default(d.direction, &d.name);
        }
    }

    fn flyout_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        use volumepopup::Event as E;
        let Some(f) = &mut self.flyout else {
            return Reply::none();
        };
        // `meter_reply` reads the meters on every event, this tick's too.
        if ev == Event::Tick {
            return f.tick();
        }
        let lay = flyout_layout(f, ctx);
        let (gone, waits) = match ev {
            Event::Pointer(PointerInput::Motion { x, y }) => f.rest(&lay, ctx, Some((x, y))),
            Event::Pointer(_) | Event::Key(_) => f.rest(&lay, ctx, None),
            _ => (false, false),
        };
        let out = match ev {
            Event::Pointer(PointerInput::Press {
                x,
                y,
                button: BTN_LEFT,
                ..
            }) => f.popup.press(&lay, x, y),
            // Any other button outside the panel closes it too.
            Event::Pointer(PointerInput::Press { x, y, .. }) => {
                match volumepopup::hit(&f.popup, &lay, x, y) {
                    volumepopup::Hit::Outside => E::Close,
                    _ => E::None,
                }
            }
            Event::Pointer(PointerInput::Motion { x, y }) => f.popup.motion(&lay, x, y),
            Event::Pointer(PointerInput::Scroll { x, y, rows }) => f.popup.scroll(&lay, x, y, rows),
            Event::Pointer(PointerInput::Release { .. }) => f.popup.release(),
            Event::Pointer(PointerInput::Leave) => f.popup.leave(),
            Event::Key(k) => match dialog_key(&k) {
                Some(form::Key::Edit(e)) => match form::flat_key(&e) {
                    Some(k) => f.popup.key(&lay, k),
                    None => E::None,
                },
                Some(k) => f.popup.key(&lay, k),
                None => E::None,
            },
            Event::CloseRequest => E::Close,
            _ => E::None,
        };
        let mut reply = self.flyout_outcome(out);
        reply.redraw |= gone;
        reply.tick |= waits;
        reply
    }

    /// Every write goes out at once: the popup has no Apply. Master is
    /// the default sink, a program is each of its streams.
    fn flyout_outcome(&mut self, ev: volumepopup::Event) -> Reply {
        use volumepopup::{Dir, Event as E};
        match ev {
            E::None => Reply::none(),
            E::Redraw => Reply::redraw(),
            E::Close => {
                self.flyout = None;
                Reply::redraw()
            }
            E::Volume(ch, pos) => {
                let v = scale(self.boost).volume(pos);
                for id in self.note_volume(&ch, v) {
                    pipewire::set_volume(&self.snapshot, id, v);
                }
                Reply::redraw()
            }
            E::Mute(ch, on) => {
                for id in self.nodes(&ch) {
                    pipewire::set_mute(id, on);
                }
                Reply::redraw()
            }
            E::Default(dir, i) => {
                let direction = match dir {
                    Dir::Output => pipewire::Direction::Output,
                    Dir::Input => pipewire::Direction::Input,
                };
                if let Some(d) = self.snapshot.devices(direction).get(i) {
                    pipewire::set_default(direction, &d.name);
                }
                Reply::redraw()
            }
            E::AppOutput(key, i) => {
                self.snapshot.set_output(&key, i);
                Reply::redraw()
            }
            E::Media(t) => {
                if let (Some(w), Some((bus, _))) = (&self.players, &self.playing) {
                    w.send(bus, mpris::method(t));
                }
                Reply::redraw()
            }
            E::Settings => {
                self.flyout = None;
                Reply {
                    spawn: vec![SOUND_SETTINGS.iter().map(|&a| a.into()).collect()],
                    ..Reply::redraw()
                }
            }
        }
    }

    /// Reread `[sounds] allow_boost`; turned off, every playback node past 100 % comes back to it.
    /// Returns whether it changed.
    fn reread_boost(&mut self) -> bool {
        let was = std::mem::replace(&mut self.boost, repriseconf::current().sounds.allow_boost);
        if was && !self.boost {
            for id in over_full(&self.snapshot) {
                pipewire::set_volume(&self.snapshot, id, 1.0);
                self.recent.note(id, 1.0, Instant::now());
            }
        }
        was != self.boost
    }

    fn snapshot_in(&mut self, snapshot: pipewire::Snapshot, ctx: &mut Ctx) {
        self.snapshot = snapshot.by_media();
        self.connected(Instant::now());
        if let Some(s) = &mut self.sheet {
            s.refresh(&self.snapshot);
        }
        // Until a click asks for the popup they wait: a start sound at login plays too.
        if self.sheet.is_some() || self.flyout.is_some() {
            self.push_app_icons(ctx);
        }
        self.snapped = true;
    }

    fn wake(&mut self, ctx: &mut Ctx) -> Reply {
        let metered = self.metered.swap(false, Ordering::Relaxed);
        let edited = self.config.as_mut().is_some_and(|w| w.take_changed());
        let boost_moved = edited && self.reread_boost();
        if edited {
            self.on_connect = repriseconf::current().sounds.on_connect;
            if let Some(s) = &mut self.sheet {
                s.saved_connect(self.on_connect);
                if boost_moved {
                    s.set_boost(self.boost);
                }
            }
        }
        let mut fresh = None;
        if let Some(rx) = &self.snapshots {
            while let Ok(snapshot) = rx.try_recv() {
                fresh = Some(snapshot);
            }
        }
        let mut player = None;
        if let Some(w) = &self.players {
            while let Ok(p) = w.players.try_recv() {
                player = Some(mpris::pick(&p));
            }
        }
        let landed = self.app_icons.take_landed();
        let resync = fresh.is_some() || player.is_some() || landed || boost_moved;
        if let Some(p) = player {
            self.playing = p;
        }
        if landed && fresh.is_none() {
            self.push_app_icons(ctx);
        }
        if let Some(snapshot) = fresh {
            self.snapshot_in(snapshot, ctx);
        }
        // Every wake, not only a fresh snapshot's: the one ending a no-device hold has none.
        if self.snapped {
            self.push_state(Instant::now(), &ctx.icons);
        }
        if resync {
            let mix = self.popup_mix();
            if let Some(f) = &mut self.flyout {
                // The wake redraws everything, so the Redraw a thumb that
                // turned hot or cold asks for needs no reply of its own.
                let lay = flyout_layout(f, ctx);
                f.popup.sync(&lay, &mix);
                // That sync found the part under the pointer on the layout
                // from before it. A program that came or went changes the
                // panel's width and moves every column, so sync again on
                // the new layout; the second sync changes nothing else.
                // The strip coming or going moves the panel's top the same
                // way.
                let lay = flyout_layout(f, ctx);
                f.popup.sync(&lay, &mix);
            }
        }
        let msgs: Vec<tray::TrayMsg> = self
            .msgs
            .as_ref()
            .map(|rx| rx.try_iter().filter_map(tray::translate).collect())
            .unwrap_or_default();
        let changed = edited || resync || !msgs.is_empty();
        // A wheel step never comes with a handoff.
        let raised = msgs.iter().any(|m| !matches!(m, tray::TrayMsg::Scroll(_)));
        let handoff = (self.tray.as_ref())
            .filter(|_| raised)
            .and_then(|t| t.take_handoff());
        let mut show = false;
        // A fast wheel burst arrives as several messages in one wake. Each
        // one recomputing from the same snapshot would move the volume a
        // single step, so the steps are summed and written once.
        let mut steps = 0i32;
        let mut spawn = Vec::new();
        for msg in msgs {
            match msg {
                tray::TrayMsg::Exit => {
                    // The process ends here; the pw-dump child should not
                    // run on until its next write fails.
                    if let Some(w) = &self.snapshots {
                        w.stop();
                    }
                    return Reply {
                        quit: true,
                        ..Reply::none()
                    };
                }
                tray::TrayMsg::ToggleMute => {
                    if let Some(d) = self.default_sink() {
                        pipewire::set_mute(d.id, !d.mute);
                    }
                }
                tray::TrayMsg::Scroll(delta) => steps = steps.saturating_add(delta),
                tray::TrayMsg::Activate(x, y) => {
                    let interval = interval(ctx);
                    match self.gate.press(Instant::now(), (x, y), interval) {
                        tray::Press::Double => {
                            self.flyout = None;
                            spawn.push(vec![VOLUME_CONTROL.into()]);
                        }
                        tray::Press::First => {
                            self.gate_by_key = handoff.as_ref().is_some_and(|h| h.by_key);
                            if let Some(w) = self.waker.clone() {
                                std::thread::spawn(move || {
                                    std::thread::sleep(interval + Duration::from_millis(10));
                                    w.wake();
                                });
                            }
                            // The popup opens at the hold's end: what it draws with is read
                            // during the hold.
                            ctx.text.read_fonts();
                            self.push_app_icons(ctx);
                        }
                    }
                }
                // The sheet opens on its Audio page, whichever one it was
                // last closed on.
                tray::TrayMsg::Properties => {
                    self.ensure(ctx);
                    if let Some(s) = &mut self.sheet {
                        s.open(sheet::AUDIO);
                    }
                    self.flyout = None;
                    show = true;
                }
                tray::TrayMsg::VolumeControl => {
                    self.flyout = None;
                    spawn.push(vec![VOLUME_CONTROL.into()]);
                }
            }
        }
        // `pw-dump` needs a moment to report a write back, so a burst
        // spread over several wakes would otherwise keep recomputing from
        // the same stale snapshot and move one step in total.
        if steps != 0
            && let Some((id, v)) = self.wheel_volume(steps)
        {
            pipewire::set_volume(&self.snapshot, id, v);
            self.recent.note(id, v, Instant::now());
        }
        let due = self.gate.due(Instant::now(), interval(ctx));
        if metered && !changed && due.is_none() {
            return Reply::none();
        }
        if let Some(at) = due {
            // A program installed since it started playing finds its icon when the popup opens.
            self.push_app_icons(ctx);
            let mix = self.popup_mix();
            let mut popup = VolumePopup::new(&mix);
            popup.cues = self.gate_by_key;
            self.flyout = Some(Open {
                at,
                edge: repriseconf::current().taskbar.position,
                popup,
                tip: None,
                framed: false,
                panel: None,
                by_key: self.gate_by_key,
            });
        }
        if show {
            self.hidden = false;
            // Showing makes a fresh window, whose first configure is never suspended.
            self.suspended = false;
        }
        Reply {
            activate: show.then_some(repriseapp::MAIN).zip(handoff),
            spawn,
            ..Reply::redraw_all()
        }
    }
}

/// Queue `changes` in order; Err with the program that could not run, at the first such.
fn write(snap: &pipewire::Snapshot, changes: &[sheet::Change]) -> Result<(), &'static str> {
    for change in changes {
        let queued = match *change {
            sheet::Change::Profile(card, index) => pipewire::set_profile(card, index),
            sheet::Change::Default(direction, ref name) => pipewire::set_default(direction, name),
            sheet::Change::Volume(id, v) => pipewire::set_volume(snap, id, v),
            sheet::Change::Mute(id, on) => pipewire::set_mute(id, on),
            sheet::Change::Target(id, sink) => pipewire::set_target(id, sink),
            sheet::Change::OnConnect(_) => continue,
        };
        if !queued {
            return Err(program(change));
        }
    }
    Ok(())
}

/// The program that writes `change`.
fn program(change: &sheet::Change) -> &'static str {
    match *change {
        sheet::Change::Target(..) | sheet::Change::Default(..) => pipewire::PW_METADATA,
        sheet::Change::Volume(id, _) | sheet::Change::Mute(id, _)
            if pipewire::monitored_sink(id).is_some() =>
        {
            pipewire::PW_CLI
        }
        _ => pipewire::WPCTL,
    }
}

/// The name a device is listed under: a sink's monitor listed as an input is "Monitor of" the sink.
fn device_name(d: &pipewire::Device) -> String {
    match d.is_monitor() {
        true => tr!("monitor-of", device = d.label.as_str()),
        false => d.label.clone(),
    }
}

impl App for Sound {
    fn title(&self) -> String {
        tr!("title")
    }

    fn app_id(&self) -> String {
        "reprise.sound".into()
    }

    fn initial_size(&self) -> (i32, i32) {
        self.forms.text.size(sheet::CLIENT)
    }

    fn children(&self) -> Vec<Child> {
        (self.dialog_text.as_ref())
            .and_then(|text| self.error.child(text, &self.forms))
            .into_iter()
            .collect()
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        self.waker = Some(waker.clone());
        self.app_icons.set_waker(waker.clone());
        self.dialog_text = Some(repriseapp::start_text());
        self.asked = sheet::CLIENT;
        // The tray goes first: it takes the `reprise.sound` bus name and a
        // second instance exits here once it has raised the first. Spawning
        // `pw-dump` before that would leave the loser's child behind.
        match tray::start(waker.clone()).or_exit(self.tray_only) {
            Ok(Some((tray, msgs))) => {
                self.tray = Some(tray);
                self.msgs = Some(msgs);
            }
            Ok(None) => {}
            Err(code) => return repriseapp::Start::Exit(code),
        }
        let (w, metered) = (waker.clone(), self.metered.clone());
        self.meters = Some(Meters::default().named(&tr!("title")).waking(move || {
            metered.store(true, Ordering::Relaxed);
            w.wake();
        }));
        self.players = Some(mpris::watch(waker.clone()));
        self.boost = repriseconf::current().sounds.allow_boost;
        self.on_connect = repriseconf::current().sounds.on_connect;
        let w = waker.clone();
        self.config = repriseconf::watch(move || w.wake());
        self.snapshots = Some(pipewire::watch(move || waker.wake()));
        repriseapp::Start::Continue
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        self.dialog_text = Some(ctx.text.clone());
        self.forms = ctx.forms();
        if let (repriseapp::MAIN, Event::Suspended(on)) = (win, &ev) {
            self.suspended = *on;
        }
        let tick = win == repriseapp::MAIN && matches!(ev, Event::Tick);
        let mut reply = self.dispatch(win, ev, ctx);
        self.meter_reply(win, tick, &mut reply, Instant::now());
        let wide = self.sheet.as_ref().map_or(0, |s| s.sheet.bar_room());
        let size = self
            .forms
            .text
            .size((sheet::CLIENT.0 + wide, sheet::CLIENT.1));
        reply.ask_size(&mut self.asked, size);
        reply
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        self.dialog_text = Some(ctx.text.clone());
        if win == FLYOUT_WIN {
            let targets = self.popup_targets();
            self.feed_popup(&targets, Instant::now());
            if let Some(f) = &mut self.flyout {
                let lay = flyout_layout(f, ctx);
                f.panel = Some(lay.panel);
                let forms = ctx.forms();
                // The canvas is kept: a frame that moves only the meters redraws their lights,
                // unless a tip or a list lies over them.
                let tip_up = matches!(f.tip, Some((_, true)));
                let meters_only = c.motion_only()
                    && !tip_up
                    && volumepopup::draw_meters(c, &forms, &f.popup, &lay);
                if !meters_only {
                    c.pixels.fill(0);
                    let under = ctx.flyout_backdrop();
                    volumepopup::draw(c, &forms, &ctx.text, &f.popup, &lay, under);
                    if let Some(tip) = f.shown_tip(&lay, ctx) {
                        c.report_tip(tip);
                        form::draw_tip(c, &ctx.text, &forms);
                    }
                }
                f.framed = c.clock().is_some() && f.popup.metering();
                if f.popup.reread() {
                    c.report_reread();
                }
            }
            return;
        }
        let forms = ctx.forms();
        if self.error.owns(win) {
            self.error.draw(c, &forms, &ctx.text);
            return;
        }
        self.build(None);
        self.meter_px = listbox::tall_meter_light(&forms.controls()) * c.scale();
        c.fill_rect(c.bounds(), forms.colors.button_face);
        if let Some(s) = &self.sheet {
            propsheet::draw(
                c,
                &ctx.text,
                &Paint {
                    s: 1,
                    ..forms.paint()
                },
                &s.sheet,
                true,
                forms.fonts.size_px,
            );
        }
    }
}

impl repriseapp::Extended for Sound {
    /// The flyout keeps its canvas so a frame that moves only the meters redraws only them.
    fn keeps_canvas(&self, win: WinId) -> bool {
        win == FLYOUT_WIN
    }

    fn fixed(&self) -> bool {
        true
    }

    fn hidden(&self) -> bool {
        self.hidden
    }

    fn flyout(&self) -> Option<repriseapp::Flyout> {
        self.flyout.as_ref().map(|f| repriseapp::Flyout {
            id: FLYOUT_WIN,
            at: f.at,
            title: volumepopup::volume(),
            panel: f.panel,
            by_key: f.by_key,
        })
    }

    fn reader_form(&mut self, win: WinId) -> Option<repriseapp::ReaderForm<'_>> {
        let s = self
            .sheet
            .as_mut()
            .filter(|_| !self.error.owns(win) && win != FLYOUT_WIN)?;
        Some(repriseapp::ReaderForm::Sheet(&mut s.sheet))
    }

    fn reader(&mut self, win: WinId, act: repriseapp::Reader, ctx: &Ctx) -> bool {
        match (win, act, &mut self.flyout) {
            (FLYOUT_WIN, repriseapp::Reader::Focus((x, y)), Some(f)) => {
                let lay = flyout_layout(f, ctx);
                f.popup.focus_at(&lay, x, y) != volumepopup::Event::None
            }
            _ => repriseapp::reader_forms(self, win, act, ctx),
        }
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        let forms = ctx.forms();
        match win {
            FLYOUT_WIN => {
                if let Some(f) = &self.flyout {
                    let lay = flyout_layout(f, ctx);
                    let px = ctx.forms().fonts.size_px;
                    let focus = f.popup.access(&lay, &ctx.text, px, tree, ROOT);
                    tree.set_focus(focus);
                }
            }
            w if self.error.owns(w) => self.error.access(tree, &ctx.text, &forms),
            _ => {
                if let Some(s) = &self.sheet {
                    oneshot::access_sheet(&s.sheet, tree, &ctx.text, forms.fonts.size_px);
                }
            }
        }
    }
}

impl Sound {
    fn dispatch(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        if matches!(ev, Event::Wake) {
            return self.wake(ctx);
        }
        if self.error.owns(win) {
            let Some(text) = &self.dialog_text else {
                return Reply::none();
            };
            return self.error.event(win, &ev, text, &self.forms);
        }
        if win == FLYOUT_WIN {
            return self.flyout_event(ev, ctx);
        }
        self.ensure(ctx);
        let Some(s) = &mut self.sheet else {
            return Reply::none();
        };
        let out = match ev {
            // The X hides the sheet; the tray item keeps the process up.
            Event::CloseRequest => {
                self.hidden = true;
                return Reply::redraw();
            }
            ev => match sheet_input(&mut s.sheet, &ev, ctx) {
                Some(ev) => s.event(ev),
                None => return Reply::none(),
            },
        };
        self.outcome(out)
    }
}

/// Runs the program; `args` are the command line after the program's name.
pub fn main(args: Vec<std::ffi::OsString>) {
    repriseapp::applet_main(&args, |tray_only| Sound {
        hidden: tray_only,
        tray_only,
        ..Sound::default()
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_write_names_the_program_it_needed() {
        assert_eq!(program(&sheet::Change::Target(7, Some(40))), "pw-metadata");
        assert_eq!(program(&sheet::Change::Target(7, None)), "pw-metadata");
        let default = sheet::Change::Default(pipewire::Direction::Input, "mic".into());
        assert_eq!(program(&default), "pw-metadata");
        assert_eq!(program(&sheet::Change::Volume(40, 0.5)), "wpctl");
    }

    fn device(id: u32, name: &str) -> pipewire::Device {
        pipewire::Device {
            id,
            name: name.into(),
            serial: Some(id.into()),
            label: name.to_uppercase(),
            volume: 0.5,
            mute: false,
            card: None,
            channels: Default::default(),
            route: None,
        }
    }

    fn app(key: &str, streams: &[u32], volume: f64) -> pipewire::App {
        pipewire::App {
            key: key.into(),
            program: key.into(),
            label: key.into(),
            media: None,
            icon_hints: vec![],
            pids: Vec::new(),
            binary: None,
            streams: streams
                .iter()
                .map(|&id| pipewire::Stream {
                    id,
                    serial: None,
                    channels: Default::default(),
                    target: None,
                    target_serial: None,
                    named_target: false,
                    media: None,
                    volume,
                    mute: false,
                    running: false,
                })
                .collect(),
            volume,
            mute: false,
        }
    }

    fn snap() -> pipewire::Snapshot {
        pipewire::Snapshot {
            sinks: vec![device(40, "hdmi"), device(41, "speakers")],
            sources: vec![device(50, "mic")],
            default_sink: Some("speakers".into()),
            default_source: Some("mic".into()),
            configured_sink: None,
            configured_source: None,
            cards: vec![],
            apps: vec![app("firefox", &[90, 91], 0.8), app("mpv", &[92], 0.5)],
        }
    }

    #[test]
    fn mix_takes_the_defaults_and_each_program() {
        let m = mix(&snap(), &BTreeMap::new(), false);
        assert_eq!(m.outputs, ["HDMI", "SPEAKERS"]);
        assert_eq!(m.output, Some(1));
        assert_eq!(m.input, Some(0));
        assert_eq!(
            m.master,
            volumepopup::Level {
                pos: 10,
                mute: false,
                live: true,
                icon: None,
            }
        );
        let keys: Vec<_> = m.apps.iter().map(|a| (a.key.as_str(), a.pos)).collect();
        assert_eq!(keys, [("firefox", 16), ("mpv", 10)]);
    }

    #[test]
    fn a_monitor_picked_as_the_default_input_is_named_and_written_as_one() {
        let mut s = snap();
        s.default_source = Some("speakers".into());
        let monitor = pipewire::Device::monitor_of(&s.sinks[1], 1.0, false, Default::default());
        s.sources.push(monitor);
        let m = mix(&s, &BTreeMap::new(), false);
        assert_eq!(m.inputs, ["MIC", "Monitor of SPEAKERS"]);
        assert_eq!(m.input, Some(1));
        let id = pipewire::monitor_id(41);
        assert_eq!(program(&sheet::Change::Mute(id, true)), "pw-cli");
        assert_eq!(program(&sheet::Change::Volume(id, 0.5)), "pw-cli");
    }

    #[test]
    fn a_column_names_its_program_and_what_it_plays() {
        let mut s = snap();
        s.apps[1].label = "pw-play".into();
        s.apps[1].media = Some("I23tone".into());
        let m = mix(&s, &BTreeMap::new(), false);
        let labels: Vec<_> = m.apps.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels, ["firefox", "pw-play: I23tone"]);
        for (label, media, name) in [
            ("Audacious", "Playback", "Audacious"),
            (
                "VLC media player (LibVLC 3.0.24)",
                "audio stream",
                "VLC media player",
            ),
            (
                "VLC media player (LibVLC 3.0.24)",
                "01 One",
                "VLC media player: 01 One",
            ),
            (
                "Player (Beta)",
                "Playback of a tape",
                "Player (Beta): Playback of a tape",
            ),
        ] {
            (s.apps[1].label, s.apps[1].media) = (label.into(), Some(media.into()));
            assert_eq!(mix(&s, &BTreeMap::new(), false).apps[1].label, name);
        }
    }

    #[test]
    fn a_program_carries_the_output_its_streams_are_moved_to() {
        let mut s = snap();
        s.apps[1].streams[0].target = Some("hdmi".into());
        let m = mix(&s, &BTreeMap::new(), false);
        let outputs: Vec<_> = m.apps.iter().map(|a| a.output).collect();
        assert_eq!(outputs, [None, Some(0)]);
    }

    #[test]
    fn output_falls_back_to_the_first_sink() {
        let mut s = snap();
        s.default_sink = Some("gone".into());
        let m = mix(&s, &BTreeMap::new(), false);
        assert_eq!(m.output, Some(0));
        assert!(m.master.live);
    }

    #[test]
    fn no_sinks_greys_master_and_output() {
        let mut s = snap();
        s.sinks.clear();
        let m = mix(&s, &BTreeMap::new(), false);
        assert_eq!(m.output, None);
        assert!(!m.master.live);
    }

    #[test]
    fn master_carries_the_sinks_mute_and_clamps_its_volume() {
        let mut s = snap();
        s.sinks[1].mute = true;
        s.sinks[1].volume = 1.4;
        let m = mix(&s, &BTreeMap::new(), false);
        assert!(m.master.mute);
        assert_eq!(m.master.pos, volumepopup::STEPS - 1, "clamped to the top");
        let m = mix(&s, &BTreeMap::new(), true);
        assert!(m.boost);
        assert_eq!(m.master.pos, 28, "140 % with boost on");
    }

    #[test]
    fn with_boost_the_wheel_goes_on_to_150() {
        let mut s = Sound {
            snapshot: snap(),
            ..Default::default()
        };
        s.snapshot.sinks[1].volume = 1.0;
        assert_eq!(percent(s.wheel_volume(1)), Some((41, 100)));
        s.boost = true;
        assert_eq!(percent(s.wheel_volume(1)), Some((41, 105)));
        assert_eq!(percent(s.wheel_volume(20)), Some((41, 150)));
        assert_eq!(scale(true).volume(26), 1.3, "a popup write past 100 %");
    }

    #[test]
    fn turning_boost_off_finds_every_playback_node_past_100() {
        let mut s = snap();
        s.sinks[0].volume = 1.2;
        s.sinks[1].volume = 1.004;
        s.apps[1].streams[0].channels = pipewire::Channels {
            map: Vec::new(),
            levels: vec![1.3],
            shares: Vec::new(),
        };
        assert_eq!(over_full(&s), [40, 92]);
    }

    #[test]
    fn a_program_gets_its_large_icon() {
        let icon = Canvas::new(32, 32);
        let icons = BTreeMap::from([(
            "mpv".to_string(),
            appicons::AppIcon {
                small: Some(Canvas::new(16, 16)),
                large: Some(icon.clone()),
            },
        )]);
        let m = mix(&snap(), &icons, false);
        assert_eq!(m.apps[0].icon, None);
        assert_eq!(m.apps[1].icon, Some(icon));
    }

    #[test]
    fn every_sink_in_the_dump_is_an_output() {
        let mut store = pipewire::Store::new();
        store.apply(
            &serde_json::from_str(include_str!(
                "../../../repriseaudio/tests/fixtures/pw-dump.json"
            ))
            .unwrap(),
        );
        let snap = store.snapshot();
        let m = mix(&snap, &BTreeMap::new(), false);
        let labels: Vec<_> = snap.sinks.iter().map(|d| d.label.clone()).collect();
        assert!(!labels.is_empty(), "the dump has a sink");
        assert_eq!(m.outputs, labels);
        assert!(m.output.is_some() && m.master.live);
    }

    #[test]
    fn a_recent_write_stands_in_for_a_lagging_snapshot() {
        let mut s = Sound {
            snapshot: snap(),
            ..Default::default()
        };
        s.recent.note(92, 0.7, Instant::now());
        assert_eq!(s.popup_mix().apps[1].pos, 14);
        s.recent = Default::default();
        s.recent.note(92, 0.7, Instant::now() - pipewire::SETTLE);
        assert_eq!(s.popup_mix().apps[1].pos, 10, "a stale write is forgotten");
    }

    #[test]
    fn a_popup_write_notes_each_node_of_its_channel() {
        use volumepopup::Channel;
        let mut s = Sound {
            snapshot: snap(),
            ..Default::default()
        };
        assert_eq!(
            s.note_volume(&Channel::App("firefox".into()), 0.3),
            [90, 91]
        );
        assert_eq!(s.note_volume(&Channel::Master, 0.15), [41]);
        let m = s.popup_mix();
        assert_eq!((m.master.pos, m.apps[0].pos), (3, 6));
    }

    fn percent(w: Option<(u32, f64)>) -> Option<(u32, i32)> {
        w.map(|(id, v)| (id, (v * 100.0).round() as i32))
    }

    #[test]
    fn the_wheel_and_the_popup_count_on_from_each_others_writes() {
        use volumepopup::Channel;
        let mut s = Sound {
            snapshot: snap(),
            ..Default::default()
        };
        s.note_volume(&Channel::Master, 0.7);
        assert_eq!(
            percent(s.wheel_volume(1)),
            Some((41, 75)),
            "the wheel starts from the popup's write, not the sink's 50 %"
        );
        s.recent.note(41, 0.75, Instant::now());
        assert_eq!(s.popup_mix().master.pos, 15, "the popup shows the wheel's");
    }

    #[test]
    fn a_new_output_shows_its_own_volume() {
        use volumepopup::Channel;
        let mut s = Sound {
            snapshot: snap(),
            ..Default::default()
        };
        s.note_volume(&Channel::Master, 0.15);
        s.snapshot.default_sink = Some("hdmi".into());
        assert_eq!(s.popup_mix().master.pos, 10, "hdmi's own volume");
        assert_eq!(percent(s.wheel_volume(-2)), Some((40, 40)));
    }

    fn test_ctx() -> Ctx {
        Ctx::new(
            reprisekit::theme::Theme::default(),
            reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default()).into(),
            reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            repriseapp::Waker::noop(),
        )
    }

    #[test]
    fn a_login_s_devices_and_start_sound_leave_the_icon_theme_unread() {
        use reprisekit::icontheme::IconTheme;
        use std::sync::atomic::AtomicUsize;
        let reads = Arc::new(AtomicUsize::new(0));
        let mut ctx = test_ctx();
        let read = reads.clone();
        ctx.icons = IconCache::deferred(move || {
            read.fetch_add(1, Ordering::Relaxed);
            IconTheme::load("test", &[])
        });
        let mut s = Sound::default();
        let playing = snap();
        assert!(!playing.apps.is_empty());
        s.snapshot_in(playing, &mut ctx);
        s.wake(&mut ctx);
        assert_eq!(reads.load(Ordering::Relaxed), 0);
        s.snapshot_in(pipewire::Snapshot::default(), &mut ctx);
        s.wake(&mut ctx);
        assert_eq!(
            reads.load(Ordering::Relaxed),
            0,
            "held while the list is empty"
        );
        s.push_state(Instant::now() + tray::NO_DEVICE_HOLD, &ctx.icons);
        assert_eq!(
            reads.load(Ordering::Relaxed),
            1,
            "the no-device icon asks what the theme has"
        );
        assert!(s.speaker_missing);
    }

    #[test]
    fn a_click_reads_the_fonts_and_icons_while_it_waits_out_a_double_click() {
        use reprisekit::icontheme::IconTheme;
        use std::sync::atomic::AtomicUsize;
        let reads = Arc::new(AtomicUsize::new(0));
        let mut ctx = test_ctx();
        let read = reads.clone();
        ctx.icons = IconCache::deferred(move || {
            read.fetch_add(1, Ordering::Relaxed);
            IconTheme::load("test", &[])
        });
        ctx.text = TextRenderer::deferred(&reprisekit::theme::FontConfig::default()).into();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut s = Sound {
            msgs: Some(rx),
            hidden: true,
            ..Sound::default()
        };
        s.wake(&mut ctx);
        assert!(!ctx.text.has_read_fonts() && reads.load(Ordering::Relaxed) == 0);
        tx.send(reprisetray::Msg::Activate(5, 5)).unwrap();
        s.wake(&mut ctx);
        assert!(s.flyout.is_none(), "the popup waits for the hold's end");
        assert!(ctx.text.has_read_fonts());
        assert_eq!(reads.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn a_moment_without_a_device_keeps_the_trays_state() {
        let mut s = Sound {
            snapshot: snap(),
            ..Default::default()
        };
        let tip = |s: &Sound| {
            s.tray_state
                .as_ref()
                .map(|t| t.1.clone())
                .unwrap_or_default()
        };
        let icons = &test_ctx().icons;
        let t0 = Instant::now();
        s.push_state(t0, icons);
        assert_eq!(tip(&s), "Volume: 50%");
        s.snapshot = pipewire::Snapshot::default();
        let emptied = t0 + Duration::from_millis(500);
        s.push_state(emptied, icons);
        s.push_state(emptied + tray::NO_DEVICE_HOLD / 2, icons);
        assert_eq!(tip(&s), "Volume: 50%", "held while the list is empty");
        s.push_state(emptied + tray::NO_DEVICE_HOLD, icons);
        assert_eq!(tip(&s), "Volume: No audio device");
        s.snapshot = snap();
        s.push_state(emptied + tray::NO_DEVICE_HOLD * 2, icons);
        assert_eq!(tip(&s), "Volume: 50%", "a device back shows at once");
    }

    #[test]
    fn a_wake_only_a_recorder_sent_redraws_nothing() {
        let mut app = Sound::default();
        let mut ctx = test_ctx();
        app.metered.store(true, Ordering::Relaxed);
        assert!(!app.wake(&mut ctx).redraw_all, "a meter wake");
        assert!(app.wake(&mut ctx).redraw_all, "any other wake");
    }

    /// A wake that shows no window leaves a second instance's handoff for the wake whose raise does.
    #[test]
    fn the_handoff_waits_for_the_wake_that_shows_the_window() {
        let handoff = reprisebus::instance::Handoff {
            token: Some("t".into()),
            by_key: true,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = Sound {
            tray: Some(reprisetray::TrayHandle::holding(handoff.clone())),
            msgs: Some(rx),
            hidden: true,
            ..Sound::default()
        };
        let mut ctx = test_ctx();
        assert_eq!(app.wake(&mut ctx).activate, None);
        tx.send(reprisetray::Rows::clicked(&tray::TrayMsg::Properties))
            .unwrap();
        assert_eq!(
            app.wake(&mut ctx).activate,
            Some((repriseapp::MAIN, handoff))
        );
    }

    #[test]
    fn a_double_click_on_the_icon_starts_volume_control_and_shows_no_sheet() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = Sound {
            msgs: Some(rx),
            hidden: true,
            ..Sound::default()
        };
        let mut ctx = test_ctx();
        tx.send(reprisetray::Msg::Activate(5, 5)).unwrap();
        tx.send(reprisetray::Msg::Activate(5, 5)).unwrap();
        let r = app.wake(&mut ctx);
        assert_eq!(r.spawn, [vec![std::ffi::OsString::from(VOLUME_CONTROL)]]);
        assert!(app.hidden, "the sheet stays hidden");
        assert!(app.flyout.is_none(), "no volume popup");
        assert_eq!(r.activate, None);
    }

    #[test]
    fn a_first_click_that_opens_only_the_flyout_drops_its_handoff() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = Sound {
            tray: Some(reprisetray::TrayHandle::holding(
                reprisebus::instance::Handoff {
                    token: Some("t".into()),
                    by_key: false,
                },
            )),
            msgs: Some(rx),
            hidden: true,
            ..Sound::default()
        };
        let mut ctx = test_ctx();
        tx.send(reprisetray::Msg::Activate(0, 0)).unwrap();
        assert_eq!(app.wake(&mut ctx).activate, None);
        assert_eq!(app.tray.as_ref().unwrap().take_handoff(), None);
    }

    #[test]
    fn a_click_by_key_opens_the_popup_with_its_focus_mark_and_one_by_pointer_without() {
        let (tx, rx) = std::sync::mpsc::channel();
        let handoff = |by_key| reprisebus::instance::Handoff {
            token: Some("t".into()),
            by_key,
        };
        let mut app = Sound {
            tray: Some(reprisetray::TrayHandle::holding(handoff(true))),
            msgs: Some(rx),
            hidden: true,
            ..Sound::default()
        };
        let mut ctx = test_ctx();
        ctx.theme.metrics.double_click_ms = 0;
        tx.send(reprisetray::Msg::Activate(0, 0)).unwrap();
        app.wake(&mut ctx);
        let cues = |app: &Sound| {
            let f = repriseapp::Extended::flyout(app).expect("the popup is open");
            (f.by_key, app.flyout.as_ref().expect("open").popup.cues)
        };
        assert_eq!(cues(&app), (true, true), "opened by key, the cues are out");
        app.flyout = None;
        app.tray = Some(reprisetray::TrayHandle::holding(handoff(false)));
        tx.send(reprisetray::Msg::Activate(0, 0)).unwrap();
        app.wake(&mut ctx);
        assert_eq!(cues(&app), (false, false), "opened by pointer, no cues");
    }

    #[test]
    fn a_cut_column_name_shows_whole_in_a_tip_after_a_rest() {
        let mut ctx = test_ctx();
        ctx.size = (800, 600);
        ctx.flyout = Some(repriseapp::FlyoutPoint::on_output((400, 600), (800, 600)));
        let mut snap = snap();
        snap.apps[0].media = Some("A song title far too long for any column".into());
        let popup = VolumePopup::new(&mix(&snap, &BTreeMap::new(), false));
        let mut app = Sound {
            flyout: Some(Open {
                at: (400, 600),
                edge: Edge::Bottom,
                popup,
                tip: None,
                framed: false,
                panel: None,
                by_key: false,
            }),
            ..Sound::default()
        };
        let lay = flyout_layout(app.flyout.as_ref().unwrap(), &ctx);
        let name = lay.columns[1].as_ref().unwrap().label;
        let (x, y) = (name.x + name.width / 2, name.y + name.height / 2);
        let r = app.flyout_event(Event::Pointer(PointerInput::Motion { x, y }), &ctx);
        assert!(r.tick, "the rest waits on ticks");
        let drawn_tip = |app: &mut Sound, ctx: &Ctx| {
            let f = app.flyout.as_ref().unwrap();
            f.shown_tip(&flyout_layout(f, ctx), ctx).map(|t| t.text)
        };
        assert_eq!(
            drawn_tip(&mut app, &ctx),
            None,
            "no tip before the rest is due"
        );
        let f = app.flyout.as_mut().unwrap();
        let (rest, _) = f.tip.as_mut().unwrap();
        rest.since -= TIP_DELAY;
        assert!(app.flyout_event(Event::Tick, &ctx).redraw);
        assert_eq!(
            drawn_tip(&mut app, &ctx).as_deref(),
            Some("firefox: A song title far too long for any column")
        );
        let r = app.flyout_event(Event::Pointer(PointerInput::Leave), &ctx);
        assert!(r.redraw, "leaving takes the tip down");
        assert_eq!(drawn_tip(&mut app, &ctx), None);
    }

    #[test]
    fn the_rows_meter_only_while_the_sheet_shows_its_audio_page() {
        let snap = snap();
        let mic = pipewire::meters::Target::source(&snap, &snap.sources[0]).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut s = Sound {
            snapshot: snap.clone(),
            msgs: Some(rx),
            ..Sound::default()
        };
        assert_eq!(s.meter_targets(), [], "no sheet yet");
        let mut ctx = test_ctx();
        s.event(repriseapp::MAIN, Event::Focus(true), &mut ctx);
        assert!(s.meter_targets().contains(&mic), "shown");
        s.event(repriseapp::MAIN, Event::Suspended(true), &mut ctx);
        assert_eq!(s.meter_targets(), [], "minimized");
        s.event(repriseapp::MAIN, Event::Suspended(false), &mut ctx);
        assert!(s.meter_targets().contains(&mic), "shown again");
        s.sheet.as_mut().unwrap().open(sheet::APPS);
        assert_eq!(s.meter_targets(), [], "on the Applications page");
        s.sheet.as_mut().unwrap().open(sheet::AUDIO);
        s.event(repriseapp::MAIN, Event::Suspended(true), &mut ctx);
        s.event(repriseapp::MAIN, Event::CloseRequest, &mut ctx);
        assert_eq!(s.meter_targets(), [], "closed while minimized");
        tx.send(reprisetray::Rows::clicked(&tray::TrayMsg::Properties))
            .unwrap();
        s.wake(&mut ctx);
        assert!(
            s.meter_targets().contains(&mic),
            "reopened after closing while minimized"
        );
    }

    #[test]
    fn the_popup_meters_masters_sink_and_one_stream_a_program_while_it_is_open() {
        let mut snap = snap();
        for (i, st) in (snap.apps.iter_mut())
            .flat_map(|a| &mut a.streams)
            .enumerate()
        {
            st.serial = Some(1000 + st.id as u64);
            st.running = i != 0;
        }
        let popup = VolumePopup::new(&volumepopup::Mix {
            metered: true,
            ..mix(&snap, &BTreeMap::new(), false)
        });
        let mut s = Sound {
            snapshot: snap.clone(),
            flyout: Some(Open {
                at: (400, 600),
                edge: Edge::Bottom,
                popup,
                tip: None,
                framed: false,
                panel: None,
                by_key: false,
            }),
            ..Sound::default()
        };
        let speakers = pipewire::meters::Target::monitor(&snap, &snap.sinks[1]).unwrap();
        let stream = |a: usize, i: usize| {
            pipewire::meters::Target::stream(&snap, &snap.apps[a].streams[i]).unwrap()
        };
        assert_eq!(
            s.popup_targets(),
            [
                (None, speakers),
                (Some("firefox".into()), stream(0, 1)),
                (Some("mpv".into()), stream(1, 0)),
            ],
            "the default sink, then a playing stream of each program"
        );
        assert_eq!(s.meter_targets(), [], "the sheet meters nothing");
        s.flyout_outcome(volumepopup::Event::Close);
        assert_eq!(s.popup_targets(), [], "closed: nothing metered");
    }

    #[test]
    fn without_a_recorder_the_popup_has_no_meters() {
        let s = Sound {
            snapshot: snap(),
            ..Sound::default()
        };
        assert!(!s.popup_mix().metered, "no recorders before the event loop");
    }

    #[test]
    fn the_popups_settings_link_opens_the_sound_page() {
        let mut s = Sound::default();
        let r = s.flyout_outcome(volumepopup::Event::Settings);
        let want: Vec<std::ffi::OsString> = ["reprise-settings", "--page", "sound"]
            .iter()
            .map(|&a| a.into())
            .collect();
        assert_eq!(r.spawn, [want]);
    }

    #[test]
    fn a_wheel_step_leaves_the_handoff_for_the_raise() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = Sound {
            tray: Some(reprisetray::TrayHandle::holding(
                reprisebus::instance::Handoff::default(),
            )),
            msgs: Some(rx),
            hidden: true,
            ..Sound::default()
        };
        let mut ctx = test_ctx();
        tx.send(reprisetray::Msg::Scroll(1)).unwrap();
        app.wake(&mut ctx);
        assert!(app.tray.as_ref().unwrap().take_handoff().is_some());
    }
}
