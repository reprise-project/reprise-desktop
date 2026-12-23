//! The battery in the notification area: what reprise-power shows on its `reprisetray` item (icon,
//! tooltip, menu rows) and what a click on it means. The D-Bus side is `reprisetray`'s.

use reprisekit::tr;
use reprisekit::trayart::{Source, TrayArt};
use reprisetray::{Config, Icon, Msg, Node, Raise, Rows, Shown};

use crate::profiles::{self, Profiles};
use crate::upower::{Battery, Power, State};

pub const BUS_NAME: &str = "reprise.power";

/// The tag of the low and the critical battery balloon: one is up at a time.
pub const ALARM_BALLOON: u32 = 0;

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub enum TrayMsg {
    OpenMeter,
    OpenProperties,
    KeepAwake,
    Exit,
    /// A power profile's radio row, by the daemon's name for it.
    Profile(String),
}

/// What `msg` means while the menu shows `p`'s profiles.
pub fn translate(msg: Msg, p: &Profiles) -> Option<TrayMsg> {
    match msg {
        Msg::Activate(..) | Msg::SecondaryActivate | Msg::BalloonClicked(ALARM_BALLOON) => {
            Some(TrayMsg::OpenMeter)
        }
        msg => menu(p, false).translate(msg),
    }
}

/// The tray menu's rows: one radio row per power profile the daemon offers, the active one on, and a
/// separator under them (none while the daemon is missing); then Open Power Meter, Adjust Power
/// Properties, the Keep Awake check (on while `awake`) and Exit.
pub fn menu(p: &Profiles, awake: bool) -> Rows<TrayMsg> {
    let mut rows = Rows::default();
    for name in &p.available {
        rows.add(TrayMsg::Profile(name.clone()), |id| {
            Node::radio(id, profiles::label(name), *name == p.active)
        });
    }
    if !p.available.is_empty() {
        rows.separator();
    }
    rows.add(TrayMsg::OpenMeter, |id| {
        Node::row(id, tr!("menu-meter")).marked().as_default()
    })
    .add(TrayMsg::OpenProperties, |id| {
        Node::row(id, tr!("menu-properties")).marked()
    })
    .separator()
    .add(TrayMsg::KeepAwake, |id| {
        Node::toggle(id, tr!("menu-keep-awake"), awake).marked()
    })
    .separator()
    .add(TrayMsg::Exit, |id| Node::row(id, tr!("menu-exit")).marked());
    rows
}

pub fn menu_nodes(p: &Profiles, awake: bool) -> Vec<Node> {
    menu(p, awake).into_nodes()
}

pub fn clock(seconds: u64) -> String {
    let minutes = seconds / 60;
    format!("{}:{:02}", minutes / 60, minutes % 60)
}

/// What a battery the charge limit holds is doing: "Charging limited to 80%".
pub fn held(b: &Battery) -> String {
    match b.stops_at {
        Some(end) => tr!("limited-to", end = end.to_string()),
        None => tr!("limited"),
    }
}

pub fn tooltip(p: &Power) -> String {
    let Some(b) = &p.battery else {
        return tr!("tip-ac");
    };
    match b.state {
        _ if b.held && b.stops_at.is_some() => held(b),
        _ if b.held => tr!("tip-held", state = held(b), percent = b.percent.to_string()),
        State::Full => tr!("tip-full", percent = b.percent.to_string()),
        State::Charging => tr!("tip-charging", percent = b.percent.to_string()),
        State::Discharging if b.time_to_empty > 0 => {
            tr!(
                "tip-remaining-time",
                time = clock(b.time_to_empty),
                percent = b.percent.to_string()
            )
        }
        State::Discharging => tr!("tip-remaining", percent = b.percent.to_string()),
        State::Unknown if p.on_battery => tr!("tip-remaining", percent = b.percent.to_string()),
        State::Unknown => tr!("tip-ac-percent", percent = b.percent.to_string()),
    }
}

/// The theme icon a host without Reprise's pictures shows for `src`.
fn icon_name(src: Source) -> &'static str {
    match src {
        Source::Ac => "ac-adapter",
        Source::Battery { critical: true, .. } => "battery-caution",
        Source::Battery { low: true, .. } => "battery-low",
        Source::Battery { .. } => "battery",
    }
}

/// The item's icon: the [`TrayArt`] the Reprise compositor draws, over [`icon_name`].
pub fn icon(src: Source) -> Icon {
    Icon::Art(
        TrayArt::Power(src).id(),
        Box::new(Icon::Name(icon_name(src).into())),
    )
}

/// Everything the item shows for an icon ([`icon`]), tooltip, status and power profiles.
/// While Keep Awake holds (`awake`) the item shows and its tooltip says so.
pub fn shown(icon: Icon, tip: String, active: bool, profiles: &Profiles, awake: bool) -> Shown {
    Shown {
        icon,
        tip: match awake {
            true => format!("{tip}\n{}", tr!("tip-awake")),
            false => tip,
        },
        active: active || awake,
        nodes: menu_nodes(profiles, awake),
    }
}

/// Bring the tray item up; see `reprisetray::start`. Passive until the first snapshot says whether
/// there is a battery, so a desktop never flashes the icon.
pub fn start(waker: repriseapp::Waker) -> reprisetray::Started {
    let config = Config {
        bus_name: BUS_NAME,
        id: "reprise-power",
        title: tr!("tray-title"),
        notify_icon: "battery-caution",
        // A second instance raises the sheet on its first tab; Activate would open the Power Meter tab instead.
        raise: Raise::MenuRow(Rows::id(&TrayMsg::OpenProperties)),
    };
    let initial = shown(
        icon(Source::Ac),
        tr!("tip-ac"),
        false,
        &Profiles::default(),
        false,
    );
    reprisetray::start(config, initial, std::sync::Arc::new(move || waker.wake()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn power(state: State, percent: u8, empty: u64, on_battery: bool) -> Power {
        Power {
            lid: false,
            available: true,
            on_battery,
            battery: Some(Battery {
                state,
                percent,
                time_to_empty: empty,
                time_to_full: 0,
                ..Battery::default()
            }),
            limit: None,
        }
    }

    #[test]
    fn tooltip_names_the_power_state() {
        assert_eq!(tooltip(&Power::default()), "On AC power");
        assert_eq!(
            tooltip(&power(State::Full, 100, 0, false)),
            "Fully charged (100%)"
        );
        assert_eq!(
            tooltip(&power(State::Charging, 72, 0, false)),
            "Charging (72%)"
        );
        assert_eq!(
            tooltip(&power(State::Discharging, 45, 7800, true)),
            "2:10 remaining (45%)"
        );
        assert_eq!(
            tooltip(&power(State::Discharging, 45, 0, true)),
            "45% remaining"
        );
        assert_eq!(
            tooltip(&power(State::Unknown, 80, 0, false)),
            "On AC power (80%)"
        );
    }

    #[test]
    fn a_battery_held_by_the_charge_limit_says_where_it_stops() {
        let held = |stops_at| Power {
            lid: false,
            available: true,
            on_battery: false,
            battery: Some(Battery {
                state: State::Charging,
                percent: 79,
                held: true,
                stops_at,
                ..Battery::default()
            }),
            limit: None,
        };
        assert_eq!(tooltip(&held(Some(80))), "Charging limited to 80%");
        assert_eq!(tooltip(&held(None)), "Charging limited (79%)");
        let mut charging = held(Some(80));
        charging.battery.as_mut().unwrap().held = false;
        assert_eq!(
            tooltip(&charging),
            "Charging (79%)",
            "below the limit, charging"
        );
    }

    #[test]
    fn clock_is_hours_and_minutes() {
        assert_eq!(clock(59), "0:00");
        assert_eq!(clock(60), "0:01");
        assert_eq!(clock(7800), "2:10");
        assert_eq!(clock(36_000), "10:00");
    }

    #[test]
    fn menu_has_the_meter_properties_and_exit_rows() {
        let nodes = menu_nodes(&Profiles::default(), false);
        let labels: Vec<&str> = nodes.iter().map(|n| n.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Open Power Meter",
                "Adjust Power Properties",
                "",
                "Keep Awake",
                "",
                "Exit"
            ]
        );
        assert!(nodes[2].separator);
        let bold: Vec<&str> = (nodes.iter().filter(|n| n.default))
            .map(|n| n.label.as_str())
            .collect();
        assert_eq!(bold, ["Open Power Meter"], "the row a double-click runs");
        assert_eq!(nodes[3].toggle, Some(false));
        assert_eq!(menu_nodes(&Profiles::default(), true)[3].toggle, Some(true));
    }

    #[test]
    fn keep_awake_shows_the_item_and_says_so() {
        let tip = || "On AC power".to_string();
        let off = shown(
            Icon::Pixmaps(Vec::new()),
            tip(),
            false,
            &Profiles::default(),
            false,
        );
        assert!(!off.active);
        assert_eq!(off.tip, "On AC power");
        let on = shown(
            Icon::Pixmaps(Vec::new()),
            tip(),
            false,
            &Profiles::default(),
            true,
        );
        assert!(on.active, "shown on a machine without a battery");
        assert_eq!(on.tip, "On AC power\nKeep Awake is on");
    }

    #[test]
    fn menu_leads_with_the_power_profiles() {
        let p = Profiles {
            available: vec!["power-saver".into(), "balanced".into()],
            active: "balanced".into(),
            ..Profiles::default()
        };
        let nodes = menu_nodes(&p, false);
        let labels: Vec<&str> = nodes.iter().map(|n| n.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Power saver",
                "Balanced",
                "",
                "Open Power Meter",
                "Adjust Power Properties",
                "",
                "Keep Awake",
                "",
                "Exit"
            ]
        );
        assert!(nodes[..2].iter().all(|n| n.radio));
        assert_eq!(
            (nodes[0].toggle, nodes[1].toggle),
            (Some(false), Some(true)),
            "the active profile is on"
        );
        assert!(nodes[2].separator);
        let ids: Vec<i32> = nodes.iter().map(|n| n.id).collect();
        let mut unique = ids.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), ids.len(), "every row has its own id");
        assert_eq!(
            translate(Msg::Clicked(nodes[1].id), &p),
            Some(TrayMsg::Profile(p.available[1].clone()))
        );
    }

    #[test]
    fn clicks_map_to_the_rows() {
        let translate = |msg| translate(msg, &Profiles::default());
        assert_eq!(translate(Msg::Activate(0, 0)), Some(TrayMsg::OpenMeter));
        assert_eq!(
            translate(Msg::BalloonClicked(ALARM_BALLOON)),
            Some(TrayMsg::OpenMeter)
        );
        assert_eq!(
            translate(Rows::clicked(&TrayMsg::OpenMeter)),
            Some(TrayMsg::OpenMeter)
        );
        assert_eq!(
            translate(Rows::clicked(&TrayMsg::OpenProperties)),
            Some(TrayMsg::OpenProperties)
        );
        assert_eq!(
            translate(Rows::clicked(&TrayMsg::KeepAwake)),
            Some(TrayMsg::KeepAwake)
        );
        assert_eq!(
            translate(Rows::clicked(&TrayMsg::Exit)),
            Some(TrayMsg::Exit)
        );
        assert_eq!(translate(Msg::Scroll(1)), None);
    }
}
