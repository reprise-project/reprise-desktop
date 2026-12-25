//! The updates tray icon: shown only while there are updates, one installs or a restart waits.

use reprisetray::{Config, Msg, Node, Raise, Rows, Shown};

use reprisekit::tr;
use reprisekit::trayart::TrayArt;

use crate::model::TrayLook;

pub const BUS_NAME: &str = "reprise.updates";
/// The title the tray item is registered under; `reprisetray` takes a static string.
pub const TITLE: &str = "Software Updates";

pub fn title() -> String {
    tr!("updates-title")
}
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
    rows.add(TrayMsg::Open, |id| Node::row(id, tr!("tray-review")).marked().as_default())
        .add(TrayMsg::Check, |id| Node::row(id, tr!("tray-check")).marked());
    rows
}

pub fn shown(look: &TrayLook) -> Shown {
    Shown {
        art: TrayArt::Updates(look.icon),
        tip: look.tip.clone(),
        active: look.active,
        nodes: rows().into_nodes(),
    }
}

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
        assert_eq!(bold, [Rows::id(&TrayMsg::Open)], "the row a double-click runs");
        assert!(
            nodes.iter().all(|n| n.label != "Exit"),
            "the icon leaves with the updates, not by a menu row"
        );
        assert_eq!(translate(Msg::BalloonClicked(0)), Some(TrayMsg::Open));
        assert_eq!(translate(Rows::clicked(&TrayMsg::Open)), Some(TrayMsg::Open));
        assert_eq!(translate(Rows::clicked(&TrayMsg::Check)), Some(TrayMsg::Check));
        assert_eq!(translate(Msg::BalloonButton(RESTART_BALLOON, 0)), Some(TrayMsg::Restart));
        assert_eq!(translate(Msg::BalloonButton(RESTART_BALLOON, 1)), None);
        assert_eq!(translate(Msg::Clicked(0)), None);
        assert_eq!(translate(Msg::Scroll(1)), None);
    }
}
