//! Volume Control: the mixer window. A menu bar over one column per line
//! (the output device and each program playing sound, or each recording
//! device) with balance, volume and Mute or Select (and a program's output
//! combo with two outputs or more), and a status bar naming the device.
//! Options opens Properties and turns Advanced Controls on, which
//! puts an Advanced button under the first column.
//!
//! The window takes the size its columns want ([`fit`]). `--record` opens
//! the Recording view. Writes go out at once through `repriseaudio`; a volume
//! or balance write sets each channel, so balance survives a volume change.
//! Hidden columns and Advanced Controls persist ([`state`]). Under Glass the
//! columns wear their programs' icons (looked up as the tray's volume popup
//! does), a title cut to fit shows whole in a tip, and in the Playback view
//! a peak meter beside each volume trackbar follows what the line plays while
//! the window shows.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("volume");

mod dialogs;
mod fit;
mod scroll;
mod state;
mod view;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use reprise_sound::appicons::Resolver;
use repriseapp::keys::{AltArm, form_input};
use repriseapp::oneshot::{self, Shown};
use repriseapp::tip::Rest;
use repriseapp::{App, BTN_LEFT, Child, Ctx, Event, KeyInput, PointerInput, Reply, WinId};
use repriseaudio::Snapshot;
use repriseaudio::meters::{Meters, Target};
use reprisekit::access::{ROOT, Tree};
use reprisekit::controls::aboutbox;
use reprisekit::controls::form::{self, Form};
use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::menubar::{self, Action, Bar, Key};
use reprisekit::controls::mixer::{self, Mixer};
use reprisekit::controls::scrollview::ScrollView;
use reprisekit::controls::statusbar::{self, Panel, StatusBar};
use reprisekit::controls::tooltip;
use reprisekit::look::Paint;
use reprisekit::raster::{Canvas, Rect, ReportedTip};
use reprisekit::text::TextRenderer;
use reprisekit::textedit::keysym;
use reprisekit::theme::{TextUnits, Theme};
use reprisekit::tr;

use state::State;
use view::{Options, Recent, View};

const PROPS_WIN: WinId = WinId::named("properties");
const ADVANCED_WIN: WinId = WinId::named("advanced");
const ABOUT_WIN: WinId = WinId::named("about");
const ICON: &str = "multimedia-volume-control";
/// The speaker at the Balance sliders' ends, the left one flipped.
const SPEAKER: &str = "audio-volume-high";
/// Glass: the output device's and a recording device's 32 px icons.
const SPEAKERS_ICON: &str = "audio-speakers";
const MIC_ICON: &str = "audio-input-microphone";
const TIP_DELAY: Duration = Duration::from_millis(tooltip::SHOW_MS as u64);

mod title {
    pub const OPTIONS: usize = 0;
    pub const HELP: usize = 1;
}

mod row {
    pub const PROPERTIES: usize = 0;
    pub const ADVANCED: usize = 1;
    pub const EXIT: usize = 3;
    pub const ABOUT: usize = 2;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slid {
    Volume,
    Balance,
}

#[derive(Clone, Debug, PartialEq)]
enum Level {
    Volume(f64),
    Levels(Vec<f64>),
}

/// The write a moved slider makes on a node with channels `ch`. Only the
/// moved slider is read: a volume keeps the node's balance and vice versa,
/// so neither snaps to the other's steps. A node with no left and right
/// takes no balance.
fn level_write(
    ch: &repriseaudio::Channels,
    slid: Slid,
    (vpos, bpos): (usize, usize),
    boost: bool,
) -> Option<Level> {
    match slid {
        Slid::Volume => Some(Level::Volume(view::scale(boost).volume(vpos))),
        Slid::Balance if ch.stereo() => {
            Some(Level::Levels(ch.at(ch.volume(), mixer::balance_of(bpos))))
        }
        Slid::Balance => None,
    }
}

fn menus(advanced: bool) -> Vec<(String, Vec<MenuItem>)> {
    vec![
        (
            tr!("menu-options"),
            vec![
                MenuItem::item(&tr!("menu-properties")),
                MenuItem::item(&tr!("menu-advanced")).checked(advanced),
                MenuItem::Separator,
                MenuItem::item(&tr!("menu-exit")),
            ],
        ),
        (
            tr!("menu-help"),
            vec![
                MenuItem::item(&tr!("menu-help-topics")).enabled(false),
                MenuItem::Separator,
                MenuItem::item(&tr!("menu-about")),
            ],
        ),
    ]
}

struct Volume {
    opts: Options,
    snapshots: Option<repriseaudio::Watch>,
    /// The config file, for `[sounds] allow_boost`.
    config: Option<repriseconf::ConfigWatch>,
    snapshot: Snapshot,
    mixer: Mixer,
    recent: Recent,
    bar: Bar,
    alt_arm: AltArm,
    props: Option<dialogs::Props>,
    advanced: Option<Form>,
    /// The About box is up, with the form it drew last.
    about: Option<Shown>,
    app_icon: Option<Canvas>,
    dialog_text: Rc<TextRenderer>,
    dialog_px: u32,
    /// The forms theme at the last event, which `children` sizes the dialogs with.
    forms: Theme,
    waker: Option<repriseapp::Waker>,
    /// A refused Select or Mute: the boxes go back to the snapshot at once, as no update will come.
    refused: Receiver<()>,
    refused_tx: Sender<()>,
    state_path: Option<PathBuf>,
    room: Option<i32>,
    /// Client size at the last event; a dialog's OK re-lays the columns out in it.
    main_size: (i32, i32),
    /// The client size last asked for the main window.
    asked: (i32, i32),
    /// The body's scroll in a window too short for it ([`scroll`]).
    down: ScrollView,
    /// The look at the last event is Glass: the columns wear icons and meters.
    glass: bool,
    app_icons: Resolver,
    /// Glass: the output device's and a recording device's icons.
    device_icons: [Option<Canvas>; 2],
    /// The recorders behind the meters; `None` before the event loop starts.
    meters: Option<Meters>,
    /// The compositor suspended the main window: nothing of it shows, so nothing is metered.
    suspended: bool,
    /// The column whose cut title the pointer rests on, and whether its tip is up.
    tip: Option<(Rest<usize>, bool)>,
}

impl Volume {
    fn new(view: View, snapshot: Snapshot, state: State) -> Volume {
        let opts = Options {
            hidden: state.hidden,
            advanced: state.advanced,
            boost: repriseconf::current().sounds.allow_boost,
            ..Options::new(view)
        };
        let lines = view::lines(&snapshot, &opts, &Recent::default());
        let (refused_tx, refused) = mpsc::channel();
        let mixer = Mixer::new(&lines, opts.advanced);
        let main_size = fit::window(&mixer, &Theme::default(), None, &view.title());
        Volume {
            mixer,
            bar: Bar::new(menus(opts.advanced)),
            opts,
            snapshots: None,
            config: None,
            snapshot,
            recent: Recent::default(),
            alt_arm: AltArm::default(),
            props: None,
            advanced: None,
            about: None,
            app_icon: None,
            dialog_text: repriseapp::start_text(),
            dialog_px: repriseapp::start_px(),
            forms: Theme::default(),
            waker: None,
            refused,
            refused_tx,
            state_path: None,
            room: None,
            main_size,
            asked: main_size,
            down: ScrollView::default(),
            glass: false,
            app_icons: Resolver::default(),
            device_icons: [None, None],
            meters: None,
            suspended: false,
            tip: None,
        }
    }

    /// Under Glass: each column's icon, and a recorder for each line the Playback view meters.
    /// Otherwise neither.
    fn dress(&mut self, ctx: &Ctx) {
        self.keep_meters(Instant::now());
        self.mixer.levels.clear();
        self.mixer.icons.clear();
        if !self.glass {
            return;
        }
        let apps = self.app_icons.icons(&self.snapshot.apps, &ctx.icons, 16);
        for col in &self.mixer.columns {
            let icon = match col.key.strip_prefix("app:") {
                Some(app) => apps.get(app).and_then(|i| i.large.clone()),
                None if col.key == view::MASTER => self.device_icons[0].clone(),
                None => self.device_icons[1].clone(),
            };
            if let Some(icon) = icon {
                self.mixer.icons.insert(col.key.clone(), icon);
            }
        }
        self.read_levels(Instant::now());
    }

    /// Each metered column's key and node, the output device first: its monitor, then for each
    /// shown program one stream, a playing one before a paused one, the newer of two alike. Only
    /// Glass's Playback view meters, and only while the window is not suspended.
    fn targets(&self) -> Vec<(String, Target)> {
        if !(self.glass && self.opts.view == View::Playback) || self.suspended {
            return Vec::new();
        }
        let snap = &self.snapshot;
        let sink = (!self.opts.hidden.contains(view::MASTER))
            .then(|| view::sink(snap, self.opts.device.as_deref()))
            .flatten()
            .and_then(|d| Target::monitor(snap, d))
            .map(|t| (view::MASTER.to_string(), t));
        let streams = self.mixer.columns.iter().filter_map(|c| {
            let app = (snap.apps.iter()).find(|a| view::app_key(&a.key) == c.key)?;
            Some((c.key.clone(), Target::app(snap, app)?))
        });
        sink.into_iter().chain(streams).collect()
    }

    /// Starts and stops recorders to match [`Volume::targets`], restarting ended ones.
    fn keep_meters(&mut self, now: Instant) {
        let targets: Vec<Target> = self.targets().into_iter().map(|(_, t)| t).collect();
        if let Some(m) = &mut self.meters {
            m.keep(&targets, now);
        }
    }

    /// Takes the meters' levels into the mixer; true when one moved.
    fn read_levels(&mut self, now: Instant) -> bool {
        let Some(m) = &self.meters else {
            return false;
        };
        let levels: BTreeMap<String, f64> = (self.targets().into_iter())
            .filter_map(|(key, t)| Some((key, m.level(t, now)?)))
            .collect();
        let moved = levels != self.mixer.levels;
        self.mixer.levels = levels;
        moved
    }

    /// Whether the meters want the 20 Hz tick their levels are read on: a level is above silence,
    /// or an ended recorder waits for its restart. A recorder wakes the loop when its level rises
    /// from silence or it ends.
    fn metering(&self) -> bool {
        self.mixer.levels.values().any(|&l| l > 0.0)
            || self.meters.as_ref().is_some_and(Meters::retrying)
    }

    /// The pointer moved to `at` (`None`: it left or pressed): a cut title under it starts a rest
    /// for its tip. Whether a shown tip went away, and whether one waits on ticks.
    fn rest(&mut self, ctx: &Ctx, at: Option<(i32, i32)>) -> (bool, bool) {
        let (was, up) = match self.tip {
            Some((r, up)) => (Some(r), up),
            None => (None, false),
        };
        let lay = self.mixer_layout(ctx);
        let rest = at.and_then(|(x, y)| {
            let on = mixer::cut_title(&self.mixer, &ctx.theme, &ctx.text, &lay, x, y);
            Rest::moved(was, on.map(|(i, _)| i), (x, y), up, Instant::now())
        });
        let kept = up && rest == was;
        self.tip = rest.map(|r| (r, kept));
        (up && !kept, rest.is_some() && !kept)
    }

    /// A tick while a tip waits: it comes up once the rest lasted [`TIP_DELAY`].
    fn tip_tick(&mut self) -> Reply {
        match &mut self.tip {
            Some((r, up)) if !*up => match r.due(Instant::now(), TIP_DELAY) {
                true => {
                    *up = true;
                    Reply::redraw()
                }
                false => Reply {
                    tick: true,
                    ..Reply::none()
                },
            },
            _ => Reply::none(),
        }
    }

    fn kept(&self) -> State {
        State {
            hidden: self.opts.hidden.clone(),
            advanced: self.opts.advanced,
        }
    }

    fn save(&self) {
        if let Some(path) = &self.state_path {
            repriseconf::statefile::save(path, &self.kept());
        }
    }

    /// The size the window asks for: [`fit::window`], wider by the body's bar while the window
    /// is too short for the columns.
    fn refit(&mut self, theme: &Theme) -> Option<(i32, i32)> {
        let (w, h) = fit::window(&self.mixer, theme, self.room, &self.opts.view.title());
        // A window the compositor holds shorter than asked stays that short.
        let tall = match self.main_size.1 < self.asked.1 {
            true => self.main_size.1.min(h),
            false => h,
        };
        let bars = menubar::bar_h(&theme.controls()) + fit::status_h(theme);
        let want = (w + scroll::bar_room(&self.mixer, theme, tall - bars), h);
        self.asked = want;
        (want != self.main_size).then(|| {
            self.main_size = (want.0, tall);
            want
        })
    }

    fn body(&self, ctx: &Ctx) -> Rect {
        let top = menubar::bar_h(&ctx.theme.controls());
        let (w, h) = self.main_size;
        Rect::new(0, top, w, h - top - fit::status_h(&ctx.theme))
    }

    fn placed(&self, ctx: &Ctx) -> scroll::Placed {
        scroll::place(
            &self.mixer,
            &ctx.theme,
            &ctx.text,
            self.body(ctx),
            &self.down,
        )
    }

    fn mixer_layout(&self, ctx: &Ctx) -> mixer::Layout {
        let body = self.placed(ctx).mixer;
        mixer::layout(&self.mixer, &ctx.theme, &ctx.text, body)
    }

    /// Scroll the body so the focused control shows. True when it moved.
    fn reveal_focus(&mut self, ctx: &Ctx) -> bool {
        let placed = self.placed(ctx);
        if !placed.scrolls() {
            return false;
        }
        let Some(r) = self.mixer.focus_rect(&self.mixer_layout(ctx)) else {
            return false;
        };
        self.down.reveal(&placed.frame, r) != (0, 0)
    }

    fn bar_layout(&self, ctx: &Ctx) -> menubar::Layout {
        self.bar
            .layout(
                &ctx.text,
                ctx.theme.fonts.size_px,
                Rect::new(0, 0, ctx.size.0, ctx.size.1),
                &ctx.theme.controls(),
            )
            .reaching(ctx.menu_within())
    }

    /// One panel naming the device, text 2 px in, no grip; the bar's last row of
    /// face falls below the window.
    fn status(&self, ctx: &Ctx) -> (StatusBar, Rect) {
        let bar = StatusBar {
            panels: vec![Panel {
                text: view::status(&self.snapshot, &self.opts),
                width: 0,
                pad: statusbar::EXPLORER_TEXT_PAD,
                icon: None,
            }],
            grip: false,
            slider: None,
        };
        let h = statusbar::height(&ctx.theme.controls());
        let r = Rect::new(0, ctx.size.1 - fit::status_h(&ctx.theme), ctx.size.0, h);
        (bar, r)
    }

    fn resync(&mut self, ctx: &Ctx) -> Option<(i32, i32)> {
        let lines = view::lines(&self.snapshot, &self.opts, &self.recent);
        let lay = self.mixer_layout(ctx);
        self.mixer.sync(&lay, &lines);
        let size = self.refit(&ctx.theme);
        // A line that came or went moves the columns: sync again on the new layout
        // so the part under the pointer is found on it.
        let lay = self.mixer_layout(ctx);
        self.mixer.sync(&lay, &lines);
        self.dress(ctx);
        size
    }

    fn set_options(&mut self, opts: Options, ctx: &Ctx) -> Option<(i32, i32)> {
        let view_changed = opts.view != self.opts.view;
        let before = self.kept();
        self.opts = opts;
        self.bar = Bar::new(menus(self.opts.advanced));
        self.mixer.set_advanced(self.opts.advanced);
        let size = if view_changed {
            let lines = view::lines(&self.snapshot, &self.opts, &self.recent);
            let speaker = self.mixer.speaker.take();
            self.mixer = Mixer::new(&lines, self.opts.advanced);
            self.mixer.speaker = speaker;
            self.refit(&ctx.theme)
        } else {
            self.resync(ctx)
        };
        if self.kept() != before {
            self.save();
        }
        self.dress(ctx);
        size
    }

    fn wake(&mut self, ctx: &Ctx) -> Reply {
        let mut fresh = None;
        if let Some(rx) = &self.snapshots {
            while let Ok(s) = rx.try_recv() {
                fresh = Some(s);
            }
        }
        let refused = self.refused.try_iter().count() > 0;
        let edited = self.config.as_mut().is_some_and(|w| w.take_changed());
        let landed = self.app_icons.take_landed();
        let moved = fresh.is_some() || edited;
        if let Some(s) = fresh {
            self.snapshot = s;
        }
        if moved {
            self.opts.boost = repriseconf::current().sounds.allow_boost;
        }
        if !(moved || refused || landed) {
            return Reply::none();
        }
        let size = (moved || refused).then(|| self.resync(ctx)).flatten();
        if landed && !(moved || refused) {
            self.dress(ctx);
        }
        Reply {
            size,
            ..Reply::redraw_all()
        }
    }

    fn mixer_outcome(&mut self, ev: mixer::Event, ctx: &Ctx) -> Reply {
        use mixer::Event as E;
        match ev {
            E::None => Reply::none(),
            E::Redraw => Reply::redraw(),
            E::Volume(key, _) => {
                self.write_level(&key, Slid::Volume);
                Reply::redraw()
            }
            E::Balance(key, _) => {
                self.write_level(&key, Slid::Balance);
                Reply::redraw()
            }
            E::Check(key, on) => Reply {
                size: match self.write_check(&key, on) {
                    true => None,
                    false => self.resync(ctx),
                },
                ..Reply::redraw()
            },
            E::Advanced => {
                self.advanced = Some(dialogs::advanced(self.app_icon.clone()));
                Reply::redraw_all()
            }
            E::Output(key, sink) => {
                if let Some(app) = key.strip_prefix("app:") {
                    self.snapshot.set_output(app, sink);
                }
                Reply::redraw()
            }
        }
    }

    fn write_level(&mut self, key: &str, slid: Slid) {
        let Some(col) = self.mixer.columns.iter().find(|c| c.key == key) else {
            return;
        };
        let (vpos, bpos) = (col.volume.pos, col.balance.pos);
        self.recent
            .note(key.to_string(), (vpos, bpos), Instant::now());
        for (id, ch) in view::nodes(&self.snapshot, &self.opts, key) {
            match level_write(ch, slid, (vpos, bpos), self.opts.boost) {
                Some(Level::Volume(v)) => repriseaudio::set_volume(&self.snapshot, id, v),
                Some(Level::Levels(l)) => repriseaudio::set_levels(&self.snapshot, id, &l),
                None => continue,
            };
        }
    }

    /// Returns whether every write went out; a refusal comes back through `refused`.
    fn write_check(&mut self, key: &str, on: bool) -> bool {
        let nodes = view::nodes(&self.snapshot, &self.opts, key);
        if key.starts_with("source:") {
            return nodes
                .first()
                .is_some_and(|(id, _)| repriseaudio::set_default_then(*id, self.on_refusal()));
        }
        nodes
            .iter()
            .all(|(id, _)| repriseaudio::set_mute_then(*id, on, self.on_refusal()))
    }

    fn on_refusal(&self) -> impl FnOnce(bool) + Send + 'static {
        let tx = self.refused_tx.clone();
        let waker = self.waker.clone();
        move |took| {
            if !took
                && tx.send(()).is_ok()
                && let Some(w) = waker
            {
                w.wake();
            }
        }
    }

    fn command(&mut self, t: usize, r: usize, ctx: &Ctx) -> Reply {
        match (t, r) {
            (title::OPTIONS, row::PROPERTIES) => {
                self.props = Some(dialogs::Props::new(&self.snapshot, &self.opts));
                Reply::redraw_all()
            }
            (title::OPTIONS, row::ADVANCED) => {
                let mut o = self.opts.clone();
                o.advanced = !o.advanced;
                Reply {
                    size: self.set_options(o, ctx),
                    ..Reply::redraw()
                }
            }
            (title::OPTIONS, row::EXIT) => Reply {
                quit: true,
                ..Reply::none()
            },
            (title::HELP, row::ABOUT) => {
                self.about = Some(Default::default());
                Reply::redraw_all()
            }
            _ => Reply::redraw(),
        }
    }

    fn key(&mut self, k: KeyInput, ctx: &Ctx) -> Reply {
        let lay = self.bar_layout(ctx);
        let m = &ctx.theme;
        let px = ctx.theme.fonts.size_px;
        if k.sym == keysym::ALT_L || k.sym == keysym::ALT_R {
            self.alt_arm.press_alt();
            return Reply::none();
        }
        self.alt_arm.interrupt();
        let bar_key = Key::from_input(k.sym, k.utf8.as_deref(), k.mods.shift, k.mods.alt);
        if let Some(bk) = bar_key {
            match self.bar.key(bk, &lay, &ctx.text, m, px) {
                Action::Chosen { title, row, .. } => return self.command(title, row, ctx),
                Action::Redraw => return Reply::redraw(),
                Action::Ignored | Action::Passed => {}
            }
        }
        let Some(key) = repriseapp::keys::dialog_key(&k) else {
            return Reply::none();
        };
        let key = match key {
            form::Key::Edit(e) => match form::flat_key(&e) {
                Some(k) => k,
                None => return Reply::none(),
            },
            k => k,
        };
        let ml = self.mixer_layout(ctx);
        let ev = self.mixer.key(&ml, key);
        let revealed = self.reveal_focus(ctx);
        let reply = self.mixer_outcome(ev, ctx);
        Reply {
            redraw: reply.redraw || revealed,
            ..reply
        }
    }

    fn key_up(&mut self, k: KeyInput, ctx: &Ctx) -> Reply {
        if k.sym != keysym::ALT_L && k.sym != keysym::ALT_R {
            self.alt_arm.interrupt();
            return Reply::none();
        }
        if !self.alt_arm.release_alt() {
            return Reply::none();
        }
        let lay = self.bar_layout(ctx);
        self.bar.key(
            Key::Activate,
            &lay,
            &ctx.text,
            &ctx.theme,
            ctx.theme.fonts.size_px,
        );
        Reply::redraw()
    }

    fn pointer(&mut self, p: PointerInput, ctx: &Ctx) -> Reply {
        if matches!(p, PointerInput::Press { .. }) {
            self.alt_arm.interrupt();
        }
        let at = match p {
            PointerInput::Motion { x, y } if self.bar.open.is_none() => Some((x, y)),
            _ => None,
        };
        let (hid, waits) = match matches!(p, PointerInput::Scroll { .. }) {
            true => (false, false),
            false => self.rest(ctx, at),
        };
        let reply = self.pointer_on(p, ctx);
        Reply {
            redraw: reply.redraw || hid,
            tick: reply.tick || waits,
            ..reply
        }
    }

    fn pointer_on(&mut self, p: PointerInput, ctx: &Ctx) -> Reply {
        let lay = self.bar_layout(ctx);
        let m = &ctx.theme;
        let px = ctx.theme.fonts.size_px;
        let ml = self.mixer_layout(ctx);
        let placed = self.placed(ctx);
        // Columns scrolled under the menu bar or the status line take no pointer there.
        let hidden = |x: i32, y: i32| placed.scrolls() && !placed.view.clip.contains(x, y);
        let ev = match p {
            PointerInput::Press {
                x,
                y,
                button: BTN_LEFT,
                ..
            } => {
                match self.bar.press(x, y, &lay, &ctx.text, m, px) {
                    Action::Chosen { title, row, .. } => return self.command(title, row, ctx),
                    Action::Redraw => return Reply::redraw(),
                    Action::Passed => {
                        return Reply {
                            redraw: true,
                            ..self.pointer_on(p, ctx)
                        };
                    }
                    Action::Ignored => {}
                }
                let (sb, r) = self.status(ctx);
                if statusbar::hit_grip(&sb, r, x, y) {
                    return Reply::resize();
                }
                if let Some(h) = placed.hit(&self.down, x, y) {
                    self.down.press(&placed.frame, h);
                    return Reply {
                        tick: self.down.ticking(),
                        ..Reply::redraw()
                    };
                }
                if hidden(x, y) {
                    return Reply::none();
                }
                self.mixer.press(&ml, x, y)
            }
            PointerInput::Motion { x, y } => {
                if self.bar.open.is_some() {
                    self.bar.motion(x, y, &lay, &ctx.text, m, px);
                    return Reply::redraw();
                }
                let dragged = self
                    .down
                    .drag(&placed.frame, &placed.view, placed.thumb_min, x, y);
                if dragged.is_some() {
                    return Reply::redraw();
                }
                let bar = self.down.motion(placed.hit(&self.down, x, y));
                let title = (self.bar.hover(x, y, &lay) && ctx.styled()) || bar;
                let ev = if hidden(x, y) && !self.mixer.dragging() {
                    self.mixer.leave()
                } else {
                    self.mixer.motion(&ml, x, y)
                };
                match ev {
                    mixer::Event::None if title => mixer::Event::Redraw,
                    ev => ev,
                }
            }
            PointerInput::Release {
                button: BTN_LEFT, ..
            } => match (self.down.release(), self.mixer.release()) {
                (true, mixer::Event::None) => mixer::Event::Redraw,
                (_, ev) => ev,
            },
            PointerInput::Leave => {
                let title = (self.bar.leave() && ctx.styled()) | self.down.leave();
                match self.mixer.leave() {
                    mixer::Event::None if title => mixer::Event::Redraw,
                    ev => ev,
                }
            }
            PointerInput::Scroll { x, y, .. } if hidden(x, y) => {
                return Reply::none();
            }
            PointerInput::Scroll { x, y, rows } => match placed.hit(&self.down, x, y) {
                Some(_) => {
                    self.down.wheel(&placed.frame, rows);
                    mixer::Event::Redraw
                }
                None => self.mixer.scroll(&ml, x, y, rows),
            },
            _ => mixer::Event::None,
        };
        self.mixer_outcome(ev, ctx)
    }

    fn props_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        if matches!(ev, Event::CloseRequest) {
            self.props = None;
            return Reply::redraw_all();
        }
        let Some(p) = &mut self.props else {
            return Reply::none();
        };
        let Some(out) = form_input(&mut p.form, &ev, ctx) else {
            return Reply::none();
        };
        match out {
            form::Event::Changed(id) => {
                p.changed(id, &self.snapshot);
                Reply::redraw()
            }
            form::Event::Default | form::Event::Pressed(dialogs::OK) => {
                let o = p.options(&self.opts);
                self.props = None;
                Reply {
                    size: self.set_options(o, ctx),
                    ..Reply::redraw_all()
                }
            }
            form::Event::Cancel | form::Event::Pressed(dialogs::CANCEL) => {
                self.props = None;
                Reply::redraw_all()
            }
            form::Event::None => Reply::none(),
            _ => Reply::redraw(),
        }
    }

    fn advanced_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        if matches!(ev, Event::CloseRequest) {
            self.advanced = None;
            return Reply::redraw_all();
        }
        let Some(f) = &mut self.advanced else {
            return Reply::none();
        };
        match form_input(f, &ev, ctx) {
            Some(
                form::Event::Default | form::Event::Cancel | form::Event::Pressed(dialogs::CLOSE),
            ) => {
                self.advanced = None;
                Reply::redraw_all()
            }
            Some(form::Event::None) | None => Reply::none(),
            Some(_) => Reply::redraw(),
        }
    }

    fn about_fields(&self) -> aboutbox::Fields {
        repriseapp::about::fields(&tr!("title"), self.app_icon.clone())
    }

    /// The about box's theme: the forms theme with its font at `dialog_px` grown.
    fn about_theme(&self, forms: &Theme) -> Theme {
        let mut t = forms.clone();
        t.fonts.size_px = t.text.px(self.dialog_px);
        t
    }

    /// The about box laid out at 100%, its banner drawn at the grown size.
    fn about_form(&self, u: TextUnits) -> Form {
        let text = &self.dialog_text;
        let mut f = aboutbox::form(&self.about_fields(), text, self.dialog_px);
        if !u.is_one() {
            let w = u.len(aboutbox::CLIENT.0);
            f.set_picture("banner", aboutbox::banner_wide(text, self.dialog_px, w, u));
        }
        f
    }

    fn about_event(&mut self, ev: Event) -> Reply {
        let theme = self.about_theme(&self.forms);
        let Some(shown) = &self.about else {
            return Reply::none();
        };
        let step = oneshot::event(&ev, &self.dialog_text, &theme, shown, || {
            self.about_form(theme.text)
        });
        match step {
            oneshot::Step::Closed
            | oneshot::Step::Out(
                form::Event::Cancel | form::Event::Default | form::Event::Pressed(aboutbox::OK),
            ) => {
                self.about = None;
                Reply::redraw_all()
            }
            oneshot::Step::None | oneshot::Step::Out(form::Event::None) => Reply::none(),
            _ => Reply::redraw(),
        }
    }

    fn draw_main(&self, c: &mut Canvas, ctx: &Ctx) {
        let p = Paint {
            s: 1,
            ..ctx.theme.paint()
        };
        c.fill_rect(c.bounds(), p.cs.button_face);
        let ml = self.mixer_layout(ctx);
        let placed = self.placed(ctx);
        if placed.scrolls() {
            c.with_clip(placed.view.clip, |c| {
                mixer::draw(c, &ctx.theme, &ctx.text, &self.mixer, &ml)
            });
        } else {
            mixer::draw(c, &ctx.theme, &ctx.text, &self.mixer, &ml);
        }
        self.down.draw(c, &p, &placed.frame, &placed.view);
        let (sb, r) = self.status(ctx);
        statusbar::draw(c, &ctx.text, &p, &sb, r, ctx.theme.fonts.size_px);
        let lay = self.bar_layout(ctx);
        self.bar.draw(c, &ctx.text, &ctx.theme, &lay);
        // The title under the pointer now: a snapshot may have moved the columns.
        if let Some((rest, true)) = self.tip {
            let (x, y) = rest.at;
            if let Some((_, text)) = mixer::cut_title(&self.mixer, &ctx.theme, &ctx.text, &ml, x, y)
            {
                c.report_tip(ReportedTip { text, at: rest.at });
            }
        }
    }

    fn draw_form(c: &mut Canvas, forms: &Theme, f: &Form, text: &TextRenderer) {
        let p = Paint {
            s: 1,
            ..forms.paint()
        };
        c.fill_rect(c.bounds(), p.cs.button_face);
        form::draw(c, text, &p, f, true, forms.fonts.size_px);
    }

    /// `App::event` for anything but a wake: takes a change of look first.
    fn styled_event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        let glass = ctx.theme.glass().is_some();
        let restyled = glass != self.glass;
        if restyled {
            self.glass = glass;
            self.dress(ctx);
        }
        if win == repriseapp::MAIN {
            self.main_size = ctx.size;
            let placed = self.placed(ctx);
            self.down.scroll_to(&placed.frame, self.down.offset().1);
        } else {
            self.alt_arm.interrupt();
        }
        let mut reply = self.dispatch(win, ev, ctx);
        if restyled {
            reply.redraw = true;
            reply.size = reply.size.or_else(|| self.refit(&ctx.theme));
        }
        reply
    }

    /// One event for window `win`, the look already taken.
    fn dispatch(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        match win {
            PROPS_WIN => self.props_event(ev, ctx),
            ADVANCED_WIN => self.advanced_event(ev, ctx),
            ABOUT_WIN => self.about_event(ev),
            _ => match ev {
                Event::Key(k) => self.key(k, ctx),
                Event::KeyUp(k) => self.key_up(k, ctx),
                Event::Pointer(p) => self.pointer(p, ctx),
                Event::Resized => Reply {
                    size: self.refit(&ctx.theme),
                    ..Reply::redraw()
                },
                Event::Tick if self.down.ticking() => {
                    let placed = self.placed(ctx);
                    self.down.tick(&placed.frame, Instant::now());
                    Reply {
                        tick: self.down.ticking(),
                        ..Reply::redraw()
                    }
                }
                Event::Tick => self.tip_tick(),
                Event::Output((w, _)) => {
                    self.room = Some(w);
                    Reply {
                        size: self.refit(&ctx.theme),
                        ..Reply::none()
                    }
                }
                Event::Focus(false) => {
                    self.alt_arm.interrupt();
                    self.bar.close();
                    Reply::redraw()
                }
                Event::CloseRequest => Reply {
                    quit: true,
                    ..Reply::none()
                },
                _ => Reply::none(),
            },
        }
    }
}

impl App for Volume {
    fn title(&self) -> String {
        self.opts.view.title()
    }

    fn app_id(&self) -> String {
        "reprise.volume".into()
    }

    /// Wide enough for the view's lines, tall enough for columns, menu bar and
    /// status line, in Classic's metrics until the first event brings the look's.
    fn initial_size(&self) -> (i32, i32) {
        self.main_size
    }

    fn children(&self) -> Vec<Child> {
        let mut kids = Vec::new();
        if self.props.is_some() {
            kids.push(Child {
                id: PROPS_WIN,
                title: tr!("properties-title"),
                size: self.forms.text.size(dialogs::PROPS),
                fixed: true,
                modal: true,
            });
        }
        if self.advanced.is_some() {
            kids.push(Child {
                id: ADVANCED_WIN,
                title: tr!(
                    "advanced-title",
                    name = self
                        .mixer
                        .columns
                        .first()
                        .map_or_else(|| tr!("title"), |c| c.title.clone())
                ),
                size: self.forms.text.size(dialogs::ADVANCED),
                fixed: true,
                modal: true,
            });
        }
        if self.about.is_some() {
            kids.push(Child {
                id: ABOUT_WIN,
                title: tr!("about-title"),
                size: self.forms.text.size(aboutbox::CLIENT),
                fixed: true,
                modal: true,
            });
        }
        kids
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        self.waker = Some(waker.clone());
        self.app_icons.set_waker(waker.clone());
        let w = waker.clone();
        self.meters = Some(Meters::default().waking(move || w.wake()));
        let w = waker.clone();
        self.config = repriseconf::watch(move || w.wake());
        self.snapshots = Some(repriseaudio::watch(move || waker.wake()));
        repriseapp::Start::Continue
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        self.dialog_text = ctx.text.clone();
        if self.app_icon.is_none() {
            self.app_icon = ctx.icons.get(ICON, 32);
        }
        if self.mixer.speaker.is_none() {
            self.mixer.speaker = ctx.icons.get(SPEAKER, 16);
        }
        if self.device_icons[0].is_none() {
            self.device_icons = [SPEAKERS_ICON, MIC_ICON].map(|n| ctx.icons.get(n, 32));
        }
        self.forms = ctx.forms();
        self.dialog_px = ctx.base_px();
        if let (repriseapp::MAIN, Event::Suspended(on)) = (win, &ev) {
            self.suspended = *on;
        }
        // A wake may be a recorder whose level rose or which ended.
        let read = win == repriseapp::MAIN
            && matches!(ev, Event::Tick | Event::Wake | Event::Suspended(_));
        let mut reply = match ev {
            Event::Wake => self.wake(ctx),
            ev => self.styled_event(win, ev, ctx),
        };
        if read {
            let now = Instant::now();
            self.keep_meters(now);
            reply.redraw |= self.read_levels(now);
        }
        if self.metering() {
            match win == repriseapp::MAIN {
                true => reply.tick = true,
                false => reply.tick_wins.push(repriseapp::MAIN),
            }
        }
        reply
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        self.dialog_text = ctx.text.clone();
        let forms = ctx.forms();
        match win {
            PROPS_WIN => {
                if let Some(p) = &self.props {
                    Volume::draw_form(c, &forms, &p.form, &ctx.text);
                }
            }
            ADVANCED_WIN => {
                if let Some(f) = &self.advanced {
                    Volume::draw_form(c, &forms, f, &ctx.text);
                }
            }
            ABOUT_WIN => {
                let theme = self.about_theme(&forms);
                let f = self.about_form(theme.text);
                if let Some(shown) = &self.about {
                    shown.show(f, |f| Volume::draw_form(c, &theme, f, &self.dialog_text));
                }
            }
            _ => self.draw_main(c, ctx),
        }
    }
}

impl repriseapp::Extended for Volume {
    fn fixed(&self) -> bool {
        true
    }

    fn popup(&mut self, win: WinId, ctx: &Ctx) -> Option<Box<dyn Hosted + '_>> {
        if win == repriseapp::MAIN {
            return Some(Box::new(&mut self.bar));
        }
        repriseapp::reader_popup(self, win, ctx)
    }

    fn reader_form(&mut self, win: WinId) -> Option<repriseapp::ReaderForm<'_>> {
        let form = match win {
            PROPS_WIN => &mut self.props.as_mut()?.form,
            ADVANCED_WIN => self.advanced.as_mut()?,
            _ => return None,
        };
        let form = repriseapp::DropForm { form, px: None };
        Some(repriseapp::ReaderForm::Form(form))
    }

    fn reader(&mut self, win: WinId, act: repriseapp::Reader, ctx: &Ctx) -> bool {
        match (win, act) {
            (PROPS_WIN | ADVANCED_WIN | ABOUT_WIN, _) => {
                repriseapp::reader_forms(self, win, act, ctx)
            }
            (_, repriseapp::Reader::Focus((x, y))) => {
                let lay = self.mixer_layout(ctx);
                self.mixer.focus_at(&lay, x, y) != mixer::Event::None
            }
            (_, repriseapp::Reader::Reveal { row, .. }) => {
                let lay = self.mixer_layout(ctx);
                self.mixer.reveal(&lay, row) != mixer::Event::None
            }
        }
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        let forms = ctx.forms();
        let (dt, dpx) = (&ctx.text, forms.fonts.size_px);
        match win {
            PROPS_WIN => {
                if let Some(p) = &self.props {
                    oneshot::access_form(&p.form, tree, dt, dpx);
                }
            }
            ADVANCED_WIN => {
                if let Some(f) = &self.advanced {
                    oneshot::access_form(f, tree, dt, dpx);
                }
            }
            ABOUT_WIN => {
                let theme = self.about_theme(&forms);
                let f = self.about_form(theme.text);
                f.drawn_with(&theme.paint());
                oneshot::access_form(&f, tree, &self.dialog_text, theme.fonts.size_px);
            }
            _ => {
                let menus = self.bar.access(&self.bar_layout(ctx), tree, ROOT);
                let focus = self.mixer.access(
                    &self.mixer_layout(ctx),
                    &ctx.text,
                    ctx.theme.fonts.size_px,
                    tree,
                    ROOT,
                );
                let (sb, r) = self.status(ctx);
                statusbar::access(&sb, r, ctx.theme.text, tree, ROOT);
                tree.set_focus(menus.unwrap_or(focus));
            }
        }
    }
}

/// Runs the program; `args` are the command line after the program's name.
pub fn main(args: Vec<std::ffi::OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    let view = if args.iter().any(|a| a == "--record") {
        View::Recording
    } else {
        View::Playback
    };
    let snapshot = repriseaudio::snapshot_now();
    let path = repriseconf::statefile::path("volume");
    let mut app = Volume::new(view, snapshot, repriseconf::statefile::load(&path));
    app.state_path = Some(path);
    repriseapp::run(Box::new(app)).unwrap_or_else(|e| e.exit());
}

#[cfg(test)]
mod tests {
    use super::*;
    use repriseapp::Extended;
    use reprisekit::theme::FontConfig;

    fn label_at(t: usize, r: usize) -> String {
        match &menus(false)[t].1[r] {
            MenuItem::Entry { label, .. } => label.clone(),
            MenuItem::Separator | MenuItem::Heading(_) => String::new(),
        }
    }

    #[test]
    fn the_menu_rows_the_commands_name() {
        assert_eq!(label_at(title::OPTIONS, row::PROPERTIES), "Properties");
        assert_eq!(label_at(title::OPTIONS, row::ADVANCED), "Advanced Controls");
        assert_eq!(label_at(title::OPTIONS, row::EXIT), "Exit");
        assert_eq!(label_at(title::HELP, row::ABOUT), "About Volume Control");
    }

    fn test_ctx() -> Ctx {
        Ctx::new(
            Theme::default(),
            TextRenderer::load(&FontConfig::default()).into(),
            reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            repriseapp::Waker::noop(),
        )
        .with_size((300, 300))
    }

    fn device(id: u32, name: &str) -> repriseaudio::Device {
        repriseaudio::Device {
            id,
            name: name.into(),
            serial: Some(id.into()),
            label: name.into(),
            volume: 0.5,
            mute: false,
            card: None,
            channels: Default::default(),
            route: None,
        }
    }

    fn stereo(l: f64, r: f64) -> repriseaudio::Channels {
        repriseaudio::Channels {
            map: vec!["FL".into(), "FR".into()],
            levels: vec![l, r],
            shares: Vec::new(),
        }
    }

    #[test]
    fn a_slider_write_leaves_the_other_axis_as_the_node_has_it() {
        let ch = stereo(0.8, 0.76);
        assert_eq!(
            level_write(&ch, Slid::Volume, (45, mixer::BALANCE_CENTRE), false),
            Some(Level::Volume(0.75)),
            "a volume write keeps each channel's share"
        );
        let Some(Level::Levels(l)) =
            level_write(&stereo(0.83, 0.83), Slid::Balance, (0, 15), false)
        else {
            panic!("a stereo node takes the balance");
        };
        assert!(
            (l[0] - 0.415).abs() < 1e-9 && (l[1] - 0.83).abs() < 1e-9,
            "{l:?}"
        );
        let mono = repriseaudio::Channels {
            map: vec!["MONO".into()],
            levels: vec![0.5],
            shares: Vec::new(),
        };
        assert_eq!(level_write(&mono, Slid::Balance, (10, 15), false), None);
        assert_eq!(
            level_write(&ch, Slid::Volume, (72, mixer::BALANCE_CENTRE), true),
            Some(Level::Volume(1.2)),
            "a boosted slider writes past 100 %"
        );
    }

    #[test]
    fn a_refused_select_goes_back_at_once() {
        let snap = Snapshot {
            sources: vec![device(50, "mic"), device(51, "line")],
            default_source: Some("line".into()),
            ..Snapshot::default()
        };
        let mut v = Volume::new(View::Recording, snap, State::default());
        let ctx = test_ctx();
        let lay = v.mixer_layout(&ctx);
        v.mixer.focus = mixer::Focus::Check(0);
        assert_eq!(
            v.mixer.key(&lay, form::Key::Space),
            mixer::Event::Check(view::source_key("mic"), true)
        );
        assert!(v.mixer.columns[0].checked, "the box ticks when pressed");
        v.refused_tx.send(()).unwrap();
        v.wake(&ctx);
        let ticked: Vec<bool> = v.mixer.columns.iter().map(|c| c.checked).collect();
        assert_eq!(ticked, [false, true], "the default source keeps Select");
    }

    #[test]
    fn the_kept_columns_and_advanced_controls_come_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("volume.toml");
        let snap = Snapshot {
            sinks: vec![device(40, "speakers")],
            apps: vec![repriseaudio::App {
                key: "mpv".into(),
                program: "mpv".into(),
                label: "mpv".into(),
                media: None,
                icon_hints: Vec::new(),
                pids: Vec::new(),
                binary: None,
                streams: Vec::new(),
                volume: 0.5,
                mute: false,
            }],
            ..Snapshot::default()
        };
        let mut v = Volume::new(
            View::Playback,
            snap.clone(),
            repriseconf::statefile::load(&path),
        );
        v.state_path = Some(path.clone());
        let mut o = v.opts.clone();
        o.hidden.insert(view::app_key("mpv"));
        v.set_options(o, &test_ctx());
        v.command(title::OPTIONS, row::ADVANCED, &test_ctx());

        let back = Volume::new(View::Playback, snap, repriseconf::statefile::load(&path));
        assert!(back.opts.advanced, "Advanced Controls stays on");
        let keys: Vec<&str> = back.mixer.columns.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, [view::MASTER], "mpv's column stays hidden");
        assert!(back.mixer.advanced);
    }

    fn playing(keys: &[&str]) -> Vec<repriseaudio::App> {
        keys.iter()
            .map(|k| repriseaudio::App {
                key: (*k).into(),
                program: (*k).into(),
                label: (*k).into(),
                media: None,
                icon_hints: Vec::new(),
                pids: Vec::new(),
                binary: None,
                streams: Vec::new(),
                volume: 0.5,
                mute: false,
            })
            .collect()
    }

    #[test]
    fn a_program_that_starts_or_stops_moves_the_width_by_a_column() {
        let snap = Snapshot {
            sinks: vec![device(40, "speakers")],
            apps: playing(&["mpv"]),
            ..Snapshot::default()
        };
        let mut v = Volume::new(View::Playback, snap.clone(), State::default());
        let ctx = test_ctx();
        let (w, h) = v.initial_size();
        assert_eq!((w, h), v.main_size);
        assert_eq!(w, mixer::DEVICE_W + mixer::COL_W);
        v.snapshot.apps = playing(&["mpv", "vlc"]);
        assert_eq!(v.resync(&ctx), Some((w + mixer::COL_W, h)));
        v.snapshot = snap;
        assert_eq!(v.resync(&ctx), Some((w, h)));
        assert_eq!(v.resync(&ctx), None, "nothing moved");
    }

    #[test]
    fn the_status_bar_takes_the_looks_height() {
        let v = Volume::new(View::Playback, Snapshot::default(), State::default());
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Blue);
        let h = statusbar::height(&ctx.theme.controls());
        assert_ne!(h, statusbar::HEIGHT, "Blue's bar is not Classic's");
        let (_, r) = v.status(&ctx);
        assert_eq!(
            (r.height, r.bottom()),
            (h, ctx.size.1 + 1),
            "its last row of face below the window"
        );
        assert_eq!(v.body(&ctx).bottom(), v.main_size.1 - (h - 1));
    }

    #[test]
    fn a_menu_title_lights_under_the_pointer_and_goes_out_on_leave() {
        let mut v = Volume::new(View::Playback, Snapshot::default(), State::default());
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Blue);
        let lay = v.bar_layout(&ctx);
        let (x, y) = (lay.frames[0].x + 2, lay.frames[0].y + 2);
        assert!(v.pointer(PointerInput::Motion { x, y }, &ctx).redraw);
        assert_eq!(v.bar.hot, Some(0));
        assert!(v.pointer(PointerInput::Leave, &ctx).redraw);
        assert_eq!(v.bar.hot, None);
    }

    /// Writes target/volume-window.png for a visual check.
    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_the_window() {
        let snap = Snapshot {
            sinks: vec![device(40, "Intel(r) Integrated Audio")],
            apps: playing(&["Wave", "SW Synth", "CD Player"]),
            ..Snapshot::default()
        };
        let mut v = Volume::new(View::Playback, snap, State::default());
        let mut ctx = test_ctx();
        ctx.size = v.initial_size();
        let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
        v.draw(repriseapp::MAIN, &mut c, &ctx);
        reprisekit::raster::write_preview(&c, "volume-window.png");
    }

    #[test]
    fn the_window_opens_to_fit_its_columns() {
        let v = Volume::new(View::Playback, Snapshot::default(), State::default());
        let title = fit::window(&v.mixer, &Theme::default(), None, "Volume Control").0;
        assert!(
            title > mixer::DEVICE_W,
            "one column is narrower than the title"
        );
        assert_eq!(v.initial_size(), (title, 20 + 225 + 21));
        assert!(v.fixed());
        let rec = Snapshot {
            sources: vec![device(50, "mic")],
            ..Snapshot::default()
        };
        let v = Volume::new(View::Recording, rec, State::default());
        let fit = reprisekit::look::caption_fit(
            &Theme::default(),
            "Recording Control",
            reprisekit::frame::Chrome {
                resizable: false,
                ..reprisekit::frame::Chrome::WINDOW
            },
        );
        assert!(fit > mixer::MIN_W);
        assert_eq!(v.initial_size().0, fit, "one column widens to the title");
    }

    /// At 200% in a window cut shorter than the columns at their shortest, the window asks for
    /// the bar's width more, the body scrolls down, Tab brings each control into view, and a
    /// column under the status line takes no press there.
    #[test]
    fn a_window_too_short_for_its_columns_scrolls_the_body() {
        let snap = Snapshot {
            sinks: vec![device(50, "speakers")],
            ..Snapshot::default()
        };
        let mut v = Volume::new(View::Playback, snap, State::default());
        let mut ctx = test_ctx();
        ctx.theme = Theme::default().with_text_size(200);
        let (w, h) = fit::window(&v.mixer, &ctx.theme, None, "Volume Control");
        ctx.size = v.initial_size();
        let reply = v.event(repriseapp::MAIN, Event::Resized, &mut ctx);
        assert_eq!(reply.size, Some((w, h)));
        ctx.size = (w, 400);
        let reply = v.event(repriseapp::MAIN, Event::Resized, &mut ctx);
        let bar = ctx.theme.controls().scroll;
        assert_eq!(reply.size, Some((w + bar, h)));
        ctx.size = (w + bar, 400);
        v.event(repriseapp::MAIN, Event::Resized, &mut ctx);
        let placed = v.placed(&ctx);
        assert!(placed.scrolls());
        let clip = placed.view.clip;
        assert_eq!(clip.width, w, "the columns keep their width beside the bar");
        let check = v.mixer_layout(&ctx).columns[0].as_ref().unwrap().check;
        assert!(check.y > clip.bottom(), "{check:?} lies below {clip:?}");

        let press = |x, y| {
            Event::Pointer(PointerInput::Press {
                x,
                y,
                button: BTN_LEFT,
                time: 0,
                mods: repriseapp::Mods::default(),
            })
        };
        v.event(
            repriseapp::MAIN,
            press(check.x + 2, clip.bottom() + 2),
            &mut ctx,
        );
        assert_eq!(
            v.mixer.focus_rect(&v.mixer_layout(&ctx)).map(|_| ()),
            Some(())
        );
        let tab = || KeyInput {
            sym: keysym::TAB,
            utf8: None,
            mods: repriseapp::Mods::default(),
            edit: None,
        };
        for _ in 0..3 {
            v.event(repriseapp::MAIN, Event::Key(tab()), &mut ctx);
            let r = v.mixer.focus_rect(&v.mixer_layout(&ctx)).unwrap();
            let clip = v.placed(&ctx).view.clip;
            assert!(
                r.y >= clip.y && r.bottom() <= clip.bottom(),
                "{r:?} shows in {clip:?}"
            );
        }
        assert!(v.down.offset().1 > 0, "Tab scrolled the body");

        ctx.size = (w + bar, h);
        let reply = v.event(repriseapp::MAIN, Event::Resized, &mut ctx);
        assert_eq!(reply.size, Some((w, h)), "a whole window drops the bar");
        assert_eq!(v.down.offset().1, 0);
    }

    /// The body cut short at 200% under each interface: the columns beside the bar, scrolled to
    /// the top and to the bottom.
    #[test]
    fn at_200_percent_the_body_cut_short_pins() {
        use reprisekit::interface::Interface;
        reprisekit::pins::fonts();
        let mut got = Vec::new();
        for (name, i) in [
            ("classic", Interface::Classic),
            ("blue", Interface::Blue),
            ("glass", Interface::Glass),
        ] {
            let snap = Snapshot {
                sinks: vec![device(50, "speakers")],
                ..Snapshot::default()
            };
            let mut v = Volume::new(View::Playback, snap, State::default());
            let mut ctx = test_ctx();
            ctx.theme = reprisekit::interfaces::theme_for(i).with_text_size(200);
            ctx.text = TextRenderer::load(&ctx.theme.fonts).into();
            ctx.size = v.initial_size();
            let (w, _) = v
                .event(repriseapp::MAIN, Event::Resized, &mut ctx)
                .size
                .unwrap();
            ctx.size = (w, 400);
            let (w, _) = v
                .event(repriseapp::MAIN, Event::Resized, &mut ctx)
                .size
                .unwrap();
            ctx.size = (w, 400);
            v.event(repriseapp::MAIN, Event::Resized, &mut ctx);
            assert!(v.placed(&ctx).scrolls(), "{name}");
            for end in ["top", "bottom"] {
                if end == "bottom" {
                    let placed = v.placed(&ctx);
                    v.down.scroll_to(&placed.frame, i32::MAX);
                }
                let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
                v.draw(repriseapp::MAIN, &mut c, &ctx);
                let hash = reprisekit::pins::fnv(&c);
                got.push((format!("{name}-{end}"), hash));
            }
        }
        reprisekit::pins::check_file(
            &reprisekit::crate_dir!().join("tests/pins/body_cut_short.txt"),
            &got,
        );
    }

    #[test]
    fn glass_playback_meters_the_output_device_and_one_stream_a_shown_program_playing_first() {
        let stream = |id: u32, running: bool| repriseaudio::Stream {
            id,
            serial: Some(u64::from(id) + 1000),
            channels: Default::default(),
            target: None,
            target_serial: None,
            named_target: false,
            media: None,
            volume: 0.5,
            mute: false,
            running,
        };
        let mut apps = playing(&["mpv", "vlc", "totem", "firefox"]);
        apps[0].streams = vec![stream(61, false), stream(60, false)];
        apps[1].streams = vec![stream(70, true)];
        apps[2].streams = vec![stream(80, false)];
        apps[3].streams = vec![stream(90, true), stream(91, false)];
        let snap = Snapshot {
            sinks: vec![device(40, "speakers")],
            sources: vec![device(50, "mic")],
            default_sink: Some("speakers".into()),
            default_source: Some("mic".into()),
            apps,
            ..Snapshot::default()
        };
        let state = State {
            hidden: [view::app_key("vlc")].into(),
            advanced: false,
        };
        let mut v = Volume::new(View::Playback, snap.clone(), state.clone());
        assert_eq!(v.targets(), [], "Classic draws no meters");
        v.glass = true;
        let s = &snap.apps;
        let metered = |a: usize, i: usize| Target::stream(&snap, &s[a].streams[i]).unwrap();
        assert_eq!(
            v.targets(),
            [
                (
                    view::MASTER.to_string(),
                    Target::monitor(&snap, &snap.sinks[0]).unwrap()
                ),
                (view::app_key("mpv"), metered(0, 0)),
                (view::app_key("totem"), metered(2, 0)),
                (view::app_key("firefox"), metered(3, 0)),
            ],
            "one meter a program, the newest of paused streams, a playing one over a newer \
             paused one, none for the hidden program"
        );
        let mut rec = Volume::new(View::Recording, snap, state);
        rec.glass = true;
        assert_eq!(rec.targets(), [], "a recording device is never metered");
    }

    fn glass_ctx() -> Ctx {
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Glass);
        ctx
    }

    fn speakers() -> Snapshot {
        Snapshot {
            sinks: vec![device(40, "speakers")],
            default_sink: Some("speakers".into()),
            ..Snapshot::default()
        }
    }

    #[test]
    fn targets_are_empty_while_suspended() {
        let mut v = Volume::new(View::Playback, speakers(), State::default());
        let mut ctx = glass_ctx();
        v.event(repriseapp::MAIN, Event::Focus(true), &mut ctx);
        let keys = |v: &Volume| v.targets().into_iter().map(|(k, _)| k).collect::<Vec<_>>();
        assert_eq!(keys(&v), [view::MASTER], "shown: the output device");
        v.event(repriseapp::MAIN, Event::Suspended(true), &mut ctx);
        assert_eq!(keys(&v), Vec::<String>::new(), "suspended: nothing");
        v.event(repriseapp::MAIN, Event::Suspended(false), &mut ctx);
        assert_eq!(keys(&v), [view::MASTER], "shown again");
    }

    #[test]
    fn a_hidden_output_device_is_not_metered() {
        let state = State {
            hidden: [view::MASTER.to_string()].into(),
            advanced: false,
        };
        let mut v = Volume::new(View::Playback, speakers(), state);
        v.glass = true;
        assert_eq!(v.targets(), []);
    }

    #[test]
    fn a_silent_tick_asks_for_no_tick() {
        let mut v = Volume::new(View::Playback, speakers(), State::default());
        let mut ctx = glass_ctx();
        v.event(repriseapp::MAIN, Event::Focus(true), &mut ctx);
        v.mixer.levels = [(view::MASTER.to_string(), 0.0)].into();
        let r = v.event(repriseapp::MAIN, Event::Tick, &mut ctx);
        assert!(!r.tick, "every meter silent: no tick");
        v.mixer.levels = [(view::MASTER.to_string(), 0.0), ("app".to_string(), 0.4)].into();
        let r = v.event(repriseapp::MAIN, Event::Tick, &mut ctx);
        assert!(r.tick, "one level above silence ticks on");
    }
}
