//! The access tree: the application button, the quick access toolbar, the tab list and the
//! current tab's panel of groups, each command by its role; a drawer's groups and an open menu.

use super::{Command, GroupLayout, Kind, Layout, Piece, Ribbon, Target};
use crate::access::{self, Tree, accesskit};
use accesskit::{HasPopup, NodeId, Role, Toggled};
use std::collections::HashMap;

/// The node a command's main part stands as, keyed by `t`, with its key tip as its access key.
fn command_node(cmd: &Command, r: crate::raster::Rect, open: bool) -> accesskit::Node {
    let mut n = match &cmd.kind {
        Kind::Toggle(on) => access::toggle(
            Role::Button,
            r,
            &cmd.label,
            Toggled::from(*on || cmd.latched),
            cmd.enabled,
        ),
        Kind::Check(on) => access::toggle(
            Role::CheckBox,
            r,
            &cmd.label,
            Toggled::from(*on),
            cmd.enabled,
        ),
        Kind::Swatches { .. } => access::named(Role::Group, r, &cmd.label),
        Kind::Button | Kind::Menu(_) | Kind::Split(_) => {
            access::button(r, &cmd.label, cmd.live(Piece::Main), false)
        }
    };
    if matches!(cmd.kind, Kind::Menu(_)) {
        n.set_has_popup(HasPopup::Menu);
        n.set_expanded(open);
    }
    if cmd.latched {
        n.set_toggled(Toggled::True);
    }
    if !cmd.tip.is_empty() {
        n.set_access_key(cmd.tip.as_str());
    }
    n
}

/// `g`'s commands under `parent` as laid out in `gl`, their ids into `ids`.
fn group_nodes(
    rb: &Ribbon,
    g: usize,
    gl: &GroupLayout,
    tree: &mut Tree,
    parent: NodeId,
    ids: &mut HashMap<Target, NodeId>,
) {
    let Some(group) = rb.tabs.get(rb.current).and_then(|t| t.groups.get(g)) else {
        return;
    };
    let open = |t: Target| rb.menu.as_ref().is_some_and(|m| m.from == t);
    if gl.folded {
        let t = Target::Group(g);
        let mut n = access::button(gl.bounds, &group.label, true, false);
        n.set_has_popup(HasPopup::Dialog);
        n.set_expanded(rb.drawer.as_ref().is_some_and(|d| d.group == Some(g)));
        if !group.tip.is_empty() {
            n.set_access_key(group.tip.as_str());
        }
        ids.insert(t, tree.push(parent, ("group", g), n));
        return;
    }
    let gid = tree.push(
        parent,
        ("group", g),
        access::named(Role::Group, gl.bounds, &group.label),
    );
    for (i, (cmd, slot)) in group.commands.iter().zip(&gl.slots).enumerate() {
        let t = Target::command(g, i);
        let id = tree.push(gid, ("command", i), command_node(cmd, slot.main, open(t)));
        ids.insert(t, id);
        if let Some(d) = slot.drop {
            let dt = Target::Command {
                group: g,
                command: i,
                piece: Piece::Drop,
            };
            let name = tr!("ribbon-options", command = cmd.label.clone());
            let mut n = access::button(d, &name, cmd.enabled, false);
            n.set_has_popup(HasPopup::Menu);
            n.set_expanded(open(dt));
            ids.insert(dt, tree.push(gid, ("drop", i), n));
        }
        if let Kind::Swatches { colors, .. } = &cmd.kind {
            for (k, ((_, name), r)) in colors.iter().zip(&slot.swatches).enumerate() {
                let st = Target::Command {
                    group: g,
                    command: i,
                    piece: Piece::Swatch(k),
                };
                let n = access::button(*r, name, cmd.enabled, false);
                ids.insert(st, tree.push(id, ("swatch", k), n));
            }
        }
    }
}

/// The ribbon under `parent`, and the node the keyboard is on: the open menu's row, else the
/// focused button, else the ribbon.
pub fn access(rb: &Ribbon, l: &Layout, tree: &mut Tree, parent: NodeId) -> NodeId {
    let mut ids: HashMap<Target, NodeId> = HashMap::new();
    let root = tree.push(
        parent,
        "ribbon",
        access::titled(Role::Group, l.bounds, &tr!("ribbon-name")),
    );
    let mut app = access::button(l.app, &rb.app_label, true, false);
    app.set_has_popup(HasPopup::Menu);
    app.set_expanded(rb.menu.as_ref().is_some_and(|m| m.from == Target::App));
    if !rb.app_tip.is_empty() {
        app.set_access_key(rb.app_tip.as_str());
    }
    ids.insert(Target::App, tree.push(root, "app", app));
    let quick = tree.push(
        root,
        "quick",
        access::titled(Role::Toolbar, l.quick_row, &tr!("ribbon-quick-access")),
    );
    for (i, (cmd, r)) in rb.quick.iter().zip(&l.quick).enumerate() {
        let open = rb.menu.as_ref().is_some_and(|m| m.from == Target::Quick(i));
        let id = tree.push(quick, i, command_node(cmd, *r, open));
        ids.insert(Target::Quick(i), id);
    }
    let list = tree.push(root, "tabs", access::node(Role::TabList, l.tab_row));
    for (i, (tab, r)) in rb.tabs.iter().zip(&l.tabs).enumerate() {
        let mut n = access::titled(Role::Tab, *r, &tab.label);
        n.set_selected(i == rb.current);
        access::focusable(&mut n, true);
        if !tab.tip.is_empty() {
            n.set_access_key(tab.tip.as_str());
        }
        ids.insert(Target::Tab(i), tree.push(list, ("tab", i), n));
    }
    let label = rb.tabs.get(rb.current).map_or("", |t| t.label.as_str());
    if let Some(panel) = l.panel {
        let pid = tree.push(root, "panel", access::titled(Role::TabPanel, panel, label));
        for (g, gl) in l.groups.iter().enumerate() {
            group_nodes(rb, g, gl, tree, pid, &mut ids);
        }
    }
    if let Some(d) = &rb.drawer {
        let role = match d.group {
            Some(_) => Role::Group,
            None => Role::TabPanel,
        };
        let name = d
            .group
            .and_then(|g| rb.tabs.get(rb.current)?.groups.get(g))
            .map_or(label, |g| g.label.as_str());
        let did = tree.push(root, "drawer", access::titled(role, d.rect, name));
        for (g, _) in &d.groups {
            if let Some(gl) = d.group_at(*g) {
                group_nodes(rb, *g, &gl, tree, did, &mut ids);
            }
        }
    }
    if let Some(m) = &rb.menu {
        let from = ids.get(&m.from).copied().unwrap_or(root);
        return m.chain.access(tree, from, "menu");
    }
    rb.focus.and_then(|f| ids.get(&f).copied()).unwrap_or(root)
}
