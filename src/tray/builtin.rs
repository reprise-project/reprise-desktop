//! The tray cells the compositor draws itself: the StickyKeys, key delay (SlowKeys and BounceKeys), MouseKeys and keyboard layout indicators before the StatusNotifier items, and after them the displays cell, the notification bell, the screen recording's stop button, a delayed screenshot's countdown and the privacy indicators nearest the clock. A new indicator is one more variant here.

use crate::compositor::State;
use crate::input::{BTN_LEFT, BTN_RIGHT};
use crate::media::Value;
use crate::notifylog::Suppress;
use crate::raster::{Canvas, Rect};
use reprisekit::classic::indicator;
use reprisekit::icon::ICON_SIZE;
use reprisekit::interfaces;
use reprisekit::tr;
use reprisekit::trayart::{MouseButton, SystemIcon, TrayArt};
use smithay::output::Output;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin {
    StickyKeys,
    /// SlowKeys or BounceKeys, while either is on: one cell for both.
    KeyDelay,
    /// MouseKeys, while it is on: which button the keys click, whether it is held, or paused while
    /// Num Lock is off.
    MouseKeys,
    Layout,
    /// Every display's brightness and night light: the sun, warm while night light is warming.
    Displays,
    Notifications,
    /// A screen recording runs: a click stops it.
    Recording,
    /// A delayed screenshot waits: the seconds left; a click cancels it.
    Countdown,
    Sharing,
    Microphone,
    Camera,
    Location,
}

impl Builtin {
    /// Whether the cell sits before the StatusNotifier items rather than after them.
    pub fn leads(self) -> bool {
        matches!(
            self,
            Builtin::StickyKeys | Builtin::KeyDelay | Builtin::MouseKeys | Builtin::Layout
        )
    }

    /// Whether the cell says that something is shared, recorded or captured: a
    /// bar short of room keeps it longest.
    pub fn live(self) -> bool {
        matches!(
            self,
            Builtin::Recording
                | Builtin::Sharing
                | Builtin::Microphone
                | Builtin::Camera
                | Builtin::Location
        )
    }
}

pub fn shown(state: &State) -> Vec<Builtin> {
    let off = |icon| state.config.taskbar.icons_off.contains(&icon);
    [
        (
            Builtin::StickyKeys,
            crate::keyfilter::shown(&state.key_input.aids),
        ),
        (
            Builtin::KeyDelay,
            crate::keyfilter::delay_shown(&state.key_input.aids),
        ),
        (
            Builtin::MouseKeys,
            crate::mousekeys::shown(&state.key_input.mouse_keys),
        ),
        (
            Builtin::Layout,
            state.key_input.layouts.switchable() && !off(SystemIcon::Layout),
        ),
        (Builtin::Displays, crate::displays::cell_shown(state)),
        (
            Builtin::Notifications,
            (state.notify.log.bell_shown() || state.notify.quiet.automatic())
                && !off(SystemIcon::Notifications),
        ),
        (Builtin::Recording, state.recording.is_some()),
        (Builtin::Countdown, state.shot_countdown().is_some()),
        (Builtin::Sharing, state.privacy.dot_shown()),
        (Builtin::Microphone, state.privacy.mic_shown()),
        (Builtin::Camera, state.privacy.camera_shown()),
        (Builtin::Location, state.location.shown()),
    ]
    .into_iter()
    .filter_map(|(b, on)| on.then_some(b))
    .collect()
}

/// What cell `b` draws, `px` square, in the interface's style; None while its state is not here.
pub fn icon(state: &mut State, b: Builtin, px: i32) -> Option<Canvas> {
    match b {
        Builtin::Layout => {
            let layouts = &state.key_input.layouts;
            let short = layouts.active().map_or("", |d| d.short.as_str());
            Some(text_cell(state, short, px))
        }
        Builtin::Countdown => {
            let left = tr!("bar-shot-countdown-cell", seconds = state.shot_countdown()?);
            Some(text_cell(state, &left, px))
        }
        _ => {
            let art = art(state, b)?;
            Some(interfaces::tray_art(state.config.interface, art, px))
        }
    }
}

/// What cell `b` shows, for the cells that show a picture.
fn art(state: &State, b: Builtin) -> Option<TrayArt> {
    Some(match b {
        Builtin::StickyKeys => {
            let f = &state.key_input.aids.filter;
            TrayArt::StickyKeys {
                held: f.latched() | f.locked(),
                locked: f.locked() != 0,
            }
        }
        Builtin::KeyDelay => TrayArt::KeyDelay,
        Builtin::MouseKeys => {
            let m = &state.key_input.mouse_keys.model;
            let pick = match m.pick() {
                crate::input::BTN_MIDDLE => MouseButton::Middle,
                BTN_RIGHT => MouseButton::Right,
                _ => MouseButton::Left,
            };
            TrayArt::MouseKeys {
                pick,
                held: m.held().is_some(),
                paused: m.paused(crate::mousekeys::num_lock(state)),
            }
        }
        Builtin::Displays => TrayArt::Displays {
            warm: crate::nightlight::warming(&state.night),
        },
        Builtin::Notifications => {
            let log = &state.notify.log;
            TrayArt::Bell {
                unseen: log.unseen,
                dnd: log.dnd || state.notify.quiet.automatic(),
            }
        }
        Builtin::Recording => TrayArt::Recording,
        Builtin::Sharing => TrayArt::Sharing,
        Builtin::Microphone => TrayArt::Microphone,
        Builtin::Camera => TrayArt::Camera,
        Builtin::Location => TrayArt::Location,
        Builtin::Layout | Builtin::Countdown => return None,
    })
}

/// A `px` square cell with `text` in it, as the layout indicator draws its language.
fn text_cell(state: &State, text: &str, px: i32) -> Canvas {
    let theme = &state.config.theme;
    let size = theme.text.base_px(theme.fonts.size_px) * px as u32 / ICON_SIZE as u32;
    indicator::draw_layout(&state.text, &theme.colors, text, px, size)
}

/// Cell `b`'s tooltip, also its name for a screen reader; None for a layout cell with no active layout.
pub fn label(state: &State, b: Builtin) -> Option<String> {
    match b {
        Builtin::StickyKeys => Some(crate::keyfilter::tip(&state.key_input.aids)),
        Builtin::KeyDelay => Some(crate::keyfilter::delay_tip(&state.key_input.aids)),
        Builtin::MouseKeys => Some(crate::mousekeys::tip(
            &state.key_input.mouse_keys,
            crate::mousekeys::num_lock(state),
        )),
        Builtin::Layout => Some(state.key_input.layouts.active()?.description.clone()),
        Builtin::Displays => Some(crate::displays::tip(state)),
        Builtin::Notifications => {
            let log = &state.notify.log;
            let quiet = Suppress {
                manual: log.dnd,
                ..state.notify.quiet
            };
            let until = log.dnd_until.map(crate::taskbar::time_text);
            Some(bell_tip(log.unseen, quiet, until.as_deref()))
        }
        Builtin::Recording => (state.recording.as_ref()).map(crate::screenrecord::tip),
        Builtin::Countdown => {
            let seconds = state.shot_countdown()?;
            Some(tr!("bar-shot-countdown", seconds = seconds))
        }
        Builtin::Sharing => Some(crate::privacy::sharing_tip(state)),
        Builtin::Microphone => Some(state.privacy.mic_tip()),
        Builtin::Camera => Some(crate::privacy::camera_tip(state)),
        Builtin::Location => Some(crate::location::tip(state)),
    }
}

/// `until`: the end time of a timed Do Not Disturb.
fn bell_tip(unseen: usize, quiet: Suppress, until: Option<&str>) -> String {
    let count = match unseen {
        0 => tr!("bar-bell-none"),
        n => tr!("bar-bell-unseen", count = n),
    };
    let why = if quiet.manual {
        until
            .map(|t| tr!("bar-bell-until", time = t))
            .unwrap_or_default()
    } else if quiet.fullscreen_focus {
        tr!("bar-bell-fullscreen")
    } else if quiet.sharing {
        tr!("bar-bell-sharing")
    } else if quiet.scheduled {
        tr!("bar-bell-scheduled")
    } else {
        return count;
    };
    format!("{count}\n{}", tr!("bar-bell-dnd", why = why))
}

/// A pointer button on cell `b`, which sits at `cell` (layout coordinates) on `output`'s taskbar.
pub fn click(state: &mut State, output: &Output, b: Builtin, cell: Rect, button: u32) {
    match b {
        Builtin::Layout if button == BTN_LEFT || button == BTN_RIGHT => {
            state.open_layout_menu(output, cell)
        }
        Builtin::Displays if button == BTN_LEFT => crate::displaysview::toggle(state, output, cell),
        Builtin::Displays if button == BTN_RIGHT => {
            crate::displaysview::close(state);
            crate::nightlight::open_menu(state, output, cell)
        }
        Builtin::Notifications if button == BTN_LEFT => {
            crate::notifycenter::toggle(state, output, cell)
        }
        Builtin::Notifications if button == BTN_RIGHT => {
            crate::notifycenter::close(state);
            crate::notifydnd::open_from_bell(state, output, cell)
        }
        Builtin::StickyKeys if button == BTN_LEFT => {
            state.spawn_argv_activated(&crate::keyfilter::Aid::StickyKeys.settings_argv())
        }
        Builtin::KeyDelay if button == BTN_LEFT => state.spawn_argv_activated(
            &crate::keyfilter::delay_settings_argv(&state.key_input.aids),
        ),
        Builtin::MouseKeys if button == BTN_LEFT => {
            state.spawn_argv_activated(&crate::keyfilter::Aid::MouseKeys.settings_argv())
        }
        Builtin::Recording if button == BTN_LEFT => state.stop_recording(),
        Builtin::Countdown if button == BTN_LEFT => {
            state.cancel_waiting_shot();
        }
        Builtin::Sharing if button == BTN_LEFT || button == BTN_RIGHT => {
            crate::sharingmenu::open(state, output, cell)
        }
        // The other indicators only tell; a click on them does nothing.
        Builtin::StickyKeys
        | Builtin::KeyDelay
        | Builtin::MouseKeys
        | Builtin::Layout
        | Builtin::Displays
        | Builtin::Notifications
        | Builtin::Recording
        | Builtin::Countdown
        | Builtin::Sharing
        | Builtin::Microphone
        | Builtin::Camera
        | Builtin::Location => {}
    }
}

/// A wheel step on cell `b`, with the axis event's `discrete` and `continuous` (see [`reprisekit::pointer::WheelCarry::notches`]): the displays cell steps every display's brightness up or down.
pub fn scroll(state: &mut State, b: Builtin, horizontal: bool, discrete: i32, continuous: f64) {
    if b != Builtin::Displays || horizontal {
        return;
    }
    let steps = -state.displays.wheel.notches(discrete, continuous);
    if steps != 0 {
        crate::displays::step(state, None, Value::Brightness, steps);
        state.show_display_osd(Value::Brightness);
    }
}

/// Whether the open menu is cell `b`'s own, so a click on the cell closes it.
pub fn menu_open(state: &State, b: Builtin) -> bool {
    use crate::menuview::MenuKind;
    matches!(
        (b, state.menus.first().map(|m| &m.kind)),
        (Builtin::Layout, Some(MenuKind::Layouts(_)))
            | (Builtin::Displays, Some(MenuKind::NightLight(_)))
            | (Builtin::Notifications, Some(MenuKind::Dnd(_)))
            | (Builtin::Sharing, Some(MenuKind::Sharing(_)))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_and_bell_cells_leave_the_bar_when_turned_off() {
        let mut h = crate::harness::Harness::new();
        let described = |short: &str| reprisefs::xkb::Described {
            short: short.into(),
            description: short.into(),
        };
        h.state.key_input.layouts.labels = vec![described("EN"), described("HU")];
        h.state.notify.log.dnd = true;
        let cells = |h: &crate::harness::Harness| {
            let mut c = shown(&h.state);
            c.retain(|b| matches!(b, Builtin::Layout | Builtin::Notifications));
            c
        };
        assert_eq!(cells(&h), [Builtin::Layout, Builtin::Notifications]);
        h.state.config.taskbar.icons_off = vec![SystemIcon::Layout];
        assert_eq!(cells(&h), [Builtin::Notifications]);
        h.state.config.taskbar.icons_off = vec![SystemIcon::Notifications];
        assert_eq!(cells(&h), [Builtin::Layout]);
    }

    #[test]
    fn the_key_delay_cell_follows_slow_and_bounce_keys_live() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let drawn = |h: &crate::harness::Harness| {
            (h.state.bar_shared.builtin_icons.iter()).any(|(b, _, _)| *b == Builtin::KeyDelay)
        };
        assert!(!shown(&h.state).contains(&Builtin::KeyDelay));
        h.state.config.accessibility.bounce_keys = true;
        h.state.aids_configured();
        assert!(shown(&h.state).contains(&Builtin::KeyDelay));
        assert!(drawn(&h), "the bar redraws with the cell");
        let tip = label(&h.state, Builtin::KeyDelay).unwrap();
        assert!(tip.starts_with("BounceKeys"), "{tip}");
        h.state.config.accessibility.slow_keys = true;
        h.state.aids_configured();
        let cells = shown(&h.state);
        assert_eq!(
            cells.iter().filter(|b| **b == Builtin::KeyDelay).count(),
            1,
            "one cell for both"
        );
        assert_eq!(
            label(&h.state, Builtin::KeyDelay),
            Some(crate::keyfilter::delay_tip(&h.state.key_input.aids))
        );
        h.state.config.accessibility.slow_keys = false;
        h.state.config.accessibility.bounce_keys = false;
        h.state.aids_configured();
        assert!(!shown(&h.state).contains(&Builtin::KeyDelay));
    }

    #[test]
    fn the_bell_tip_counts_what_is_new() {
        let none = Suppress::default();
        assert_eq!(bell_tip(0, none, None), "Notifications");
        assert_eq!(bell_tip(1, none, None), "1 new notification");
        let manual = Suppress {
            manual: true,
            sharing: true,
            ..none
        };
        assert_eq!(
            bell_tip(4, manual, None),
            "4 new notifications\nDo not disturb is on"
        );
        assert_eq!(
            bell_tip(0, manual, Some("09:00")),
            "Notifications\nDo not disturb is on until 09:00"
        );
    }

    #[test]
    fn the_bell_tip_says_why_do_not_disturb_turned_itself_on() {
        let none = Suppress::default();
        let tip = |s| {
            bell_tip(0, s, None)
                .lines()
                .nth(1)
                .unwrap_or_default()
                .to_string()
        };
        let full = Suppress {
            fullscreen_focus: true,
            sharing: true,
            ..none
        };
        assert_eq!(
            tip(full),
            "Do not disturb is on while a full-screen window has focus"
        );
        let shared = Suppress {
            sharing: true,
            ..none
        };
        assert_eq!(
            tip(shared),
            "Do not disturb is on while the screen is shared"
        );
        let quiet = Suppress {
            scheduled: true,
            ..none
        };
        assert_eq!(tip(quiet), "Do not disturb is on during quiet hours");
    }
}
