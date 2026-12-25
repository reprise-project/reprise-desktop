//! The 3D switcher's `access` part. The model, layout and hit test are in [`crate::flip`].

use crate::access::{self, Tree, accesskit};
use crate::raster::Rect;
use accesskit::{Node, NodeId, Role};

pub use crate::flip::*;

/// A list of windows at `cards`' rects; an entry without a drawn card has no bounds. Returns the
/// selected node, which has the focus while the stack is up.
pub fn access<S: AsRef<str>>(
    titles: &[S],
    selected: usize,
    cards: &[Card],
    area: Rect,
    tree: &mut Tree,
    parent: NodeId,
) -> NodeId {
    let mut list = access::node(Role::ListBox, area);
    list.set_label(tr!("launcher-windows-heading"));
    let list = tree.push(parent, "entries", list);
    let mut focus = list;
    for (i, title) in titles.iter().enumerate() {
        let mut o = Node::new(Role::ListBoxOption);
        o.set_label(title.as_ref());
        if let Some(c) = cards.iter().find(|c| c.entry == i) {
            o.set_bounds(access::bounds(c.bounds));
        }
        o.set_selected(i == selected);
        let id = tree.push(list, i, o);
        if i == selected {
            focus = id;
        }
    }
    focus
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_front_entry_has_the_focus_and_undrawn_ones_no_bounds() {
        let area = Rect::new(0, 0, 1000, 800);
        let titles: Vec<String> = (1..=12).map(|i| format!("Window {i}")).collect();
        let cards = layout(area, &[(400, 300); 12], 0.0);
        let mut t = Tree::window("", (area.width, area.height));
        let focus = access(&titles, 0, &cards, area, &mut t, access::ROOT);
        let n = t.get(focus).unwrap();
        assert_eq!(n.label(), Some("Window 1"));
        assert_eq!(n.is_selected(), Some(true));
        assert_eq!(
            n.bounds(),
            Some(access::bounds(cards[cards.len() - 1].bounds)),
            "the front card"
        );
        let bounds = |title| t.get(t.find(Role::ListBoxOption, title).unwrap()).unwrap().bounds();
        assert!(bounds("Window 2").is_some(), "drawn behind");
        assert_eq!(bounds("Window 12"), None, "past the shown cards");
    }

    #[test]
    fn the_stack_reads_as_a_named_list_of_windows() {
        let area = Rect::new(0, 0, 1000, 800);
        let cards = layout(area, &[(400, 300); 2], 0.0);
        let mut t = Tree::window("Task Switcher", (area.width, area.height));
        access(&["One", "Two"], 0, &cards, area, &mut t, access::ROOT);
        assert!(t.find(Role::ListBox, "Windows").is_some());
        assert_eq!(t.unnamed(), Vec::<String>::new());
    }
}
