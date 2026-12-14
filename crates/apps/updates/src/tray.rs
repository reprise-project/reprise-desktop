//! The updates icon in the notification area: shown on reprise-updates' `reprisetray` item only while there are updates to install, one is installing, or one waits on a restart. A left click opens Software Updates.

use reprisetray::{Config, Icon, Msg, Node, Raise, Rows, Shown};

use reprisekit::tr;
use reprisekit::trayart::{TrayArt, Updates};

use crate::model::TrayLook;

pub const BUS_NAME: &str = "reprise.updates";
/// The title the tray item is registered under; `reprisetray` takes a static string.
pub const TITLE: &str = "Software Updates";

/// The window title.
pub fn title() -> String {
    tr!("updates-title")
}
/// The tag of the restart balloon, whose buttons are Restart Now and Later.
pub const RESTART_BALLOON: u32 = 1;
/// The tag of the balloon saying updates are ready, withdrawn once none are left.
pub const NEWS_BALLOON: u32 = 2;
pub fn restart_buttons() -> [String; 2] {
    [tr!("balloon-restart-now"), tr!("balloon-later")]
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum TrayMsg {
    Open,
    Check,
    Restart,
}

pub fn translate(msg: Msg) -> Option<TrayMsg> {
    match msg {
        Msg::Activate(..) | Msg::BalloonClicked(_) => Some(TrayMsg::Open),
        Msg::BalloonButton(RESTART_BALLOON, 0) => Some(TrayMsg::Restart),
        Msg::BalloonButton(..) => None,
        msg => rows().translate(msg),
    }
}

pub fn rows() -> Rows<TrayMsg> {
    let mut rows = Rows::default();
    rows.add(TrayMsg::Open, |id| {
        Node::row(id, tr!("tray-review")).marked().as_default()
    })
    .add(TrayMsg::Check, |id| {
        Node::row(id, tr!("tray-check")).marked()
    });
    rows
}

pub fn shown(look: &TrayLook) -> Shown {
    let art = match look.icon {
        "software-update-urgent" => Updates::Urgent,
        "system-reboot" => Updates::Restart,
        "system-log-out" => Updates::LogOff,
        _ => Updates::Available,
    };
    Shown {
        icon: Icon::Art(
            TrayArt::Updates(art).id(),
            Box::new(Icon::Name(look.icon.into())),
        ),
        tip: look.tip.clone(),
        active: look.active,
        nodes: rows().into_nodes(),
    }
}

/// Bring the tray item up (see `reprisetray::start`); passive until a check finds something.
pub fn start(waker: repriseapp::Waker, first: &TrayLook) -> reprisetray::Started {
    reprisetray::start(
        Config {
            bus_name: BUS_NAME,
            id: "reprise-updates",
            title: TITLE.into(),
            notify_icon: "software-update-available",
            // A second instance opens the window.
            raise: Raise::Activate,
        },
        shown(first),
        std::sync::Arc::new(move || waker.wake()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_map_to_the_rows() {
        assert_eq!(translate(Msg::Activate(1, 2)), Some(TrayMsg::Open));
        let nodes = rows().into_nodes();
        let bold: Vec<i32> = nodes.iter().filter(|n| n.default).map(|n| n.id).collect();
        assert_eq!(
            bold,
            [Rows::id(&TrayMsg::Open)],
            "the row a double-click runs"
        );
        assert!(
            nodes.iter().all(|n| n.label != "Exit"),
            "the icon leaves with the updates, not by a menu row"
        );
        assert_eq!(translate(Msg::BalloonClicked(0)), Some(TrayMsg::Open));
        assert_eq!(
            translate(Rows::clicked(&TrayMsg::Open)),
            Some(TrayMsg::Open)
        );
        assert_eq!(
            translate(Rows::clicked(&TrayMsg::Check)),
            Some(TrayMsg::Check)
        );
        assert_eq!(
            translate(Msg::BalloonButton(RESTART_BALLOON, 0)),
            Some(TrayMsg::Restart)
        );
        assert_eq!(translate(Msg::BalloonButton(RESTART_BALLOON, 1)), None);
        assert_eq!(translate(Msg::Clicked(0)), None);
        assert_eq!(translate(Msg::Scroll(1)), None);
    }

    #[test]
    fn the_icon_carries_the_art_for_its_theme_icon() {
        let art = |icon| {
            let look = TrayLook {
                icon,
                tip: String::new(),
                active: true,
            };
            match shown(&look).icon {
                Icon::Art(id, own) => (TrayArt::parse(&id), *own),
                other => panic!("no art: {other:?}"),
            }
        };
        let urgent = art("software-update-urgent");
        assert_eq!(urgent.0, Some(TrayArt::Updates(Updates::Urgent)));
        assert_eq!(urgent.1, Icon::Name("software-update-urgent".into()));
        let reboot = Some(TrayArt::Updates(Updates::Restart));
        assert_eq!(art("system-reboot").0, reboot);
        let log_off = Some(TrayArt::Updates(Updates::LogOff));
        assert_eq!(art("system-log-out").0, log_off);
        let available = Some(TrayArt::Updates(Updates::Available));
        assert_eq!(art("software-update-available").0, available);
    }
}
