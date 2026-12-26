//! The Start panel's `access` part: a menu with an item per row, results and jump rows in groups
//! named by their headers.

use super::layout::Layout;
use super::{
    Mode, Shape, Spot, StartPanel, TreeRow, all_programs, back, clear, lock, log_off, no_results,
    search_cue, see_more, shut_down_options, turn_off, user_accounts,
};
use crate::access::accesskit::{HasPopup, Node, NodeId, Role};
use crate::access::{self, Tree};
use crate::raster::Rect;

/// In `l`'s coordinates (pass the unscaled layout for logical bounds). Returns the focused node:
/// the spot the keyboard walked to, else the keyboard's stop, never the pointer's spot.
pub fn access(p: &StartPanel, l: &Layout, tree: &mut Tree, parent: NodeId) -> NodeId {
    let menu = tree.push(
        parent,
        "start",
        access::named(Role::Menu, l.panel, &tr!("startpanel-access-start-menu")),
    );
    let groups: Vec<(usize, NodeId)> = l
        .headers
        .iter()
        .map(|&(g, r)| {
            let groups = match p.mode() {
                Mode::Jump(_) => &p.jump,
                _ => &p.results,
            };
            let title = groups.get(g).map_or("", |grp| grp.title.as_str());
            let bounds = l
                .spots
                .iter()
                .filter(|(s, _)| in_group(p, *s, g))
                .fold(r, |b, (_, sr)| b.union(sr));
            let node = access::named(Role::Group, bounds, title);
            (g, tree.push(menu, ("group", g), node))
        })
        .collect();
    let focus = p.walked().unwrap_or(p.focus());
    let mut focused = menu;
    for &(s, r) in &l.spots {
        let Some(n) = spot_node(p, s, r) else {
            continue;
        };
        let under = groups.iter().find(|&&(g, _)| in_group(p, s, g)).map_or(menu, |&(_, id)| id);
        let id = tree.push(under, s, n);
        if s == focus {
            focused = id;
        }
    }
    if p.no_match() {
        tree.push(menu, "no match", access::live_text(l.pane, &no_results()));
    }
    focused
}

fn in_group(p: &StartPanel, s: Spot, g: usize) -> bool {
    match s {
        Spot::Result(sg, _) => sg == g,
        Spot::Jump(k) => {
            let before: usize = p.jump.iter().take(g).map(|grp| grp.rows.len()).sum();
            let rows = p.jump.get(g).map_or(0, |grp| grp.rows.len());
            (before..before + rows).contains(&k)
        }
        _ => false,
    }
}

fn item(r: Rect, label: &str) -> Node {
    let mut n = access::node(Role::MenuItem, r);
    n.set_label(label);
    access::focusable(&mut n, true);
    n
}

/// A submenu row is a `Menu` node, as in a menu.
fn cascade(r: Rect, label: &str) -> Node {
    let mut n = item(r, label);
    n.set_role(Role::Menu);
    n.set_has_popup(HasPopup::Menu);
    n
}

fn spot_node(p: &StartPanel, s: Spot, r: Rect) -> Option<Node> {
    let n = match s {
        Spot::Program(i) => {
            let row = p.program(i)?;
            let mut n = item(r, &row.name);
            if row.jump {
                n.set_has_popup(HasPopup::Menu);
                n.set_expanded(p.mode() == Mode::Jump(i));
            }
            n
        }
        Spot::AllPrograms if p.shape == Shape::Blue => cascade(r, &all_programs()),
        Spot::AllPrograms => {
            item(r, &if p.mode() == Mode::Programs { back() } else { all_programs() })
        }
        Spot::Tree(i) => match p.tree.get(i)? {
            TreeRow::Folder { name, open, .. } => {
                let mut n = item(r, name);
                n.set_expanded(*open);
                n
            }
            TreeRow::App { name, .. } => item(r, name),
        },
        Spot::Result(g, i) => {
            let row = p.results.get(g)?.rows.get(i)?;
            let mut n = item(r, &row.name);
            if !row.detail.is_empty() {
                n.set_description(row.detail.as_str());
            }
            n
        }
        Spot::Jump(k) => item(r, &p.jump_row(k)?.name),
        Spot::Place(i) => {
            let place = p.places.get(i)?;
            match place.submenu {
                true => cascade(r, &place.label),
                false => item(r, &place.label),
            }
        }
        Spot::Picture => access::button(r, &user_accounts(), true, false),
        Spot::Search => {
            let mut n = access::node(Role::SearchInput, r);
            n.set_value(p.query());
            n.set_label(search_cue());
            access::focusable(&mut n, true);
            n
        }
        Spot::Clear => access::button(r, &clear(), true, false),
        Spot::SeeMore => item(r, &see_more()),
        Spot::Shutdown if p.shape == Shape::Blue => access::button(r, &turn_off(), true, false),
        Spot::Shutdown => access::button(r, &p.power.label(), true, false),
        Spot::Lock => access::button(r, &lock(), true, false),
        Spot::LogOff => access::button(r, &log_off(), true, false),
        Spot::ShutdownArrow => {
            let mut n = access::button(r, &shut_down_options(), true, false);
            n.set_has_popup(HasPopup::Menu);
            n
        }
    };
    Some(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::accesskit::Action;
    use crate::startpanel::layout::layout;
    use crate::startpanel::tests::{place, prow, row, section};
    use crate::startpanel::{Button, Key, PowerButton, ResultGroup, shut_down};
    use crate::textedit::EditKey;

    fn build(p: &StartPanel) -> (Tree, NodeId) {
        let mut t = Tree::window("", (600, 600));
        let f = access(p, &layout(p), &mut t, access::ROOT);
        (t, f)
    }

    #[test]
    fn home_lists_the_rows_the_field_and_shut_down_with_the_field_focused() {
        let mut p = StartPanel::new();
        p.frequent = vec![prow("Notepad", true)];
        p.places = vec![place("Documents")];
        let (t, focus) = build(&p);
        let n = t.get(focus).unwrap();
        assert_eq!(n.role(), Role::SearchInput);
        assert_eq!(n.label(), Some(search_cue().as_str()));
        assert_eq!(n.placeholder(), None, "the cue is read once, as the name");
        let notepad = t.find(Role::MenuItem, "Notepad").expect("the program row");
        assert_eq!(t.get(notepad).unwrap().has_popup(), Some(HasPopup::Menu));
        assert!(t.find(Role::MenuItem, &all_programs()).is_some());
        assert!(t.find(Role::MenuItem, "Documents").is_some());
        assert!(t.find(Role::Button, &shut_down()).is_some());
        assert!(t.find(Role::Button, &shut_down_options()).is_some());
        let picture = t.find(Role::Button, &user_accounts()).expect("the user picture");
        assert!(t.get(picture).unwrap().supports_action(Action::Click));
        p.key(Key::Down);
        let (_, focus) = build(&p);
        assert_eq!(focus, notepad, "the lit row has the focus");
    }

    #[test]
    fn every_control_has_a_name() {
        for shape in [Shape::Glass, Shape::Blue, Shape::Onyx] {
            let mut home = StartPanel::new();
            home.shape = shape;
            home.frequent = vec![prow("Notepad", true)];
            home.places = vec![place("Documents")];
            let mut tree = home.clone();
            tree.tree = vec![TreeRow::Folder { name: "Games".into(), open: false, icon: None }];
            tree.press(Spot::AllPrograms, Button::Left);
            let mut search = home.clone();
            search.key(Key::Edit(EditKey::Insert("n".into())));
            search.set_results(vec![ResultGroup {
                title: "Programs".into(),
                rows: vec![row("Notepad")],
            }]);
            for (state, p) in [("home", home), ("programs", tree), ("search", search)] {
                assert_eq!(build(&p).0.unnamed(), Vec::<String>::new(), "{shape:?} {state}");
            }
        }
    }

    #[test]
    fn the_power_button_is_named_by_its_action() {
        let mut p = StartPanel::new();
        p.power = PowerButton::Lock;
        let (t, _) = build(&p);
        assert!(t.find(Role::Button, "Lock").is_some());
        assert!(t.find(Role::Button, &shut_down()).is_none());
    }

    #[test]
    fn the_pointer_lights_a_row_but_leaves_the_focus_where_the_keyboard_is() {
        let mut p = StartPanel::new();
        p.frequent = vec![prow("Notepad", false)];
        p.places = vec![place("Documents")];
        p.pointer(Some(Spot::Place(0)));
        let (t, focus) = build(&p);
        assert_eq!(t.get(focus).unwrap().role(), Role::SearchInput);
        p.pointer(None);
        p.key(Key::Down);
        p.pointer(Some(Spot::Place(0)));
        let (t, focus) = build(&p);
        assert_eq!(Some(focus), t.find(Role::MenuItem, "Notepad"));
    }

    #[test]
    fn results_hang_in_groups_named_by_their_headers() {
        let mut p = StartPanel::new();
        p.key(Key::Edit(EditKey::Insert("no".into())));
        let said = |t: &Tree| {
            t.nodes().any(|(_, n)| n.value() == Some(no_results().as_str()) && n.live().is_some())
        };
        let (t, focus) = build(&p);
        assert!(said(&t), "no result yet");
        assert_eq!(t.get(focus).unwrap().role(), Role::SearchInput);
        p.set_results(vec![ResultGroup {
            title: "Programs (1)".into(),
            rows: vec![row("Notepad")],
        }]);
        let (t, focus) = build(&p);
        assert!(!said(&t));
        let group = t.find(Role::Group, "Programs (1)").expect("the group");
        let notepad = t.find(Role::MenuItem, "Notepad").unwrap();
        assert_eq!(t.get(group).unwrap().children(), [notepad]);
        assert_eq!(focus, notepad, "the first result is lit");
        let field = t.nodes().find(|(_, n)| n.role() == Role::SearchInput).unwrap().1;
        assert_eq!(field.value(), Some("no"));
        assert!(t.find(Role::Button, &clear()).is_some());
        let more = t.find(Role::MenuItem, "See more results").expect("See more results");
        assert!(!t.get(group).unwrap().children().contains(&more), "outside the group");
    }

    #[test]
    fn a_jump_lists_recent_files_and_tasks_hang_in_their_own_groups() {
        let mut p = StartPanel::new();
        p.frequent = vec![prow("Mail", true)];
        p.jump = vec![
            section("Recent", &["a.eml"]),
            section("Tasks", &["Write Message", "Address Book"]),
        ];
        p.key(Key::Down);
        p.key(Key::Right);
        p.key(Key::Down);
        let (t, focus) = build(&p);
        let recent = t.find(Role::Group, "Recent").expect("Recent");
        let tasks = t.find(Role::Group, "Tasks").expect("Tasks");
        let file = t.find(Role::MenuItem, "a.eml").unwrap();
        let write = t.find(Role::MenuItem, "Write Message").unwrap();
        let book = t.find(Role::MenuItem, "Address Book").unwrap();
        assert_eq!(t.get(recent).unwrap().children(), [file]);
        assert_eq!(t.get(tasks).unwrap().children(), [write, book]);
        assert_eq!(focus, write, "the lit task has the focus");
    }

    #[test]
    fn the_blue_menu_lists_its_rows_and_both_bottom_buttons_and_focuses_the_menu() {
        let mut p = StartPanel::new();
        p.shape = Shape::Blue;
        p.frequent = vec![prow("Notepad", false)];
        p.places = vec![place("Documents")];
        let (t, focus) = build(&p);
        assert_eq!(t.get(focus).unwrap().role(), Role::Menu, "nothing lit");
        assert_eq!(t.get(focus).unwrap().label(), Some("Start Menu"));
        assert!(!t.nodes().any(|(_, n)| n.role() == Role::SearchInput), "no search field");
        let all = t.find(Role::Menu, &all_programs()).expect("the cascade row is a menu");
        assert_eq!(t.get(all).unwrap().has_popup(), Some(HasPopup::Menu));
        assert!(t.find(Role::Button, &log_off()).is_some());
        assert!(t.find(Role::Button, &turn_off()).is_some());
        assert!(t.find(Role::Button, &shut_down()).is_none());
        p.key(Key::Down);
        let (t, focus) = build(&p);
        assert_eq!(Some(focus), t.find(Role::MenuItem, "Notepad"));
    }

    #[test]
    fn onyx_names_its_lock_button() {
        let mut p = StartPanel::new();
        p.shape = Shape::Onyx;
        p.focus_on(Spot::Lock);
        let (t, focus) = build(&p);
        assert_eq!(Some(focus), t.find(Role::Button, "Lock"));
        assert!(t.find(Role::Button, &shut_down_options()).is_some());
    }
}
