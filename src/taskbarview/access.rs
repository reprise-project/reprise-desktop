use std::time::Instant;

use reprisescene::TreeId;

use super::Bar;
use crate::{compositor::State, menuview::MenuRoot};

impl Bar {
    /// The slots waiting behind the task row's ».
    pub(crate) fn hidden_slots(&self) -> &[crate::taskbar::Slot<crate::window::WindowId>] {
        self.slots
            .get(self.layout.tasks.len()..)
            .unwrap_or_default()
    }
}

impl State {
    pub fn task_button_name(&self, bar: &Bar, i: usize) -> Option<(String, bool)> {
        if let Some(id) = bar.slots.get(i).and_then(|s| s.dialog) {
            let v = self.dialogs.views.iter().find(|v| v.id == id)?;
            return Some((v.dialog.title.clone(), self.active_dialog_id() == Some(id)));
        }
        let active = self.active_task_window();
        let live = |w: &crate::window::Window| active == Some(w.id);
        let wins: Vec<&crate::window::Window> = (bar.slots.get(i)?.windows.iter())
            .filter_map(|&w| self.win(w))
            .collect();
        match wins.as_slice() {
            [] => {
                let k = bar.slots.get(i).and_then(|s| s.pin)?;
                self.quicklaunch
                    .get(k)
                    .map(|q| (q.entry.label.clone(), false))
            }
            [w] => Some((crate::taskbar::task_title(&self.app_index, w), live(w))),
            many => {
                let name = crate::taskbar::group_name(&self.app_index, &many[0].app_id());
                let active = many.iter().any(|w| live(w));
                Some((
                    reprisekit::tr!(
                        "bar-group-title",
                        name = name,
                        count = many.len().to_string()
                    ),
                    active,
                ))
            }
        }
    }

    /// The unread count a task button of `app`'s windows, or of Quick Launch pin `pin`, shows.
    pub(super) fn task_badge(&self, app: &str, pin: Option<usize>) -> Option<u32> {
        let pin = pin
            .and_then(|p| self.quicklaunch.get(p))
            .map(|q| q.file.as_str());
        let keys = crate::launcherentry::app_keys(app, pin, &self.app_index);
        self.launcher_entries.badge(&keys)
    }

    fn task_button_badge(&self, bar: &Bar, i: usize) -> Option<u32> {
        if !self.config.taskbar.badges || bar.slots.get(i).and_then(|s| s.dialog).is_some() {
            return None;
        }
        let app = (bar.slots.get(i)?.windows.first())
            .and_then(|&w| self.win(w))
            .map_or_else(String::new, |w| w.app_id());
        self.task_badge(&app, bar.slots.get(i).and_then(|s| s.pin))
    }

    fn tray_cell_name(&self, bar: TreeId, i: usize) -> String {
        let revealed = self.bar(bar).map_or(0, |b| b.layout.tray_hidden);
        let tray = self.tray.as_ref();
        let item = match crate::tray::cell_at(self, bar, i) {
            crate::tray::Cell::Hidden(_) => tray.and_then(|t| t.item_at(revealed, 0, i)),
            crate::tray::Cell::Item(k) => tray.and_then(|t| t.items.get(k)),
            crate::tray::Cell::Builtin(b) => {
                return (crate::tray::builtin::shown(self).get(b))
                    .and_then(|&b| crate::tray::builtin::label(self, b))
                    .unwrap_or_default();
            }
        };
        item.map(crate::tray::TrayItem::name).unwrap_or_default()
    }

    /// When the latest window on `slots` began asking for attention; None when none asks.
    pub(crate) fn latest_ask(
        &self,
        slots: &[crate::taskbar::Slot<crate::window::WindowId>],
    ) -> Option<Instant> {
        (slots.iter().flat_map(|s| &s.windows))
            .filter_map(|&w| self.win(w)?.attention)
            .max()
    }

    pub(super) fn more_open(&self, tree: TreeId) -> bool {
        self.menu_root() == Some(MenuRoot::TaskOverflow(tree))
    }

    pub(super) fn quick_more_open(&self, tree: TreeId) -> bool {
        self.menu_root() == Some(MenuRoot::QuickOverflow(tree))
    }

    pub(super) fn chevron_open(&self, bar: &Bar) -> bool {
        bar.tray_open || crate::trayflyout::open_on(self).as_ref() == Some(&bar.output)
    }

    pub fn taskbar_access(&self, bar: &Bar) -> reprisekit::access::Tree {
        let l = &bar.layout;
        let names = crate::taskbar::TaskbarNames {
            start_open: bar.start_pressed,
            quick: (0..l.quick.len())
                .map(|i| (self.quicklaunch.get(i)).map_or(String::new(), |q| q.entry.label.clone()))
                .collect(),
            desktop: self.desktops.current,
            pager: (0..l.pager.len()).map(|i| self.desktop_name(i)).collect(),
            pager_attention: (self.pager_buttons().iter()).map(|p| p.attention).collect(),
            tasks: (0..l.tasks.len())
                .map(|i| self.task_button_name(bar, i).unwrap_or_default())
                .collect(),
            attention: (0..l.tasks.len())
                .map(|i| {
                    (bar.slots.get(i).into_iter().flat_map(|s| &s.windows))
                        .any(|&w| self.win(w).is_some_and(|w| w.attention.is_some()))
                })
                .collect(),
            badges: (0..l.tasks.len())
                .map(|i| self.task_button_badge(bar, i))
                .collect(),
            focus: self.bar_focus(bar),
            tray: (0..l.tray.len())
                .map(|i| self.tray_cell_name(bar.tree, i))
                .collect(),
            hidden_open: self.chevron_open(bar),
            more_open: self.more_open(bar.tree),
            more_attention: self.latest_ask(bar.hidden_slots()).is_some(),
            quick_more_open: self.quick_more_open(bar.tree),
            meter: crate::netspeed::line(self).unwrap_or_default(),
            clock: crate::taskbar::clock_text(),
            date: crate::taskbar::date_text(),
        };
        let rect = self.bar_placement(&bar.output).shown;
        let mut tree = crate::access::root(
            reprisekit::access::accesskit::Role::Window,
            &reprisekit::tr!("bar-taskbar-name"),
            rect,
        );
        crate::taskbar::access(l, &names, &mut tree, reprisekit::access::ROOT);
        tree
    }
}
