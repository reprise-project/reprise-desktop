use super::*;
use crate::access::accesskit::{HasPopup, NodeId, Orientation, Role};
use crate::access::{self, Tree};
use crate::raster::Rect;

/// What the taskbar's `access` part says, parallel to the layout's rects.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TaskbarNames {
    pub start_open: bool,
    pub quick: Vec<String>,
    pub desktop: usize,
    /// Each pager button's desktop name; "Desktop n" past the list.
    pub pager: Vec<String>,
    pub pager_attention: Vec<bool>,
    pub tasks: Vec<(String, bool)>,
    pub attention: Vec<bool>,
    /// Per task button, its program's unread count, read after the title.
    pub badges: Vec<Option<u32>>,
    pub tray: Vec<String>,
    /// The flyout or a tray arrow's run is open: the ^ cell reads expanded (a tray arrow is then named Hide).
    pub hidden_open: bool,
    pub more_open: bool,
    /// A window behind the task row's » wants attention.
    pub more_attention: bool,
    pub quick_more_open: bool,
    /// The network meter's readings on one line.
    pub meter: String,
    pub clock: String,
    pub date: String,
    pub focus: Option<TaskbarHit>,
}

pub fn attention() -> String {
    tr!("access-attention")
}

/// A task button's name with its unread badge: "Mail, 3 unread".
pub fn unread(title: &str, count: u32) -> String {
    tr!("taskbar-unread", title = title, count = count as i64)
}
/// Name and tip of the Quick Launch band's » cell.
pub fn quick_more_name() -> String {
    tr!("access-quick-more-name")
}

/// The taskbar's `access` part, in taskbar coordinates; titles and tips are taken as they are (an `&` is text).
pub fn access(layout: &TaskbarLayout, names: &TaskbarNames, tree: &mut Tree, parent: NodeId) {
    let button = |r: Rect, name: &str| {
        let mut n = access::node(Role::Button, r);
        if !name.is_empty() {
            n.set_label(name);
        }
        access::focusable(&mut n, true);
        n
    };
    let mut focus = None;
    let mut mark = |hit: TaskbarHit, id: NodeId| {
        if names.focus == Some(hit) {
            focus = Some(id);
        }
    };
    let start_rect = layout
        .disc_past_bar()
        .map_or(layout.start, |d| layout.start.union(&d));
    let mut start = button(start_rect, &tr!("taskbar-access-start"));
    start.set_has_popup(HasPopup::Menu);
    start.set_expanded(names.start_open);
    mark(TaskbarHit::Start, tree.push(parent, "start", start));
    let vertical = layout.edge.is_side();
    let bar = |tree: &mut Tree, key: &str, rects: &[Rect], name: &str| {
        let all = rects.iter().skip(1).fold(rects[0], |u, r| u.union(r));
        let mut n = access::named(Role::Toolbar, all, name);
        if vertical {
            n.set_orientation(Orientation::Vertical);
        }
        tree.push(parent, key, n)
    };
    let wants = |n: &mut crate::access::accesskit::Node, on: Option<&bool>| {
        if on == Some(&true) {
            n.set_description(attention());
        }
    };
    let quick_cells: Vec<Rect> = layout
        .quick
        .iter()
        .copied()
        .chain(layout.quick_more)
        .collect();
    // The bands read in the order they are drawn: the pager, then Quick Launch, with the task
    // row before both when it is the first band.
    let tools = |tree: &mut Tree, mark: &mut dyn FnMut(TaskbarHit, NodeId)| {
        if !layout.pager.is_empty() {
            let id = bar(
                tree,
                "pager",
                &layout.pager,
                &tr!("taskbar-access-desktops"),
            );
            for (i, r) in layout.pager.iter().enumerate() {
                let name = (names.pager.get(i).cloned())
                    .unwrap_or_else(|| tr!("taskbar-desktop-n", n = (i + 1) as i64));
                let mut n = button(*r, &name);
                n.set_toggled((i == names.desktop).into());
                wants(&mut n, names.pager_attention.get(i));
                mark(TaskbarHit::Pager(i), tree.push(id, i, n));
            }
        }
        if !quick_cells.is_empty() {
            let id = bar(
                tree,
                "quick",
                &quick_cells,
                &tr!("taskbar-access-quick-launch"),
            );
            for (i, (r, name)) in layout.quick.iter().zip(&names.quick).enumerate() {
                mark(TaskbarHit::Quick(i), tree.push(id, i, button(*r, name)));
            }
            if let Some(r) = layout.quick_more {
                let mut n = button(r, &quick_more_name());
                n.set_has_popup(HasPopup::Menu);
                n.set_expanded(names.quick_more_open);
                mark(TaskbarHit::QuickMore, tree.push(id, "more", n));
            }
        }
    };
    let tasks = |tree: &mut Tree, mark: &mut dyn FnMut(TaskbarHit, NodeId)| {
        if !layout.tasks.is_empty() {
            let id = bar(
                tree,
                "tasks",
                &layout.tasks,
                &tr!("taskbar-access-running-applications"),
            );
            for (i, (r, (title, active))) in layout.tasks.iter().zip(&names.tasks).enumerate() {
                let mut n = match names.badges.get(i).copied().flatten() {
                    Some(count) => button(*r, &unread(title, count)),
                    None => button(*r, title),
                };
                n.set_toggled((*active).into());
                wants(&mut n, names.attention.get(i));
                mark(TaskbarHit::Task(i), tree.push(id, i, n));
            }
        }
    };
    if layout.bands.tasks_first {
        tasks(tree, &mut mark);
        tools(tree, &mut mark);
    } else {
        tools(tree, &mut mark);
        tasks(tree, &mut mark);
    }
    if let Some(r) = layout.more {
        let mut n = button(r, &tr!("taskbar-access-show-more-windows"));
        n.set_has_popup(HasPopup::Menu);
        n.set_expanded(names.more_open);
        wants(&mut n, Some(&names.more_attention));
        mark(TaskbarHit::More, tree.push(parent, "more", n));
    }
    if let Some(r) = layout.chevron {
        // A tray arrow opens the run in place: no popup, and named for
        // what pressing it does. With items folded behind it, it opens the flyout as the ^ does.
        let mut n = if !layout.tray_arrow || layout.tray_folded > 0 {
            let mut n = button(r, &tr!("taskbar-access-show-hidden-icons"));
            n.set_has_popup(HasPopup::Dialog);
            n
        } else if names.hidden_open {
            button(r, &tr!("taskbar-access-hide-inactive-icons"))
        } else {
            button(r, &tr!("taskbar-access-show-hidden-icons"))
        };
        n.set_expanded(names.hidden_open);
        mark(TaskbarHit::Chevron, tree.push(parent, "chevron", n));
    }
    if !layout.tray.is_empty() {
        let id = bar(
            tree,
            "tray",
            &layout.tray,
            &tr!("taskbar-access-notification-area"),
        );
        for (i, (r, name)) in layout.tray.iter().zip(&names.tray).enumerate() {
            mark(TaskbarHit::Tray(i), tree.push(id, i, button(*r, name)));
        }
    }
    if let Some(r) = layout.meter {
        let mut n = access::static_text(r, &tr!("taskbar-access-network-speed"), true);
        if !names.meter.is_empty() {
            n.set_description(names.meter.as_str());
        }
        tree.push(parent, "meter", n);
    }
    if !layout.clock.is_empty() {
        let mut clock = button(layout.clock, &names.clock);
        if !names.date.is_empty() {
            clock.set_description(names.date.as_str());
        }
        mark(TaskbarHit::Clock, tree.push(parent, "clock", clock));
    }
    if let Some(r) = layout.show_desktop {
        let id = tree.push(
            parent,
            "show_desktop",
            button(r, &tr!("taskbar-access-show-desktop")),
        );
        mark(TaskbarHit::ShowDesktop, id);
    }
    if let Some(id) = focus {
        tree.set_focus(id);
    }
}
