//! The Safely Remove Hardware icon: what reprise-drives shows on its
//! `reprisetray` item and what a click means. A left click opens the menu as a
//! flyout; a right click gets the same rows through the dbusmenu. Active only while a
//! removable drive, phone or camera is mounted, being removed or not known to be done; otherwise Passive, behind the ^ cell, its menu
//! one greyed row saying there is nothing to remove.

use reprisekit::tr;
use reprisekit::trayart::TrayArt;
use reprisetray::{Config, Icon, Node, Raise, Rows, Shown};

use crate::model::{Entry, Target};

pub const BUS_NAME: &str = "reprise.drives";

/// None is the greyed row of an empty list. A row is keyed by its target, so a click on an earlier
/// menu that the host still shows means the same drive or nothing.
pub fn rows(entries: &[Entry]) -> Rows<Option<Target>> {
    let mut rows = Rows::default();
    if entries.is_empty() {
        rows.add(None, |id| Node::inert(id, nothing_to_remove()));
    }
    for e in entries {
        rows.add(Some(e.target.clone()), |id| match e.removing {
            true => Node::inert(id, e.label.clone()),
            false => Node::row(id, e.label.clone()),
        });
    }
    rows
}

pub fn nothing_to_remove() -> String {
    tr!("nothing-to-remove")
}

pub fn shown(entries: &[Entry]) -> Shown {
    Shown {
        icon: Icon::Art(TrayArt::Eject.id(), Box::new(Icon::Name("media-eject".into()))),
        tip: tr!("tip"),
        active: !entries.is_empty(),
        nodes: rows(entries).into_nodes(),
    }
}

pub fn start(waker: repriseapp::Waker) -> reprisetray::Started {
    reprisetray::start(
        Config {
            bus_name: BUS_NAME,
            id: "reprise-drives",
            title: tr!("tip"),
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
    use reprisetray::Msg;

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
        let rows = rows(&entries);
        assert_eq!(rows.nodes()[1].label, "Safely remove B - Y");
        let clicked = |id| rows.translate(Msg::Clicked(id)).flatten();
        assert_eq!(clicked(rows.nodes()[1].id), Some(Target::Disk("b".into())));
        assert_eq!(clicked(0), None);
    }

    #[test]
    fn a_stale_row_id_hits_its_drive_or_nothing() {
        let entry = |name: &str| Entry {
            target: Target::Disk(name.into()),
            label: format!("Safely remove {name}"),
            removing: false,
        };
        let shown = rows(&[entry("a"), entry("b")]).into_nodes();
        let now = rows(&[entry("b")]);
        let clicked = |id| now.translate(Msg::Clicked(id)).flatten();
        assert_eq!(clicked(shown[1].id), Some(Target::Disk("b".into())));
        assert_eq!(clicked(shown[0].id), None);
    }

    #[test]
    fn the_icon_shows_only_with_a_drive_to_remove() {
        let none = shown(&[]);
        assert!(!none.active);
        assert_eq!(none.nodes.len(), 1);
        assert!(!none.nodes[0].enabled, "the menu's one row is greyed");
        assert_eq!(rows(&[]).translate(Msg::Clicked(none.nodes[0].id)), Some(None));
        let one = [Entry { target: Target::Disk("a".into()), label: "x".into(), removing: false }];
        assert!(shown(&one).active);
        assert_eq!(shown(&one).tip, "Safely Remove Hardware");
    }
}
