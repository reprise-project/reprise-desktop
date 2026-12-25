//! The speaker in the notification area: what its `reprisetray` item shows and what a click on it
//! means.

use std::time::{Duration, Instant};

use reprisekit::pointer::DOUBLE_CLICK_SLOP;
use reprisekit::tr;
use reprisekit::trayart::{TrayArt, Volume};
use reprisetray::{Config, Msg, Node, Raise, Rows, Shown};

pub const BUS_NAME: &str = "reprise.sound";

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum TrayMsg {
    /// A left click at its click point: the volume popup, or with a second one Volume Control.
    Activate(i32, i32),
    /// The sheet.
    Properties,
    /// The mixer window.
    VolumeControl,
    ToggleMute,
    /// Positive is up.
    Scroll(i32),
    Exit,
}

const WHEEL_MAX: i32 = 20;

/// A middle click toggles mute without opening the popup.
pub fn translate(msg: Msg) -> Option<TrayMsg> {
    Some(match msg {
        Msg::Activate(x, y) => TrayMsg::Activate(x, y),
        Msg::SecondaryActivate => TrayMsg::ToggleMute,
        // Any bus peer can send a delta; a full sweep of the slider is twenty 5 % steps.
        Msg::Scroll(delta) => TrayMsg::Scroll(delta.clamp(-WHEEL_MAX, WHEEL_MAX)),
        Msg::Clicked(_) => return menu(false, true).translate(msg),
        Msg::BalloonClicked(_) | Msg::BalloonButton(..) => return None,
    })
}

/// Mute greys without a `device`.
pub fn menu(muted: bool, device: bool) -> Rows<TrayMsg> {
    let mut rows = Rows::default();
    rows.add(TrayMsg::VolumeControl, |id| {
        Node::row(id, tr!("menu-volume-control")).marked().as_default()
    })
    .add(TrayMsg::Properties, |id| Node::row(id, tr!("menu-properties")).marked())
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

/// `None` when there is no output device.
pub type Level = Option<(f64, bool)>;

/// Also the item's name.
pub fn tooltip_text(level: Level) -> String {
    match level {
        None => tr!("tip-no-device"),
        Some((_, true)) => tr!("tip-muted"),
        Some((volume, false)) => {
            tr!("tip-volume", percent = ((volume * 100.0).round() as i64).to_string())
        }
    }
}

pub fn art(level: Level) -> TrayArt {
    TrayArt::Volume(match level {
        None => Volume::NoDevice,
        Some((_, true)) => Volume::Muted,
        Some((v, _)) if v < 0.34 => Volume::Low,
        Some((v, _)) if v < 0.67 => Volume::Medium,
        Some(_) => Volume::High,
    })
}

pub fn shown(level: Level) -> Shown {
    Shown {
        art: art(level),
        tip: tooltip_text(level),
        active: true,
        nodes: menu_nodes(level.is_some_and(|(_, mute)| mute), level.is_some()),
    }
}

/// A login before WirePlumber made the nodes, a PipeWire restart or a profile switch empties the
/// device list for a moment.
pub const NO_DEVICE_HOLD: Duration = Duration::from_millis(1500);

#[derive(Default)]
pub struct NoDeviceHold {
    empty_since: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Settled {
    Show(Level),
    /// `wake_in` is set on the call that starts a hold: the wake then ends it.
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
                Settled::Keep { wake_in: Some(NO_DEVICE_HOLD) }
            }
            Some(t) if now.duration_since(t) >= NO_DEVICE_HOLD => Settled::Show(None),
            Some(_) => Settled::Keep { wake_in: None },
        }
    }
}

/// Tells a single click from a double one: a second press within the double-click interval and
/// [`DOUBLE_CLICK_SLOP`] of the first makes a double, else `due` hands the first back.
#[derive(Default)]
pub struct ClickGate {
    first: Option<(Instant, (i32, i32))>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// `due` gives the point back once the interval is out.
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

    /// Once the interval has passed without a second press.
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

pub fn start(waker: repriseapp::Waker) -> reprisetray::Started {
    let config = Config {
        bus_name: BUS_NAME,
        id: "reprise-sound",
        title: tr!("tray-title"),
        notify_icon: "audio-volume-high",
        // Activate would wait out a double click and open the popup.
        raise: Raise::MenuRow(Rows::id(&TrayMsg::Properties)),
    };
    let initial = Shown { tip: tr!("tray-title"), ..shown(Some((1.0, false))) };
    reprisetray::start(config, initial, std::sync::Arc::new(move || waker.wake()))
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
        assert!(nodes.iter().filter(|n| n.id != nodes[2].id).all(|n| n.enabled));
    }

    #[test]
    fn clicks_map_to_the_rows() {
        assert_eq!(translate(Msg::Activate(3, 4)), Some(TrayMsg::Activate(3, 4)));
        assert_eq!(translate(Rows::clicked(&TrayMsg::Properties)), Some(TrayMsg::Properties));
        assert_eq!(translate(Rows::clicked(&TrayMsg::VolumeControl)), Some(TrayMsg::VolumeControl));
        assert_eq!(translate(Msg::SecondaryActivate), Some(TrayMsg::ToggleMute));
        assert_eq!(translate(Rows::clicked(&TrayMsg::ToggleMute)), Some(TrayMsg::ToggleMute));
        assert_eq!(translate(Rows::clicked(&TrayMsg::Exit)), Some(TrayMsg::Exit));
        assert_eq!(translate(Msg::Clicked(menu_nodes(false, true)[3].id)), None);
        assert_eq!(translate(Msg::Scroll(-1)), Some(TrayMsg::Scroll(-1)));
        assert_eq!(translate(Msg::Scroll(i32::MAX)), Some(TrayMsg::Scroll(20)));
        assert_eq!(translate(Msg::Scroll(i32::MIN)), Some(TrayMsg::Scroll(-20)));
    }

    const MS500: Duration = Duration::from_millis(500);

    #[test]
    fn a_lone_press_opens_the_popup_once_the_interval_passes() {
        let t0 = Instant::now();
        let mut g = ClickGate::default();
        assert_eq!(g.press(t0, (5, 6), MS500), Press::First);
        assert_eq!(g.due(t0 + MS500 / 2, MS500), None, "still waiting for a second press");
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
    }

    #[test]
    fn the_picture_follows_the_volume() {
        for (level, volume) in [
            (None, Volume::NoDevice),
            (Some((0.9, true)), Volume::Muted),
            (Some((0.0, false)), Volume::Low),
            (Some((0.33, false)), Volume::Low),
            (Some((0.34, false)), Volume::Medium),
            (Some((0.66, false)), Volume::Medium),
            (Some((0.67, false)), Volume::High),
            (Some((1.0, false)), Volume::High),
        ] {
            assert_eq!(art(level), TrayArt::Volume(volume), "{level:?}");
        }
    }

    #[test]
    fn no_device_shows_only_once_the_list_stayed_empty_for_the_hold() {
        let t0 = Instant::now();
        let sink = Some((0.5, false));
        let mut h = NoDeviceHold::default();
        assert_eq!(h.settle(sink, t0), Settled::Show(sink));
        assert_eq!(
            h.settle(None, t0),
            Settled::Keep { wake_in: Some(NO_DEVICE_HOLD) },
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
            Settled::Keep { wake_in: Some(NO_DEVICE_HOLD) },
            "the next empty list holds from its own start"
        );
        assert_eq!(h.settle(None, t1 + NO_DEVICE_HOLD / 2), Settled::Keep { wake_in: None });
    }
}
