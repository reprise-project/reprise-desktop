//! The on-screen panel of the media keys, the lock keys, the keyboard layout and the screen reader
//! switch: one `reprisekit::controls::osd` box at the bottom centre of the desktop icons' output,
//! replaced on every key and gone [`HOLD`] after the last. A key while it fades redraws it at the
//! opacity it had reached. The pointer hits the panel only (the shadow passes it through); a click
//! removes it. It stays hidden while locked, though the key still acted.

use std::time::Duration;

use crate::config::OsdConfig;
use reprisebus::airplane::Mode;
use reprisekit::controls::osd::{self, LockKey, Meter, Osd};
use reprisekit::look::panel;
use reprisekit::tr;
use reprisescene::{BufferId, Input, TreeId};
use smithay::input::keyboard::ModifiersState;
use smithay::output::Output;
use smithay::reexports::calloop::RegistrationToken;
use smithay::utils::Rectangle;

use crate::compositor::{SceneOwner, State};
use crate::glass::{Backdrop, Pane, PaneShape};
use crate::icon::IconWaiter;
use crate::media::{Report, Value};
use crate::output::upload_scaled;
use crate::popupfade::PopupKey;
use crate::raster::{Canvas, Rect};

const HOLD: Duration = Duration::from_millis(1500);
const GAP: i32 = 24;

#[derive(Default)]
pub struct OsdView {
    panel: Option<Panel>,
    timer: Option<RegistrationToken>,
    /// None for no panel.
    pub showing: Option<Shown>,
}

/// Kept to draw the panel again in place.
#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    Report(Report),
    LockKey(LockKey, bool),
    /// One line per display for the value.
    Lines(Value),
}

impl OsdView {
    pub fn layout(&self) -> Option<&str> {
        match &self.showing {
            Some(Shown::Report(Report::Layout(name))) => Some(name),
            _ => None,
        }
    }

    /// What a screen reader says of the panel. It says the lock keys and itself on its own, and a
    /// level that a held key moves would never end.
    pub fn spoken(&self) -> Option<String> {
        match self.showing.as_ref()? {
            Shown::LockKey(..) | Shown::Lines(_) => None,
            Shown::Report(r) => match r {
                Report::Layout(name) => Some(tr!("osd-layout-access", name = name.as_str())),
                Report::Volume { turned: true, muted: false, .. } => Some(tr!("osd-sound-on")),
                Report::Volume { turned: true, .. }
                | Report::Mic { .. }
                | Report::Wifi(_)
                | Report::Airplane(_)
                | Report::Touchpad { .. }
                | Report::RotationLock { .. } => describe(r, false).map(|(osd, _)| osd.title),
                Report::Volume { .. }
                | Report::Kbd { .. }
                | Report::Player { .. }
                | Report::ScreenReader(_)
                | Report::Display(_) => None,
            },
        }
    }
}

#[cfg(test)]
impl OsdView {
    pub fn is_up(&self) -> bool {
        self.panel.is_some()
    }
}

struct Panel {
    tree: TreeId,
    output: Output,
    /// The panel without its shadow, in layout coordinates.
    rect: Rect,
    glass_tree: TreeId,
    backdrop: Backdrop,
}

/// The panel for `r`; None for a report that shows no panel of its own. With `boost` (or a volume
/// already past 100 %) the volume bar runs to 150 %.
fn describe(r: &Report, boost: bool) -> Option<(Osd, &'static str)> {
    let meter = |fraction: f64, enabled: bool| Some(Meter::new(fraction, enabled));
    Some(match r {
        Report::Volume { level, muted, device, .. } => {
            let top = if boost || *level > 1.0 { repriseaudio::BOOST_TOP } else { 1.0 };
            let icon = if *muted {
                "audio-volume-muted"
            } else if *level < 0.34 {
                "audio-volume-low"
            } else if *level < 0.67 {
                "audio-volume-medium"
            } else {
                "audio-volume-high"
            };
            let title = if *muted { tr!("osd-muted") } else { tr!("osd-volume") };
            (
                Osd {
                    title,
                    meter: Some(Meter { top, ..Meter::new(*level, !*muted) }),
                    device: device.clone(),
                },
                icon,
            )
        }
        Report::Mic { muted, device } => (
            Osd {
                title: if *muted { tr!("osd-mic-muted") } else { tr!("osd-mic-on") },
                meter: None,
                device: device.clone(),
            },
            if *muted { "microphone-sensitivity-muted" } else { "microphone-sensitivity-high" },
        ),
        Report::Kbd { level } => (
            Osd { title: tr!("osd-keyboard-backlight"), meter: meter(*level, true), device: None },
            "keyboard-brightness",
        ),
        Report::Player { name, verb } => {
            let verb = match *verb {
                "PlayPause" => tr!("osd-play-pause"),
                "Previous" => tr!("osd-previous"),
                "Next" => tr!("osd-next"),
                other => other.to_string(),
            };
            (
                Osd {
                    title: tr!("osd-player", name = name.as_str(), verb = verb),
                    meter: None,
                    device: None,
                },
                "multimedia-player",
            )
        }
        Report::Wifi(turn) => (
            Osd {
                title: match (turn.on, turn.held) {
                    (true, false) => tr!("osd-wireless-on"),
                    (true, true) => tr!("osd-wireless-held"),
                    (false, _) => tr!("osd-wireless-off"),
                },
                meter: None,
                device: None,
            },
            "network-wireless",
        ),
        Report::ScreenReader(switched) => (
            Osd { title: switched.title(), meter: None, device: None },
            "preferences-desktop-accessibility",
        ),
        Report::Touchpad { on } => (
            Osd {
                title: if *on { tr!("osd-touchpad-on") } else { tr!("osd-touchpad-off") },
                meter: None,
                device: None,
            },
            "input-touchpad",
        ),
        Report::Airplane(mode) => (
            Osd {
                title: match mode {
                    Mode::Off => tr!("osd-airplane-off"),
                    Mode::On => tr!("osd-airplane-on"),
                    Mode::Killed => reprisekit::kit_tr!("airplane-killed"),
                },
                meter: None,
                device: None,
            },
            if mode.on() { "airplane-mode-symbolic" } else { "network-wireless" },
        ),
        Report::RotationLock { locked } => (
            Osd {
                title: if *locked { tr!("osd-rotation-on") } else { tr!("osd-rotation-off") },
                meter: None,
                device: None,
            },
            if *locked { "rotation-locked-symbolic" } else { "rotation-allowed-symbolic" },
        ),
        Report::Layout(name) => {
            (Osd { title: name.clone(), meter: None, device: None }, "input-keyboard")
        }
        Report::Display(_) => return None,
    })
}

/// The lock key `before` to `after` turned, and whether it is now on, when `cfg` shows that key;
/// Caps Lock first should one key change both.
fn lock_change(
    before: &ModifiersState,
    after: &ModifiersState,
    cfg: OsdConfig,
) -> Option<(LockKey, bool)> {
    if cfg.caps_lock && before.caps_lock != after.caps_lock {
        return Some((LockKey::Caps, after.caps_lock));
    }
    if cfg.num_lock && before.num_lock != after.num_lock {
        return Some((LockKey::Num, after.num_lock));
    }
    None
}

/// The tree of a panel that is [`OsdView::spoken`]; its first one goes out as the bare root
/// (`access::staged`), so the alert is announced.
pub fn access(state: &State) -> Option<reprisekit::access::Tree> {
    use reprisekit::access::{ROOT, accesskit::Role};
    let (says, panel) = (state.osd.spoken()?, state.osd.panel.as_ref()?);
    let mut tree = crate::access::root(Role::Window, &tr!("osd-access-name"), panel.rect);
    let r = Rect::new(0, 0, panel.rect.width, panel.rect.height);
    osd::access(&says, r, &mut tree, ROOT);
    Some(tree)
}

/// Centred `GAP` above the bottom edge of `usable`, top-left kept inside.
fn panel_origin(usable: Rect, size: (i32, i32)) -> (i32, i32) {
    let x = usable.x + (usable.width - size.0) / 2;
    let y = usable.bottom() - size.1 - GAP;
    (x.max(usable.x), y.max(usable.y))
}

impl State {
    pub fn show_osd(&mut self, r: &Report) {
        self.show_panel(Shown::Report(r.clone()));
    }

    /// As `[osd]` asks.
    pub fn show_lock_osd(&mut self, before: &ModifiersState, after: &ModifiersState) {
        if let Some((key, on)) = lock_change(before, after, self.config.osd) {
            self.show_panel(Shown::LockKey(key, on));
        }
    }

    /// One line per display.
    pub fn show_display_osd(&mut self, value: Value) {
        self.show_panel(Shown::Lines(value));
    }

    /// In place, keeping the hide timer.
    pub fn update_display_osd(&mut self) {
        if let Some(lines @ Shown::Lines(_)) = self.osd.showing.clone() {
            self.draw_panel(&lines, false);
        }
    }

    /// In place, keeping the hide timer.
    pub fn redraw_osd(&mut self) {
        if let Some(shown) = self.osd.showing.clone() {
            self.draw_panel(&shown, false);
        }
    }

    fn show_panel(&mut self, shown: Shown) {
        let spoken = self.osd.spoken().is_some();
        if self.draw_panel(&shown, true) {
            self.osd.showing = Some(shown);
        }
        if spoken || self.osd.spoken().is_some() {
            crate::access::touch(self);
        }
    }

    /// The layout switch was taken back.
    pub fn hide_layout_osd(&mut self) {
        if self.osd.layout().is_some() {
            self.hide_osd();
        }
    }

    /// Put up `shown`'s panel; false when it has none or stays hidden ([`Self::show_canvas`]).
    fn draw_panel(&mut self, shown: &Shown, restart_timer: bool) -> bool {
        let Some((theme, target)) = self.osd_theme() else {
            return false;
        };
        let (scale, text) = (target.scale(), self.text.for_target(target));
        let waits = self.icons.waits();
        let (canvas, size) = match shown {
            Shown::Report(r) => {
                let Some((osd, icon_name)) = describe(r, self.config.sounds.allow_boost) else {
                    return false;
                };
                let icon = crate::icon::unread(&mut self.icons, icon_name, 32 * scale)
                    .unwrap_or_else(|| reprisekit::icon::fallback(&theme, 32 * scale).into());
                (
                    osd::draw(&theme, text, &osd, Some(&icon)),
                    osd::size(theme.text, osd.device.is_some()),
                )
            }
            Shown::LockKey(key, on) => {
                (osd::draw_lock_key(&theme, text, *key, *on), osd::size(theme.text, false))
            }
            Shown::Lines(value) => {
                let lines = self.displays.lines(*value);
                let size = osd::lines_size(lines.lines.len(), theme.text);
                (osd::draw_lines(&theme, text, &lines), size)
            }
        };
        self.note_icon_waits(waits, IconWaiter::Osd);
        self.show_canvas(canvas, size, restart_timer)
    }

    fn osd_theme(&self) -> Option<(reprisekit::theme::Theme, crate::raster::Target)> {
        let out = self.first_output()?;
        let target = self.target_at(Some(&out));
        Some((self.config.theme.scaled(target.scale()), target))
    }

    /// `size` is at scale 1. False under the output's side's lock, where the panel stays hidden.
    fn show_canvas(&mut self, canvas: Canvas, size: (i32, i32), restart_timer: bool) -> bool {
        let Some(out) = self.first_output().filter(|o| !self.locked_on(o)) else {
            self.hide_osd();
            return false;
        };
        // A redrawn panel, or one shown again while it fades out, goes on from the opacity it had.
        let from = match self.drop_panel() {
            Some(at) => at,
            None => crate::popupfade::reclaim(self, &PopupKey::Osd(out.clone())).unwrap_or(0.0),
        };
        let scale = self.draw_scale_at(Some(&out));
        // The canvas reaches past the panel by the glass shadow, if any.
        let m = panel::margin(&self.config.theme);
        let at = panel_origin(self.usable_area(Some(&out)), size);
        let pane = match self.config.theme.glass() {
            Some(g) if crate::glass::wanted(&self.config) => Some(Pane {
                shapes: vec![PaneShape {
                    rect: Rect::new(0, 0, size.0, size.1),
                    corner: g.panel.corner,
                    square_bottom: false,
                    square_top: false,
                    square_left: false,
                    square_right: false,
                }],
                holes: Vec::new(),
            }),
            _ => None,
        };

        let scene = &mut self.scene;
        let tree = scene.tree_create(self.layers.overlay);
        scene.set_data(tree, Some(SceneOwner::Osd));
        crate::glass::leave_out(scene, tree);
        crate::output::keep_on(scene, tree, &out);
        scene.set_position(tree, at.0, at.1);
        let glass_tree = scene.tree_create(tree);
        let mut backdrop = Backdrop::new();
        backdrop.set(scene, &self.glass, glass_tree, pane);
        let buffer: BufferId = scene.buffer_create(tree);
        scene.set_position(buffer, -m.left, -m.top);
        scene.set_input(buffer, Input::Rect(Rectangle::new((m.left, m.top).into(), size.into())));
        upload_scaled(scene, buffer, &canvas, scale);
        self.osd.panel = Some(Panel {
            tree,
            output: out.clone(),
            rect: Rect::new(at.0, at.1, size.0, size.1),
            glass_tree,
            backdrop,
        });
        if crate::popupfade::fades(self) && from < 1.0 {
            crate::popupfade::arrive(self, tree, out, from);
        }
        if restart_timer || self.osd.timer.is_none() {
            self.restart_osd_timer();
        }
        self.redraw_nodes(Vec::new(), &[tree.into()]);
        true
    }

    fn restart_osd_timer(&mut self) {
        if let Some(t) = self.osd.timer.take() {
            self.handle.remove(t);
        }
        self.osd.timer = Some(crate::timers::once(&self.handle, HOLD, |state| {
            state.osd.timer = None;
            state.hide_osd();
        }));
    }

    pub fn hide_osd(&mut self) {
        if let Some(t) = self.osd.timer.take() {
            self.handle.remove(t);
        }
        if self.osd.spoken().is_some() {
            crate::access::touch(self);
        }
        self.osd.showing = None;
        if let Some(p) = self.osd.panel.take() {
            let key = PopupKey::Osd(p.output);
            crate::popupfade::leave(self, p.tree, key, Some((p.backdrop, p.glass_tree)));
        }
    }

    /// Take the panel off the scene at once, leaving the timer; the opacity it had reached.
    fn drop_panel(&mut self) -> Option<f32> {
        let mut p = self.osd.panel.take()?;
        let at = crate::popupfade::replaced(self, p.tree);
        p.backdrop.set(&mut self.scene, &self.glass, p.glass_tree, None);
        self.destroy_redrawn(p.tree);
        Some(at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::airplane::WifiTurn;

    #[test]
    fn a_muted_sink_greys_the_meter_says_so_and_names_the_device() {
        let (osd, icon) = describe(
            &Report::Volume {
                level: 0.4,
                muted: true,
                turned: false,
                device: Some("Speakers".into()),
            },
            false,
        )
        .unwrap();
        assert_eq!(osd.title, "Muted");
        assert_eq!(icon, "audio-volume-muted");
        assert_eq!(osd.meter, Some(Meter::new(0.4, false)));
        assert_eq!(osd.device.as_deref(), Some("Speakers"));
    }

    #[test]
    fn a_boosted_volume_fills_its_bar_to_150() {
        let (osd, _) = describe(
            &Report::Volume { level: 1.2, muted: false, turned: false, device: None },
            true,
        )
        .unwrap();
        assert_eq!(osd.meter, Some(Meter { fraction: 1.2, enabled: true, top: 1.5 }));
    }

    #[test]
    fn the_volume_icon_follows_the_level() {
        let name = |level: f64| {
            describe(&Report::Volume { level, muted: false, turned: false, device: None }, false)
                .unwrap()
                .1
        };
        assert_eq!(name(0.0), "audio-volume-low");
        assert_eq!(name(0.5), "audio-volume-medium");
        assert_eq!(name(1.0), "audio-volume-high");
    }

    #[test]
    fn a_reader_hears_what_a_key_switched_and_no_level() {
        use crate::access::{Surface, surfaces};
        use reprisekit::access::accesskit::{Live, Role};
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let volume = |muted, turned| Report::Volume { level: 0.5, muted, turned, device: None };
        let off = crate::screenreader::Switched::Off;
        for (report, says) in [
            (Report::Layout("German".into()), Some("Keyboard layout: German")),
            (Report::Mic { muted: true, device: None }, Some("Microphone muted")),
            (Report::Wifi(WifiTurn { on: false, held: false }), Some("Wireless off")),
            (Report::Airplane(Mode::On), Some("Airplane mode on")),
            (Report::Touchpad { on: false }, Some("Touchpad off")),
            (Report::RotationLock { locked: true }, Some("Rotation lock on")),
            (volume(true, true), Some("Muted")),
            (volume(false, true), Some("Sound on")),
            (volume(true, false), None),
            (Report::Kbd { level: 0.5 }, None),
            (Report::ScreenReader(off), None),
        ] {
            h.state.show_osd(&report);
            assert_eq!(surfaces(&h.state).contains(&Surface::Osd), says.is_some(), "{report:?}");
            let mut published = reprisekit::access::Published::default();
            let nodes = access(&h.state).map(|t| published.update(t).nodes).unwrap_or_default();
            let alert = nodes.iter().map(|(_, n)| n).find(|n| n.role() == Role::Alert);
            assert_eq!(alert.and_then(|n| n.label()), says, "{report:?}");
            assert_eq!(alert.and_then(|n| n.live()), says.map(|_| Live::Polite), "{report:?}");
        }
        h.state.show_osd(&Report::Touchpad { on: true });
        h.dispatch();
        assert!(!crate::access::sync_queued(&h.state));
        h.state.hide_osd();
        assert!(crate::access::sync_queued(&h.state), "the alert goes with its panel");
    }

    #[test]
    fn a_panel_shows_at_once_and_its_icon_follows() {
        let root = crate::icon::svg_theme(&["microphone-sensitivity-muted"], &[]);
        let mut h = crate::icon::two_outputs("classic", &root);
        let up = |h: &crate::harness::Harness| h.state.osd.panel.as_ref().expect("the panel").tree;
        h.state.show_osd(&Report::Mic { muted: true, device: None });
        let first = up(&h);
        assert!(crate::icon::waits_on(&h, IconWaiter::Osd), "nothing waited for the picture");
        crate::icon::land(&mut h);
        assert_ne!(up(&h), first, "drawn again with it");
    }

    #[test]
    fn each_report_reads_its_title_and_icon() {
        use crate::screenreader::Switched;
        let player = Report::Player { name: "Rhythmbox".into(), verb: "PlayPause" };
        let wifi = |on, held| Report::Wifi(WifiTurn { on, held });
        let held = "Wireless held off by a hardware switch";
        let reader = "preferences-desktop-accessibility";
        for (report, title, icon) in [
            (player, "Rhythmbox: Play / Pause", "multimedia-player"),
            (wifi(true, false), "Wireless on", "network-wireless"),
            (wifi(false, false), "Wireless off", "network-wireless"),
            (wifi(true, true), held, "network-wireless"),
            (wifi(false, true), "Wireless off", "network-wireless"),
            (Report::ScreenReader(Switched::On), "Screen reader on", reader),
            (Report::ScreenReader(Switched::Off), "Screen reader off", reader),
            (Report::ScreenReader(Switched::Missing), "No screen reader installed", reader),
            (Report::ScreenReader(Switched::Failed), "The screen reader did not start", reader),
            (Report::Touchpad { on: true }, "Touchpad on", "input-touchpad"),
            (Report::Touchpad { on: false }, "Touchpad off", "input-touchpad"),
            (Report::Airplane(Mode::On), "Airplane mode on", "airplane-mode-symbolic"),
            (Report::Airplane(Mode::Off), "Airplane mode off", "network-wireless"),
            (
                Report::Airplane(Mode::Killed),
                "Turned off by a hardware switch",
                "airplane-mode-symbolic",
            ),
            (Report::RotationLock { locked: true }, "Rotation lock on", "rotation-locked-symbolic"),
            (
                Report::RotationLock { locked: false },
                "Rotation lock off",
                "rotation-allowed-symbolic",
            ),
        ] {
            let (osd, shown) = describe(&report, false).unwrap();
            assert_eq!((osd.title.as_str(), shown), (title, icon));
            assert_eq!((osd.meter, osd.device), (None, None), "{title}");
        }
        let device = Some("Built-in Microphone".to_string());
        for (muted, title, icon) in [
            (true, "Microphone muted", "microphone-sensitivity-muted"),
            (false, "Microphone on", "microphone-sensitivity-high"),
        ] {
            let (osd, shown) =
                describe(&Report::Mic { muted, device: device.clone() }, false).unwrap();
            assert_eq!((osd.title.as_str(), shown), (title, icon));
            assert_eq!((osd.meter, &osd.device), (None, &device), "{title}");
        }
        let (osd, icon) = describe(&Report::Kbd { level: 0.5 }, false).unwrap();
        assert_eq!((osd.title.as_str(), icon), ("Keyboard backlight", "keyboard-brightness"));
        assert_eq!(osd.meter, Some(Meter::new(0.5, true)));
    }

    #[test]
    fn a_lock_key_turning_shows_its_panel_unless_osd_turns_it_off() {
        let mods =
            |caps_lock, num_lock| ModifiersState { caps_lock, num_lock, ..Default::default() };
        let all = OsdConfig::default();
        assert_eq!(
            lock_change(&mods(false, false), &mods(true, false), all),
            Some((LockKey::Caps, true))
        );
        assert_eq!(
            lock_change(&mods(true, true), &mods(false, true), all),
            Some((LockKey::Caps, false))
        );
        assert_eq!(
            lock_change(&mods(false, true), &mods(false, false), all),
            Some((LockKey::Num, false))
        );
        assert_eq!(lock_change(&mods(true, true), &mods(true, true), all), None, "no change");
        let no_caps = OsdConfig { caps_lock: false, ..all };
        assert_eq!(lock_change(&mods(false, false), &mods(true, false), no_caps), None);
        assert_eq!(
            lock_change(&mods(false, false), &mods(true, true), no_caps),
            Some((LockKey::Num, true))
        );
        let no_num = OsdConfig { num_lock: false, ..all };
        assert_eq!(lock_change(&mods(false, false), &mods(false, true), no_num), None);
    }

    #[test]
    fn a_redraw_keeps_the_panel_and_its_hide_timer() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let report = Report::RotationLock { locked: true };
        h.state.show_osd(&report);
        let timer = h.state.osd.timer;
        assert!(timer.is_some());
        h.state.redraw_osd();
        assert_eq!(h.state.osd.timer, timer, "the same hide timer");
        assert_eq!(h.state.osd.showing, Some(Shown::Report(report)));
        assert!(h.state.osd.is_up());
        h.until("the hide timer takes the panel down", |s| !s.osd.is_up());
    }

    #[test]
    fn the_panel_fades_in_and_out_and_a_redraw_goes_on_from_where_it_got() {
        use std::time::Instant;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let tree = |h: &crate::harness::Harness| h.state.osd.panel.as_ref().expect("shown").tree;
        let at = |h: &crate::harness::Harness, t| h.state.scene.opacity(t);
        let t0 = Instant::now() + Duration::from_secs(60);
        crate::animclock::hold_clock_at(t0);

        h.state.show_osd(&Report::RotationLock { locked: true });
        let first = tree(&h);
        assert_eq!(at(&h, first), Some(0.0), "it starts unseen");
        let t = t0 + Duration::from_millis(75);
        crate::animclock::step(&mut h.state, t);
        let half = at(&h, first).unwrap();
        assert!((half - 0.5).abs() < 0.02, "half way in: {half}");

        h.state.show_osd(&Report::RotationLock { locked: false });
        let second = tree(&h);
        assert_eq!(at(&h, first), None, "the redraw took its place");
        let got = at(&h, second).unwrap();
        assert!((got - half).abs() < 0.02, "it goes on from {half}, got {got}");
        let t = t + Duration::from_secs(1);
        crate::animclock::step(&mut h.state, t);
        assert_eq!(at(&h, second), Some(1.0));

        crate::animclock::hold_clock_at(t);
        h.state.hide_osd();
        assert!(!h.state.osd.is_up());
        assert_eq!(h.state.popup_fades.leaving(), [second]);
        crate::animclock::step(&mut h.state, t + Duration::from_millis(50));
        let out = at(&h, second).unwrap();
        assert!((out - 0.5).abs() < 0.02, "half way out: {out}");

        h.state.show_osd(&Report::RotationLock { locked: true });
        let third = tree(&h);
        assert_eq!(at(&h, second), None, "the fading panel gave way");
        let got = at(&h, third).unwrap();
        assert!((got - out).abs() < 0.02, "it comes back from {out}, got {got}");
    }

    #[test]
    fn the_panel_sits_centred_above_the_usable_areas_bottom() {
        let usable = Rect::new(0, 0, 1920, 1040);
        assert_eq!(panel_origin(usable, (260, 72)), ((1920 - 260) / 2, 1040 - 72 - GAP));
        let (w, h) = osd::lines_size(3, reprisekit::theme::TextUnits::ONE);
        assert_eq!(panel_origin(usable, (w, h)), ((1920 - w) / 2, 1040 - h - GAP));
    }
}
