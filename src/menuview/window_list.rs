//! Window lists and the task and Quick Launch overflow menus.

use reprisescene::TreeId;
use smithay::output::Output;

use crate::{
    compositor::State,
    raster::Rect,
    startmenu::{ContextBitmaps, MenuItem, MenuStyle, place_popup},
    taskbar::WindowListRow,
    window::WindowId,
};

use super::*;

impl State {
    pub fn open_window_list(&mut self, tree: TreeId, i: usize) {
        let Some((output, btn, mut wins)) = self.bar(tree).map(|b| {
            let btn = list_anchor(&b.layout, i);
            let wins = b
                .slots
                .get(i)
                .map(|s| s.windows.clone())
                .unwrap_or_default();
            (b.output.clone(), btn, wins)
        }) else {
            return;
        };
        let live = self.task_windows();
        wins.retain(|w| live.contains(w));
        if wins.len() < 2 {
            return;
        }
        self.close_menu();
        let style = MenuStyle::context(&self.config.theme, ContextBitmaps::Icons);
        let px = self.context_icon_px(&output);
        let titles: Vec<String> = wins
            .iter()
            .map(|&w| self.win(w).map(|x| x.shown_title()).unwrap_or_default())
            .collect();
        let recent = self.has_recent(wins[0]);
        let (items, rows) = crate::taskbar::window_list(&titles, self.desktops.count, recent);
        let mut waits = RowIcons::default();
        let items: Vec<MenuItem> = (items.into_iter().zip(&rows).enumerate())
            .map(|(n, (item, row))| match row {
                Some(WindowListRow::Window(k)) => {
                    let icon = self.menu_window_icon(n, wins[*k], px, &mut waits);
                    item.icon(icon)
                }
                _ => item,
            })
            .collect();
        let usable = self.usable_area(Some(&output));
        let layout = (style.at_scale(self.draw_scale_at(Some(&output)))).layout_in(
            &self.config.theme,
            &self.text,
            &items,
            usable,
        );
        let p = self.bar_placement(&output);
        let at = p.anchor_point(Rect::new(
            p.shown.x + btn.x,
            p.shown.y + btn.y,
            btn.width,
            btn.height,
        ));
        let pos = place_popup(at, (layout.width, layout.height), usable);
        let kind = MenuKind::WindowList {
            windows: wins,
            rows,
            button: i,
        };
        self.push_menu(0, pos, layout, items, output, kind, MenuFrom::Bar);
        self.set_row_icons(0, waits);
        self.redraw_menu(0);
    }

    pub fn open_task_overflow(&mut self, tree: TreeId) {
        let Some(b) = self.bar(tree) else { return };
        let Some(more) = b.layout.more else { return };
        let output = b.output.clone();
        let (keys, rows): (Vec<_>, Vec<_>) = (b.layout.tasks.len()..b.slots.len())
            .filter_map(|i| {
                let key = crate::taskbar::task_key(&b.slots, i)?;
                let title = self.task_button_name(b, i).map(|(t, _)| t);
                let slot = b.slots.get(i)?;
                let asks = self.latest_ask(std::slice::from_ref(slot)).is_some();
                let window = slot.windows.first().copied();
                Some((key, (title.unwrap_or_default(), window, asks)))
            })
            .unzip();
        if keys.is_empty() {
            return;
        }
        self.close_menu();
        let px = self.context_icon_px(&output);
        let mut waits = RowIcons::default();
        let items: Vec<MenuItem> = (rows.into_iter().enumerate())
            .map(|(n, (title, window, asks))| {
                let icon = window.and_then(|w| self.menu_window_icon(n, w, px, &mut waits));
                let mut item = MenuItem::entry(title).icon(icon);
                mark_attention(&mut item, asks);
                item
            })
            .collect();
        let kind = MenuKind::TaskOverflow { bar: tree, keys };
        self.push_overflow(output, more, items, kind, waits);
    }

    /// Marks the open task » menu's rows whose windows want attention now; called as the bar
    /// redraws, so an ask or an answer shows while the menu is open.
    pub(crate) fn mark_task_overflow(&mut self) {
        let Some(m) = self.menus.first() else { return };
        let MenuKind::TaskOverflow { bar, keys } = &m.kind else {
            return;
        };
        let Some(b) = self.bar(*bar) else { return };
        let asks: Vec<bool> = (keys.iter())
            .map(|key| {
                crate::taskbar::find_task(&b.slots, key)
                    .and_then(|i| b.slots.get(i))
                    .is_some_and(|slot| self.latest_ask(std::slice::from_ref(slot)).is_some())
            })
            .collect();
        let mut changed = false;
        for (item, asks) in self.menus[0].items.iter_mut().zip(asks) {
            changed |= mark_attention(item, asks);
        }
        if changed {
            self.redraw_menu(0);
        }
    }

    /// The menu off the Quick Launch band's » cell: the launchers the band hides, each with its
    /// icon and name.
    pub fn open_quick_overflow(&mut self, tree: TreeId) {
        let Some(b) = self.bar(tree) else { return };
        let Some(more) = b.layout.quick_more else {
            return;
        };
        let output = b.output.clone();
        let hidden: Vec<(String, String, Option<String>)> = (self.quicklaunch)
            .iter()
            .skip(b.layout.quick.len())
            .map(|q| {
                (
                    q.file.clone(),
                    q.name(&self.app_index),
                    q.entry.icon.clone(),
                )
            })
            .collect();
        if hidden.is_empty() {
            return;
        }
        self.close_menu();
        let px = self.context_icon_px(&output);
        let mut waits = RowIcons::default();
        let mut files = Vec::with_capacity(hidden.len());
        let mut items = Vec::with_capacity(hidden.len());
        for (n, (file, label, icon)) in hidden.into_iter().enumerate() {
            let names = crate::quicklaunch::icon_names(icon.as_deref());
            let icon = self.menu_icon_first(n, names, px, &mut waits);
            items.push(MenuItem::entry(label).icon(icon));
            files.push(file);
        }
        let kind = MenuKind::QuickOverflow { bar: tree, files };
        self.push_overflow(output, more, items, kind, waits);
    }

    /// Opens `items` as a menu off the bar cell `cell` (bar coordinates) on `output`.
    fn push_overflow(
        &mut self,
        output: Output,
        cell: Rect,
        items: Vec<MenuItem>,
        kind: MenuKind,
        waits: RowIcons,
    ) {
        let style = MenuStyle::context(&self.config.theme, ContextBitmaps::Icons);
        let usable = self.usable_area(Some(&output));
        // A task row turns bold as its window asks while the menu is open, so each is laid out bold.
        let measured: Vec<MenuItem> = match kind {
            MenuKind::TaskOverflow { .. } => items.iter().map(|i| i.clone().bold(true)).collect(),
            _ => items.clone(),
        };
        let layout = (style.at_scale(self.draw_scale_at(Some(&output)))).layout_in(
            &self.config.theme,
            &self.text,
            &measured,
            usable,
        );
        let p = self.bar_placement(&output);
        let cell = Rect::new(
            p.shown.x + cell.x,
            p.shown.y + cell.y,
            cell.width,
            cell.height,
        );
        let pos = place_popup(p.anchor_point(cell), (layout.width, layout.height), usable);
        self.push_menu(0, pos, layout, items, output, kind, MenuFrom::Bar);
        self.set_row_icons(0, waits);
        self.redraw_menu(0);
        self.redraw_taskbars();
    }

    pub(super) fn window_list_activate(&mut self, windows: &[WindowId], row: WindowListRow) {
        let all = self.task_windows();
        let live: Vec<WindowId> = windows
            .iter()
            .copied()
            .filter(|w| all.contains(w))
            .collect();
        match row {
            WindowListRow::Window(k) => {
                if let Some(&w) = windows.get(k)
                    && live.contains(&w)
                {
                    self.bring_up(w);
                }
            }
            WindowListRow::Minimize => {
                self.bulk_minimize(&live, |s| {
                    for &w in &live {
                        if s.win(w).is_some_and(|x| !x.minimized) {
                            s.set_minimized(w, true);
                        }
                    }
                });
            }
            WindowListRow::Close => {
                self.leave_bar_keys_for(&live);
                self.close_from_outside(&live);
            }
            WindowListRow::MoveToMenu | WindowListRow::RecentMenu => {}
            WindowListRow::MoveTo(n) => self.move_seen_to_desktop(&live, n),
        }
    }
}

/// Marks a task » row whose window wants attention: a bold label, described to a screen reader.
/// True if the row changed.
fn mark_attention(item: &mut MenuItem, asks: bool) -> bool {
    let MenuItem::Entry { bold, .. } = item else {
        return false;
    };
    if *bold == asks {
        return false;
    }
    *item = std::mem::replace(item, MenuItem::Separator)
        .bold(asks)
        .note(asks.then(reprisekit::taskbar::attention));
    true
}
