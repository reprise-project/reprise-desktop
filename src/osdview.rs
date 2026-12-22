//! The on-screen panel of the media keys, the lock keys, the keyboard layout and the screen reader switch: one `reprisekit::controls::osd` box at
//! the bottom centre of the desktop icons' output, showing a report or one
//! line per display, replaced on every key and gone 1.5 s after the last. It fades in and out as
//! a popup (`popupfade`); a key while it shows redraws it at the opacity it had reached. Its
//! `layers.overlay` tree is tagged `SceneOwner::Osd`: the glass tree, then the buffer, which takes
//! the pointer on the panel only (the shadow passes it through). A click removes the panel.
//! Stays hidden while locked; the key still acted. Only a layout's name is told to a screen reader
//! ([`access`]), which speaks the lock keys itself.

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
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::utils::Rectangle;

use crate::compositor::{SceneOwner, State};
use crate::glass::{Backdrop, Pane, PaneShape};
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
    /// What the panel shows, None for no panel.
    pub showing: Option<Shown>,
}

/// What the panel shows, kept to draw it again in place.
#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    Report(Report),
    LockKey(LockKey, bool),
    /// One line per display for the value, drawn again in place as it changes.
    Lines(Value),
}

impl OsdView {
    /// The keyboard layout's name, while the panel shows one.
    pub fn layout(&self) -> Option<&str> {
        match &self.showing {
            Some(Shown::Report(Report::Layout(name))) => Some(name),
            _ => None,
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
        Report::Volume {
            level,
            muted,
            device,
        } => {
            let top = if boost || *level > 1.0 {
                repriseaudio::BOOST_TOP
            } else {
                1.0
            };
            let icon = if *muted {
                "audio-volume-muted"
            } else if *level < 0.34 {
                "audio-volume-low"
            } else if *level < 0.67 {
                "audio-volume-medium"
            } else {
                "audio-volume-high"
            };
            let title = if *muted {
                tr!("osd-muted")
            } else {
                tr!("osd-volume")
            };
            (
                Osd {
                    title,
                    meter: Some(Meter {
                        top,
                        ..Meter::new(*level, !*muted)
                    }),
                    device: device.clone(),
                },
                icon,
            )
        }
        Report::Mic { muted, device } => (
            Osd {
                title: if *muted {
                    tr!("osd-mic-muted")
                } else {
                    tr!("osd-mic-on")
                },
                meter: None,
                device: device.clone(),
            },
            if *muted {
                "microphone-sensitivity-muted"
            } else {
                "microphone-sensitivity-high"
            },
        ),
        Report::Kbd { level } => (
            Osd {
                title: tr!("osd-keyboard-backlight"),
                meter: meter(*level, true),
                device: None,
            },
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
            Osd {
                title: switched.title(),
                meter: None,
                device: None,
            },
            "preferences-desktop-accessibility",
        ),
        Report::Touchpad { on } => (
            Osd {
                title: if *on {
                    tr!("osd-touchpad-on")
                } else {
                    tr!("osd-touchpad-off")
                },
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
            if mode.on() {
                "airplane-mode-symbolic"
            } else {
                "network-wireless"
            },
        ),
        Report::RotationLock { locked } => (
            Osd {
                title: if *locked {
                    tr!("osd-rotation-on")
                } else {
                    tr!("osd-rotation-off")
                },
                meter: None,
                device: None,
            },
            if *locked {
                "rotation-locked-symbolic"
            } else {
                "rotation-allowed-symbolic"
            },
        ),
        Report::Layout(name) => (
            Osd {
                title: name.clone(),
                meter: None,
                device: None,
            },
            "input-keyboard",
        ),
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

/// The tree of the panel while it names a keyboard layout; its first one goes out as the bare root
/// (`access::staged`), so the alert is announced.
pub fn access(state: &State) -> Option<reprisekit::access::Tree> {
    use reprisekit::access::{ROOT, accesskit::Role};
    let (name, panel) = (state.osd.layout()?, state.osd.panel.as_ref()?);
    let mut tree = crate::access::root(Role::Window, &tr!("osd-access-name"), panel.rect);
    let r = Rect::new(0, 0, panel.rect.width, panel.rect.height);
    osd::access(&tr!("osd-layout-access", name = name), r, &mut tree, ROOT);
    Some(tree)
}

/// Where a panel of `size` goes in `usable`: centred `GAP` above its bottom edge, top-left kept inside.
fn panel_origin(usable: Rect, size: (i32, i32)) -> (i32, i32) {
    let x = usable.x + (usable.width - size.0) / 2;
    let y = usable.bottom() - size.1 - GAP;
    (x.max(usable.x), y.max(usable.y))
}

impl State {
    /// Show (or replace) the panel for `r` and restart the hide timer.
    pub fn show_osd(&mut self, r: &Report) {
        self.show_panel(Shown::Report(r.clone()));
    }

    /// Show (or replace) the panel of the lock key a key event turned, as `[osd]` asks.
    pub fn show_lock_osd(&mut self, before: &ModifiersState, after: &ModifiersState) {
        if let Some((key, on)) = lock_change(before, after, self.config.osd) {
            self.show_panel(Shown::LockKey(key, on));
        }
    }

    /// Show (or replace) one line per display for `value` and restart the hide timer.
    pub fn show_display_osd(&mut self, value: Value) {
        self.show_panel(Shown::Lines(value));
    }

    /// Redraw the display lines in place, keeping the hide timer, while they show.
    pub fn update_display_osd(&mut self) {
        if let Some(lines @ Shown::Lines(_)) = self.osd.showing.clone() {
            self.draw_panel(&lines, false);
        }
    }

    /// Draw the shown panel again in place, keeping the hide timer.
    pub fn redraw_osd(&mut self) {
        if let Some(shown) = self.osd.showing.clone() {
            self.draw_panel(&shown, false);
        }
    }

    fn show_panel(&mut self, shown: Shown) {
        let spoken = self.osd.layout().is_some();
        if self.draw_panel(&shown, true) {
            self.osd.showing = Some(shown);
        }
        if spoken || self.osd.layout().is_some() {
            crate::access::touch(self);
        }
    }

    /// Take the panel down while it shows a layout, whose switch was taken back.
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
        let (canvas, size) = match shown {
            Shown::Report(r) => {
                let Some((osd, icon_name)) = describe(r, self.config.sounds.allow_boost) else {
                    return false;
                };
                let icon = self
                    .icons
                    .get(icon_name, 32 * scale)
                    .unwrap_or_else(|| reprisekit::icon::fallback(&theme, 32 * scale));
                (
                    osd::draw(&theme, text, &osd, Some(&icon)),
                    osd::size(theme.text, osd.device.is_some()),
                )
            }
            Shown::LockKey(key, on) => (
                osd::draw_lock_key(&theme, text, *key, *on),
                osd::size(theme.text, false),
            ),
            Shown::Lines(value) => {
                let lines = self.displays.lines(*value);
                let size = osd::lines_size(lines.lines.len(), theme.text);
                (osd::draw_lines(&theme, text, &lines), size)
            }
        };
        self.show_canvas(canvas, size, restart_timer)
    }

    /// The theme at the OSD output's scale, and the output's target.
    fn osd_theme(&self) -> Option<(reprisekit::theme::Theme, crate::raster::Target)> {
        let out = self.first_output()?;
        let target = self.target_at(Some(&out));
        Some((self.config.theme.scaled(target.scale()), target))
    }

    /// Put `canvas` (a panel of `size` at scale 1) on the primary output in place of the last; false
    /// under that output's side's lock, where the panel stays hidden.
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
        let scale = self.draw_scale_at(Some(&out)).max(1);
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
        let mut backdrop = Backdrop::new(&self.glass);
        backdrop.set(scene, &self.glass, glass_tree, pane);
        let buffer: BufferId = scene.buffer_create(tree);
        scene.set_position(buffer, -m.left, -m.top);
        scene.set_input(
            buffer,
            Input::Rect(Rectangle::new((m.left, m.top).into(), size.into())),
        );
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
        let token = self
            .handle
            .insert_source(Timer::from_duration(HOLD), |_, _, state| {
                state.osd.timer = None;
                state.hide_osd();
                TimeoutAction::Drop
            });
        match token {
            Ok(t) => self.osd.timer = Some(t),
            Err(e) => log::warn!("osd: no hide timer: {}", e.error),
        }
    }

    pub fn hide_osd(&mut self) {
        if let Some(t) = self.osd.timer.take() {
            self.handle.remove(t);
        }
        if self.osd.layout().is_some() {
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
        p.backdrop
            .set(&mut self.scene, &self.glass, p.glass_tree, None);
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
            &Report::Volume {
                level: 1.2,
                muted: false,
                device: None,
            },
            true,
        )
        .unwrap();
        assert_eq!(
            osd.meter,
            Some(Meter {
                fraction: 1.2,
                enabled: true,
                top: 1.5
            })
        );
    }

    #[test]
    fn the_volume_icon_follows_the_level() {
        let name = |level: f64| {
            describe(
                &Report::Volume {
                    level,
                    muted: false,
                    device: None,
                },
                false,
            )
            .unwrap()
            .1
        };
        assert_eq!(name(0.0), "audio-volume-low");
        assert_eq!(name(0.5), "audio-volume-medium");
        assert_eq!(name(1.0), "audio-volume-high");
    }

    #[test]
    fn a_player_report_reads_as_a_sentence_without_a_meter() {
        let (osd, icon) = describe(
            &Report::Player {
                name: "Rhythmbox".into(),
                verb: "PlayPause",
            },
            false,
        )
        .unwrap();
        assert_eq!(osd.title, "Rhythmbox: Play / Pause");
        assert_eq!(osd.meter, None);
        assert_eq!(icon, "multimedia-player");
    }

    #[test]
    fn the_mic_says_which_way_it_went_and_names_its_device_without_a_meter() {
        let mic = |muted| Report::Mic {
            muted,
            device: Some("Built-in Microphone".into()),
        };
        let (osd, icon) = describe(&mic(true), false).unwrap();
        assert_eq!(osd.title, "Microphone muted");
        assert_eq!(osd.meter, None);
        assert_eq!(osd.device.as_deref(), Some("Built-in Microphone"));
        assert_eq!(icon, "microphone-sensitivity-muted");
        let (osd, icon) = describe(&mic(false), false).unwrap();
        assert_eq!(osd.title, "Microphone on");
        assert_eq!(osd.meter, None);
        assert_eq!(icon, "microphone-sensitivity-high");
    }

    #[test]
    fn the_keyboard_backlight_gets_a_live_meter() {
        let (osd, icon) = describe(&Report::Kbd { level: 0.5 }, false).unwrap();
        assert_eq!(osd.title, "Keyboard backlight");
        assert_eq!(osd.meter, Some(Meter::new(0.5, true)));
        assert_eq!(icon, "keyboard-brightness");
    }

    #[test]
    fn the_radio_reads_on_off_or_held_by_hardware_without_a_meter() {
        let wifi = |on, held| describe(&Report::Wifi(WifiTurn { on, held }), false).unwrap();
        let (osd, icon) = wifi(true, false);
        assert_eq!(osd.title, "Wireless on");
        assert_eq!(osd.meter, None);
        assert_eq!(icon, "network-wireless");
        assert_eq!(wifi(false, false).0.title, "Wireless off");
        assert_eq!(
            wifi(true, true).0.title,
            "Wireless held off by a hardware switch",
            "only the soft block turned"
        );
        assert_eq!(wifi(false, true).0.title, "Wireless off");
    }

    #[test]
    fn the_screen_reader_line_says_on_off_missing_or_not_started() {
        use crate::screenreader::Switched;
        for (switched, title) in [
            (Switched::On, "Screen reader on"),
            (Switched::Off, "Screen reader off"),
            (Switched::Missing, "No screen reader installed"),
            (Switched::Failed, "The screen reader did not start"),
        ] {
            let (osd, icon) = describe(&Report::ScreenReader(switched), false).unwrap();
            assert_eq!(osd.title, title);
            assert_eq!(osd.meter, None);
            assert_eq!(icon, "preferences-desktop-accessibility");
        }
    }

    #[test]
    fn the_touchpad_reads_on_or_off_without_a_meter() {
        let (osd, icon) = describe(&Report::Touchpad { on: true }, false).unwrap();
        assert_eq!(osd.title, "Touchpad on");
        assert_eq!(osd.meter, None);
        assert_eq!(icon, "input-touchpad");
        let (osd, _) = describe(&Report::Touchpad { on: false }, false).unwrap();
        assert_eq!(osd.title, "Touchpad off");
    }

    #[test]
    fn airplane_mode_reads_on_off_or_held_by_hardware_without_a_meter() {
        let (osd, icon) = describe(&Report::Airplane(Mode::On), false).unwrap();
        assert_eq!(osd.title, "Airplane mode on");
        assert_eq!(osd.meter, None);
        assert_eq!(icon, "airplane-mode-symbolic");
        let (osd, icon) = describe(&Report::Airplane(Mode::Off), false).unwrap();
        assert_eq!(osd.title, "Airplane mode off");
        assert_eq!(icon, "network-wireless");
        let (osd, icon) = describe(&Report::Airplane(Mode::Killed), false).unwrap();
        assert_eq!(osd.title, "Turned off by a hardware switch");
        assert_eq!(icon, "airplane-mode-symbolic");
    }

    #[test]
    fn the_rotation_lock_panel_says_whether_the_screen_is_held() {
        let (osd, icon) = describe(&Report::RotationLock { locked: true }, false).unwrap();
        assert_eq!((osd.title.as_str(), osd.meter), ("Rotation lock on", None));
        assert_eq!(icon, "rotation-locked-symbolic");
        let (osd, icon) = describe(&Report::RotationLock { locked: false }, false).unwrap();
        assert_eq!(osd.title, "Rotation lock off");
        assert_eq!(icon, "rotation-allowed-symbolic");
    }

    #[test]
    fn a_lock_key_turning_shows_its_panel_unless_osd_turns_it_off() {
        let mods = |caps_lock, num_lock| ModifiersState {
            caps_lock,
            num_lock,
            ..Default::default()
        };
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
        assert_eq!(
            lock_change(&mods(true, true), &mods(true, true), all),
            None,
            "no change"
        );
        let no_caps = OsdConfig {
            caps_lock: false,
            ..all
        };
        assert_eq!(
            lock_change(&mods(false, false), &mods(true, false), no_caps),
            None
        );
        assert_eq!(
            lock_change(&mods(false, false), &mods(true, true), no_caps),
            Some((LockKey::Num, true))
        );
        let no_num = OsdConfig {
            num_lock: false,
            ..all
        };
        assert_eq!(
            lock_change(&mods(false, false), &mods(false, true), no_num),
            None
        );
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
        assert!(
            (got - half).abs() < 0.02,
            "it goes on from {half}, got {got}"
        );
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
        assert!(
            (got - out).abs() < 0.02,
            "it comes back from {out}, got {got}"
        );
    }

    #[test]
    fn the_panel_sits_centred_above_the_usable_areas_bottom() {
        let usable = Rect::new(0, 0, 1920, 1040);
        assert_eq!(
            panel_origin(usable, (osd::W, osd::H)),
            ((1920 - osd::W) / 2, 1040 - osd::H - GAP)
        );
        let (w, h) = osd::lines_size(3, reprisekit::theme::TextUnits::ONE);
        assert_eq!(
            panel_origin(usable, (w, h)),
            ((1920 - w) / 2, 1040 - h - GAP)
        );
    }
}
