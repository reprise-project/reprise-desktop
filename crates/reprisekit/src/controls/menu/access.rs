use super::MenuItem;
use super::layout::MenuLayout;
use super::popup::PopupMenu;
use crate::access::{self, Tree, accesskit};
use crate::keycap;
use crate::raster::Rect;
use accesskit::{Node, NodeId, Role};

pub fn access_row(item: &MenuItem, r: Rect, open: bool) -> Option<Node> {
    if let MenuItem::Heading(title) = item {
        let mut n = access::node(Role::Heading, r);
        n.set_label(title.as_str());
        return Some(n);
    }
    let MenuItem::Entry {
        label,
        enabled,
        checked,
        toggle,
        radio,
        submenu,
        shortcut,
        detail,
        shield,
        ..
    } = item
    else {
        return None;
    };
    let role = if *submenu {
        Role::Menu
    } else if *radio {
        Role::MenuItemRadio
    } else if *checked || *toggle {
        Role::MenuItemCheckBox
    } else {
        Role::MenuItem
    };
    let mut n = access::node(role, r);
    n.set_label(label.as_str());
    if matches!(role, Role::MenuItemRadio | Role::MenuItemCheckBox) {
        n.set_toggled((*checked).into());
    }
    if *submenu {
        n.set_has_popup(accesskit::HasPopup::Menu);
        n.set_expanded(open);
    }
    let shield = shield.then(|| tr!("shield-button-description"));
    let described: Vec<&str> = detail.iter().chain(&shield).map(String::as_str).collect();
    if !described.is_empty() {
        n.set_description(described.join(", "));
    }
    if let Some(s) = shortcut {
        n.set_keyboard_shortcut(keycap::shown_chord(s));
    }
    access::focusable(&mut n, *enabled);
    Some(n)
}

/// Adds a menu level under `parent`, named after it when `parent` is the title that opens it.
/// A submenu row is itself a `Menu` and takes the level's rows as its children, so a reader
/// hears a row that opens one as a menu. Returns the menu's id, the id each row got (the menu's
/// own for a separator, so a submenu hung there has a parent), and the highlighted row's id.
#[allow(clippy::too_many_arguments)]
pub fn access_menu(
    tree: &mut Tree,
    parent: NodeId,
    key: impl std::hash::Hash,
    items: &[MenuItem],
    layout: &MenuLayout,
    rect: Rect,
    hovered: Option<usize>,
    open: Option<usize>,
) -> (NodeId, Vec<NodeId>, Option<NodeId>) {
    let menu = match tree.get(parent) {
        Some(p) if p.role() == Role::Menu && p.has_popup() == Some(accesskit::HasPopup::Menu) => {
            parent
        }
        p => {
            let mut n = access::node(Role::Menu, rect);
            if let Some(name) = p
                .filter(|p| p.role() == Role::MenuItem)
                .and_then(|p| p.label())
            {
                n.set_label(name.to_owned());
            }
            tree.push(parent, key, n)
        }
    };
    let mut rows = Vec::with_capacity(items.len());
    let mut focus = None;
    for (i, item) in items.iter().enumerate() {
        let r = layout.rows.get(i).copied().unwrap_or_default();
        let r = Rect::new(r.x + rect.x, r.y + rect.y, r.width, r.height);
        let Some(n) = access_row(item, r, open == Some(i)) else {
            rows.push(menu);
            continue;
        };
        let id = tree.push(menu, i, n);
        rows.push(id);
        if hovered == Some(i) {
            focus = Some(id);
        }
    }
    (menu, rows, focus)
}

impl PopupMenu {
    pub fn access(&self, tree: &mut Tree, parent: NodeId, key: impl std::hash::Hash) -> NodeId {
        let mut up = parent;
        let mut focus = parent;
        let mut rows: Vec<NodeId> = Vec::new();
        for (k, level) in self.levels.iter().enumerate() {
            if k > 0
                && let Some(&row) = level.path.last().and_then(|&i| rows.get(i))
            {
                up = row;
            }
            let next = self.levels.get(k + 1).and_then(|l| l.path.last().copied());
            let (menu, ids, hot) = access_menu(
                tree,
                up,
                (&key, k),
                &level.items,
                &level.layout,
                level.rect(),
                level.hovered,
                next,
            );
            focus = hot.unwrap_or(menu);
            rows = ids;
        }
        focus
    }
}

/// The `access` part of row `row`'s rename box ([`super::draw_row_rename`]), under the row's node
/// `parent`, the menu laid out as `layout` at `rect`. Returns the box's node, which has the focus.
#[allow(clippy::too_many_arguments)]
pub fn access_row_rename(
    tree: &mut Tree,
    parent: NodeId,
    layout: &MenuLayout,
    rect: Rect,
    row: usize,
    edit: &crate::textedit::TextEdit,
    text: &crate::text::TextRenderer,
    px: u32,
) -> NodeId {
    let r = layout.rename_rect(row, 1).unwrap_or_default();
    let b = Rect::new(rect.x + r.x, rect.y + r.y, r.width, r.height);
    crate::classic::widgets::access_edit(edit, 0, false, b, true, text, px, tree, parent, "rename")
}
