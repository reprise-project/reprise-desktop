//! The speaker in the notification area: what reprise-sound shows on its
//! `reprisetray` item (icon name, tooltip, the mute toggle in the menu) and
//! what a click on it means: one click opens the volume popup, two inside the
//! double-click interval open Volume Control, the menu's bold row. The D-Bus
//! side is `reprisetray`'s.

use std::time::{Duration, Instant};

use reprisekit::art::printbadge::{self, Badge};
use reprisekit::art::standin;
use reprisekit::pointer::DOUBLE_CLICK_SLOP;
use reprisekit::tr;
use reprisekit::trayart::{TrayArt, Volume};
use reprisetray::{Config, Icon, Msg, Node, Raise, Rows, Shown};

pub const BUS_NAME: &str = "reprise.sound";

/// What the tray asks the app to do.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum TrayMsg {
    /// Left click at its click point (`Msg::Activate`): the volume popup,
    /// or with a second one Volume Control.
    Activate(i32, i32),
    /// Adjust Audio Properties: the sheet.
    Properties,
    /// Open Volume Control: the mixer window.
    VolumeControl,
    ToggleMute,
    /// Wheel over the icon; positive is up.
    Scroll(i32),
    Exit,
}

/// The most wheel steps one message counts for.
const WHEEL_MAX: i32 = 20;

/// What a tray event means here. A middle click toggles mute without
/// opening the popup.
pub fn translate(msg: Msg) -> Option<TrayMsg> {
    Some(match msg {
        Msg::Activate(x, y) => TrayMsg::Activate(x, y),
        Msg::SecondaryActivate => TrayMsg::ToggleMute,
        // Any bus peer can send a delta; a full sweep of the slider is
        // twenty 5 % steps, so nothing past that means anything.
        Msg::Scroll(delta) => TrayMsg::Scroll(delta.clamp(-WHEEL_MAX, WHEEL_MAX)),
        Msg::Clicked(_) => return menu(false, true).translate(msg),
        Msg::BalloonClicked(_) | Msg::BalloonButton(..) => return None,
    })
}

/// The tray menu: the mixer window, the bold default, then the
/// properties sheet, the mute toggle (greyed without a `device`) and Exit.
pub fn menu(muted: bool, device: bool) -> Rows<TrayMsg> {
    let mut rows = Rows::default();
    rows.add(TrayMsg::VolumeControl, |id| {
        Node::row(id, tr!("menu-volume-control"))
            .marked()
            .as_default()
    })
    .add(TrayMsg::Properties, |id| {
        Node::row(id, tr!("menu-properties")).marked()
    })
    .add(TrayMsg::ToggleMute, |id| Node {
        enabled: device,
        ..Node::toggle(id, tr!("menu-mute"), muted).marked()
    })
    .separator()
    .add(TrayMsg::Exit, |id| Node::row(id, tr!("menu-exit")).marked());
    rows
}

pub fn menu_nodes(muted: bool, device: bool) -> Vec<Node> {
    menu(muted, device).into_nodes()
}

/// The default output's volume and mute, `None` when there is no output device.
pub type Level = Option<(f64, bool)>;

/// The theme icon [`no_device_icon`] badges.
pub const NO_DEVICE_BASE: &str = "audio-volume-muted";

/// The one line the host shows when the pointer rests on the icon, also the item's name.
pub fn tooltip_text(level: Level) -> String {
    match level {
        None => tr!("tip-no-device"),
        Some((_, true)) => tr!("tip-muted"),
        Some((volume, false)) => tr!(
            "tip-volume",
            percent = ((volume * 100.0).round() as i64).to_string()
        ),
    }
}

/// The theme icon for `level`; `None` with no device, which wears [`no_device_icon`].
pub fn icon_name(level: Level) -> Option<&'static str> {
    level.map(|(volume, mute)| repriseaudio::icon_for(volume, mute))
}

/// Tray cell sizes the no-device icon is drawn at.
const CELL_PX: [i32; 5] = [16, 24, 32, 48, 64];

/// The theme's [`NO_DEVICE_BASE`] wearing the error badge, at the sizes a tray cell's badge takes
/// (half the cell) for each of [`CELL_PX`]. With `drawn`, for a theme that has no such icon,
/// Reprise's speaker at those sizes stands in for it.
pub fn no_device_icon(drawn: bool) -> Icon {
    let badge = CELL_PX
        .map(|px| (px / 2, printbadge::sized(Badge::Error, px / 2).to_argb_be()))
        .into();
    let speaker = match drawn {
        false => Icon::Name(NO_DEVICE_BASE.into()),
        true => Icon::Pixmaps(
            CELL_PX
                .map(|px| (px, standin::draw(&["audio-speakers"], px, 1).to_argb_be()))
                .into(),
        ),
    };
    Icon::Badged(Box::new(speaker), badge)
}

/// The item's icon: theme icon `name` ([`icon_name`]), else [`no_device_icon`], with the same
/// picture as [`TrayArt`] for a host that draws its own.
pub fn icon(name: Option<&'static str>, drawn: bool) -> Icon {
    let (own, volume) = match name {
        None => (no_device_icon(drawn), Volume::NoDevice),
        Some(name) => {
            let volume = match name {
                "audio-volume-muted" => Volume::Muted,
                "audio-volume-low" => Volume::Low,
                "audio-volume-medium" => Volume::Medium,
                _ => Volume::High,
            };
            (Icon::Name(name.into()), volume)
        }
    };
    Icon::Art(TrayArt::Volume(volume).id(), Box::new(own))
}

/// Everything the item shows for an icon, tooltip, mute state and whether there is a device.
pub fn shown(icon: Icon, tip: String, muted: bool, device: bool) -> Shown {
    Shown {
        icon,
        tip,
        active: true,
        nodes: menu_nodes(muted, device),
    }
}

/// How long the device list stays empty before the tray says there is no device. A login before
/// WirePlumber made the nodes, a PipeWire restart or a profile switch empties it for a moment.
pub const NO_DEVICE_HOLD: Duration = Duration::from_millis(1500);

/// Holds back the no-device state until the device list has stayed empty for [`NO_DEVICE_HOLD`].
#[derive(Default)]
pub struct NoDeviceHold {
    empty_since: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Settled {
    Show(Level),
    /// Keep what the item shows. `wake_in` is set on the call that starts a hold: the wake then
    /// ends it.
    Keep {
        wake_in: Option<Duration>,
    },
}

impl NoDeviceHold {
    pub fn settle(&mut self, level: Level, now: Instant) -> Settled {
        if level.is_some() {
            self.empty_since = None;
            return Settled::Show(level);
        }
        match self.empty_since {
            None => {
                self.empty_since = Some(now);
                Settled::Keep {
                    wake_in: Some(NO_DEVICE_HOLD),
                }
            }
            Some(t) if now.duration_since(t) >= NO_DEVICE_HOLD => Settled::Show(None),
            Some(_) => Settled::Keep { wake_in: None },
        }
    }
}

/// Tells a single click on the icon from a double one. The first press is
/// held for the double-click interval; a second inside it and within
/// [`DOUBLE_CLICK_SLOP`] of it makes a double, and when none comes `due`
/// hands the first back. A second press too far away starts over.
#[derive(Default)]
pub struct ClickGate {
    first: Option<(Instant, (i32, i32))>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// Wait the interval out, then `due` gives the point back.
    First,
    Double,
}

impl ClickGate {
    pub fn press(&mut self, now: Instant, at: (i32, i32), interval: Duration) -> Press {
        match self.first.take() {
            Some((t, first))
                if now.duration_since(t) < interval
                    && (at.0 - first.0).abs() <= DOUBLE_CLICK_SLOP
                    && (at.1 - first.1).abs() <= DOUBLE_CLICK_SLOP =>
            {
                Press::Double
            }
            _ => {
                self.first = Some((now, at));
                Press::First
            }
        }
    }

    /// The first press's point, once the interval has passed without a
    /// second.
    pub fn due(&mut self, now: Instant, interval: Duration) -> Option<(i32, i32)> {
        match self.first {
            Some((t, at)) if now.duration_since(t) >= interval => {
                self.first = None;
                Some(at)
            }
            _ => None,
        }
    }
}

/// Bring the tray item up; see `reprisetray::start`.
pub fn start(waker: repriseapp::Waker) -> reprisetray::Started {
    let config = Config {
        bus_name: BUS_NAME,
        id: "reprise-sound",
        title: tr!("tray-title"),
        notify_icon: "audio-volume-high",
        // A second instance raises the sheet through the Properties row:
        // Activate would wait out a double click and open the popup.
        raise: Raise::MenuRow(Rows::id(&TrayMsg::Properties)),
    };
    reprisetray::start(
        config,
        shown(
            icon(Some("audio-volume-high"), false),
            tr!("tray-title"),
            false,
            true,
        ),
        std::sync::Arc::new(move || waker.wake()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_has_five_rows() {
        let nodes = menu_nodes(false, true);
        assert_eq!(nodes.len(), 5);
        assert_eq!(nodes[0].id, Rows::id(&TrayMsg::VolumeControl));
        assert_eq!(nodes[0].label, "Open Volume Control");
        assert!(nodes[0].default, "Open Volume Control is the bold default");
        assert_eq!(nodes.iter().filter(|n| n.default).count(), 1);
        assert_eq!(nodes[1].id, Rows::id(&TrayMsg::Properties));
        assert_eq!(nodes[1].label, "Adjust Audio Properties");
        assert_eq!(nodes[2].id, Rows::id(&TrayMsg::ToggleMute));
        assert_eq!(nodes[2].label, "Mute");
        assert_eq!(nodes[2].toggle, Some(false));
        assert!(nodes[2].enabled);
        assert!(nodes[3].separator);
        assert_eq!(nodes[4].id, Rows::id(&TrayMsg::Exit));
        assert_eq!(nodes[4].label, "Exit");
    }

    #[test]
    fn mute_row_follows_the_state() {
        assert_eq!(menu_nodes(true, true)[2].toggle, Some(true));
        assert_eq!(menu_nodes(false, true)[2].toggle, Some(false));
    }

    #[test]
    fn with_no_device_the_mute_row_greys() {
        let nodes = menu_nodes(false, false);
        assert_eq!(nodes[2].id, Rows::id(&TrayMsg::ToggleMute));
        assert!(!nodes[2].enabled);
        assert!(
            nodes
                .iter()
                .filter(|n| n.id != nodes[2].id)
                .all(|n| n.enabled)
        );
    }

    #[test]
    fn clicks_map_to_the_rows() {
        assert_eq!(
            translate(Msg::Activate(3, 4)),
            Some(TrayMsg::Activate(3, 4))
        );
        assert_eq!(
            translate(Rows::clicked(&TrayMsg::Properties)),
            Some(TrayMsg::Properties)
        );
        assert_eq!(
            translate(Rows::clicked(&TrayMsg::VolumeControl)),
            Some(TrayMsg::VolumeControl)
        );
        assert_eq!(translate(Msg::SecondaryActivate), Some(TrayMsg::ToggleMute));
        assert_eq!(
            translate(Rows::clicked(&TrayMsg::ToggleMute)),
            Some(TrayMsg::ToggleMute)
        );
        assert_eq!(
            translate(Rows::clicked(&TrayMsg::Exit)),
            Some(TrayMsg::Exit)
        );
        assert_eq!(translate(Msg::Clicked(menu_nodes(false, true)[3].id)), None);
        assert_eq!(translate(Msg::Scroll(-1)), Some(TrayMsg::Scroll(-1)));
        // A peer's absurd delta is a full sweep, not an overflow later.
        assert_eq!(translate(Msg::Scroll(i32::MAX)), Some(TrayMsg::Scroll(20)));
        assert_eq!(translate(Msg::Scroll(i32::MIN)), Some(TrayMsg::Scroll(-20)));
    }

    const MS500: Duration = Duration::from_millis(500);

    #[test]
    fn a_lone_press_opens_the_popup_once_the_interval_passes() {
        let t0 = Instant::now();
        let mut g = ClickGate::default();
        assert_eq!(g.press(t0, (5, 6), MS500), Press::First);
        assert_eq!(
            g.due(t0 + MS500 / 2, MS500),
            None,
            "still waiting for a second press"
        );
        assert_eq!(g.due(t0 + MS500, MS500), Some((5, 6)));
        assert_eq!(g.due(t0 + MS500 * 2, MS500), None, "and only once");
    }

    #[test]
    fn a_second_press_cancels_the_popup() {
        let t0 = Instant::now();
        let mut g = ClickGate::default();
        g.press(t0, (5, 6), MS500);
        assert_eq!(g.press(t0 + MS500 / 2, (5, 6), MS500), Press::Double);
        assert_eq!(g.due(t0 + MS500 * 2, MS500), None);
    }

    #[test]
    fn a_late_second_press_starts_over() {
        let t0 = Instant::now();
        let mut g = ClickGate::default();
        g.press(t0, (5, 6), MS500);
        assert_eq!(g.press(t0 + MS500 * 2, (7, 8), MS500), Press::First);
        assert_eq!(g.due(t0 + MS500 * 3, MS500), Some((7, 8)));
    }

    #[test]
    fn a_second_press_past_the_slop_starts_over() {
        let t0 = Instant::now();
        let mut g = ClickGate::default();
        g.press(t0, (5, 6), MS500);
        let near = (5 + DOUBLE_CLICK_SLOP, 6 - DOUBLE_CLICK_SLOP);
        assert_eq!(g.press(t0 + MS500 / 4, near, MS500), Press::Double);
        g.press(t0 + MS500, (5, 6), MS500);
        let far = (5 + DOUBLE_CLICK_SLOP + 1, 6);
        assert_eq!(g.press(t0 + MS500 * 5 / 4, far, MS500), Press::First);
        assert_eq!(g.due(t0 + MS500 * 9 / 4, MS500), Some(far));
    }

    #[test]
    fn tooltip_reads_as_a_percentage() {
        assert_eq!(tooltip_text(Some((0.64, false))), "Volume: 64%");
        assert_eq!(tooltip_text(Some((1.0, false))), "Volume: 100%");
        assert_eq!(tooltip_text(Some((0.0, false))), "Volume: 0%");
        assert_eq!(tooltip_text(Some((0.645, true))), "Volume: Muted");
    }

    #[test]
    fn with_no_device_the_speaker_says_so_instead_of_muted() {
        assert_eq!(tooltip_text(None), "Volume: No audio device");
        assert_eq!(icon_name(Some((0.0, true))), Some("audio-volume-muted"));
        assert_eq!(icon_name(None), None, "no device wears its own picture");
        let art = |level| match icon(icon_name(level), false) {
            Icon::Art(id, _) => TrayArt::parse(&id),
            _ => None,
        };
        assert_eq!(art(Some((0.0, true))), Some(TrayArt::Volume(Volume::Muted)));
        assert_eq!(
            art(Some((0.5, false))),
            Some(TrayArt::Volume(Volume::Medium))
        );
        assert_eq!(art(None), Some(TrayArt::Volume(Volume::NoDevice)));
    }

    #[test]
    fn no_device_shows_only_once_the_list_stayed_empty_for_the_hold() {
        let t0 = Instant::now();
        let sink = Some((0.5, false));
        let mut h = NoDeviceHold::default();
        assert_eq!(h.settle(sink, t0), Settled::Show(sink));
        assert_eq!(
            h.settle(None, t0),
            Settled::Keep {
                wake_in: Some(NO_DEVICE_HOLD)
            },
            "an empty list starts the hold and asks for the wake that ends it"
        );
        let almost = t0 + NO_DEVICE_HOLD - Duration::from_millis(1);
        assert_eq!(h.settle(None, almost), Settled::Keep { wake_in: None });
        assert_eq!(h.settle(None, t0 + NO_DEVICE_HOLD), Settled::Show(None));
        assert_eq!(h.settle(None, t0 + NO_DEVICE_HOLD * 2), Settled::Show(None));
    }

    #[test]
    fn a_device_back_inside_the_hold_cancels_it() {
        let t0 = Instant::now();
        let sink = Some((0.5, true));
        let mut h = NoDeviceHold::default();
        h.settle(None, t0);
        assert_eq!(h.settle(sink, t0 + NO_DEVICE_HOLD / 2), Settled::Show(sink));
        let t1 = t0 + NO_DEVICE_HOLD;
        assert_eq!(
            h.settle(None, t1),
            Settled::Keep {
                wake_in: Some(NO_DEVICE_HOLD)
            },
            "the next empty list holds from its own start"
        );
        assert_eq!(
            h.settle(None, t1 + NO_DEVICE_HOLD / 2),
            Settled::Keep { wake_in: None }
        );
    }

    #[test]
    fn the_no_device_picture_is_the_speaker_with_the_error_badge() {
        let Icon::Badged(speaker, badge) = no_device_icon(false) else {
            panic!("a badged icon");
        };
        assert_eq!(*speaker, Icon::Name("audio-volume-muted".into()));
        let sizes: Vec<_> = badge.iter().map(|(px, argb)| (*px, argb.len())).collect();
        let want = [8, 12, 16, 24, 32].map(|px| (px, px as usize * px as usize * 4));
        assert_eq!(sizes, want);
        let (_, argb) = &badge[0];
        assert_eq!(
            argb[(8 + 1) * 4..][..4],
            [0xff, 0xc8, 0, 0],
            "the error badge's red disc"
        );
    }

    #[test]
    fn a_theme_without_the_speaker_gets_reprises_under_the_badge() {
        let Icon::Badged(speaker, badge) = no_device_icon(true) else {
            panic!("a badged icon");
        };
        let Icon::Pixmaps(speaker) = *speaker else {
            panic!("pictures, not a name");
        };
        let sizes: Vec<_> = speaker.iter().map(|(px, argb)| (*px, argb.len())).collect();
        let want = CELL_PX.map(|px| (px, px as usize * px as usize * 4));
        assert_eq!(sizes, want);
        assert!(
            speaker
                .iter()
                .all(|(_, argb)| argb.chunks(4).any(|p| p[0] == 0xff)),
            "each size has ink"
        );
        assert_eq!(badge.len(), CELL_PX.len());
    }
}
