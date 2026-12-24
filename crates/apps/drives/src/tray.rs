//! The Safely Remove Hardware icon: what reprise-drives shows on its
//! `reprisetray` item and what a click means. A left click opens the menu as a
//! flyout; a right click gets the same rows through the dbusmenu. Active only while a
//! removable drive, phone or camera is mounted, being removed or not known to be done; otherwise Passive, behind the ^ cell, its menu
//! one greyed row saying there is nothing to remove.

use reprisekit::trayart::TrayArt;
use reprisetray::{Config, Icon, Msg, Node, Raise, Rows, Shown};

use crate::model::{Entry, Target};

pub const BUS_NAME: &str = "reprise.drives";
/// The tooltip, which is also the program's title.
pub fn tip() -> &'static str {
    static TIP: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TIP.get_or_init(|| reprisekit::tr!("tip"))
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub enum TrayMsg {
    /// Left click at its click point (`Msg::Activate`): the menu.
    Open(i32, i32),
    /// A dbusmenu row: safely remove that drive or device. Keyed by target, so a click on a
    /// menu the host still shows from an earlier layout means the same drive or nothing.
    Remove(Target),
    /// A clickable balloon, by its tag.
    Balloon(u32),
    /// Button `i` of a balloon with buttons, by its tag.
    Button(u32, usize),
    /// The greyed row while there is nothing to remove, which no click reaches.
    Nothing,
}

pub fn rows(entries: &[Entry]) -> Rows<TrayMsg> {
    let mut rows = Rows::default();
    if entries.is_empty() {
        rows.add(TrayMsg::Nothing, |id| Node::inert(id, nothing_to_remove()));
    }
    for e in entries {
        rows.add(TrayMsg::Remove(e.target.clone()), |id| match e.removing {
            true => Node::inert(id, e.label.clone()),
            false => Node::row(id, e.label.clone()),
        });
    }
    rows
}

/// What `msg` means while the menu shows `entries`.
pub fn translate(msg: Msg, entries: &[Entry]) -> Option<TrayMsg> {
    Some(match msg {
        Msg::Activate(x, y) => TrayMsg::Open(x, y),
        Msg::Clicked(_) => {
            return rows(entries)
                .translate(msg)
                .filter(|m| *m != TrayMsg::Nothing);
        }
        Msg::BalloonClicked(tag) => TrayMsg::Balloon(tag),
        Msg::BalloonButton(tag, i) => TrayMsg::Button(tag, i),
        Msg::SecondaryActivate | Msg::Scroll(_) => return None,
    })
}

/// The greyed row the menu shows while there is nothing to remove.
pub fn nothing_to_remove() -> String {
    reprisekit::tr!("nothing-to-remove")
}

pub fn shown(entries: &[Entry]) -> Shown {
    Shown {
        icon: Icon::Art(
            TrayArt::Eject.id(),
            Box::new(Icon::Name("media-eject".into())),
        ),
        tip: tip().into(),
        active: !entries.is_empty(),
        nodes: rows(entries).into_nodes(),
    }
}

/// Bring the tray item up; see `reprisetray::start`.
pub fn start(waker: repriseapp::Waker) -> reprisetray::Started {
    reprisetray::start(
        Config {
            bus_name: BUS_NAME,
            id: "reprise-drives",
            title: tip().into(),
            notify_icon: "drive-removable-media",
            // No window to raise: a second instance clicks the root,
            // which is no row, and exits.
            raise: Raise::MenuRow(0),
        },
        shown(&[]),
        std::sync::Arc::new(move || waker.wake()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_rows_map_back_to_their_drive() {
        let entries = vec![
            Entry {
                target: Target::Disk("a".into()),
                label: "Safely remove A - X".into(),
                removing: false,
            },
            Entry {
                target: Target::Disk("b".into()),
                label: "Safely remove B - Y".into(),
                removing: false,
            },
        ];
        let n = rows(&entries).into_nodes();
        assert_eq!(n[1].label, "Safely remove B - Y");
        let translate = |msg| translate(msg, &entries);
        assert_eq!(
            translate(Msg::Clicked(n[1].id)),
            Some(TrayMsg::Remove(Target::Disk("b".into())))
        );
        assert_eq!(translate(Msg::Clicked(0)), None);
        assert_eq!(translate(Msg::Activate(5, 6)), Some(TrayMsg::Open(5, 6)));
        assert_eq!(translate(Msg::BalloonClicked(3)), Some(TrayMsg::Balloon(3)));
        assert_eq!(
            translate(Msg::BalloonButton(3, 1)),
            Some(TrayMsg::Button(3, 1))
        );
    }

    #[test]
    fn a_stale_row_id_hits_its_drive_or_nothing() {
        let entry = |name: &str| Entry {
            target: Target::Disk(name.into()),
            label: format!("Safely remove {name}"),
            removing: false,
        };
        let shown = rows(&[entry("a"), entry("b")]).into_nodes();
        let now = [entry("b")];
        assert_eq!(
            translate(Msg::Clicked(shown[1].id), &now),
            Some(TrayMsg::Remove(Target::Disk("b".into())))
        );
        assert_eq!(translate(Msg::Clicked(shown[0].id), &now), None);
    }

    #[test]
    fn the_icon_shows_only_with_a_drive_to_remove() {
        let none = shown(&[]);
        assert!(!none.active);
        assert_eq!(none.nodes.len(), 1);
        assert!(!none.nodes[0].enabled, "the menu's one row is greyed");
        assert_eq!(translate(Msg::Clicked(none.nodes[0].id), &[]), None);
        let one = [Entry {
            target: Target::Disk("a".into()),
            label: "x".into(),
            removing: false,
        }];
        assert!(shown(&one).active);
        assert_eq!(shown(&one).tip, "Safely Remove Hardware");
    }
}
