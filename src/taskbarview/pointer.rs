use std::sync::Arc;

use reprisescene::{Input, TreeId};
use smithay::output::Output;

use super::{Anchored, DRAG_PX, anchored, quick_icon};
use crate::{
    compositor::State,
    input::{BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, Hit, Interaction},
    menuview::MenuRoot,
    output::upload_scaled,
    quicklaunch::QuickItem,
    taskbar::{TaskKey, TaskbarHit},
    taskslide,
    window::WindowId,
};

impl State {
    pub fn taskbar_hover(&mut self, tree: Option<TreeId>, hit: TaskbarHit) {
        let area = tree.filter(|&t| {
            matches!(hit, TaskbarHit::Tray(_) | TaskbarHit::Chevron)
                || self.bar(t).is_some_and(|b| {
                    let p = self.drag_point();
                    let (x, y) = self.bar_local(b, p.x, p.y);
                    b.layout.notification.contains(x, y)
                })
        });
        crate::trayreveal::hover(self, area);
        let none = (false, None, None, None, false, None, false);
        let (fade_in, fade_out) = self.config.effects.hover_ms();
        let now = crate::animclock::now();
        let hot_x = match (hit, tree.and_then(|t| self.bar(t))) {
            (TaskbarHit::Task(i), Some(bar)) => self.task_pointer_x(bar, i),
            _ => None,
        };
        let mut changed = Vec::new();
        let mut moved = Vec::new();
        let (mut strip_was, mut strip_now) = (false, false);
        for bar in &mut self.bars {
            bar.task_hot_x = if Some(bar.tree) == tree { hot_x } else { None };
            let want = if Some(bar.tree) != tree {
                none
            } else {
                match hit {
                    TaskbarHit::Start => (true, None, None, None, false, None, false),
                    TaskbarHit::Quick(i) => (false, Some(i), None, None, false, None, false),
                    TaskbarHit::Pager(i) => (false, None, Some(i), None, false, None, false),
                    TaskbarHit::Task(i) => {
                        let key = crate::taskbar::task_key(&bar.slots, i);
                        (false, None, None, key, false, None, false)
                    }
                    TaskbarHit::ShowDesktop => (false, None, None, None, true, None, false),
                    TaskbarHit::More | TaskbarHit::QuickMore => {
                        (false, None, None, None, false, Some(hit), false)
                    }
                    TaskbarHit::Chevron => (false, None, None, None, false, None, true),
                    _ => none,
                }
            };
            let was = (
                bar.start_hot,
                bar.quick_hot,
                bar.pager_hot,
                bar.task_hot,
                bar.show_desktop_hot,
                bar.more_hot,
                bar.chevron_hot,
            );
            strip_was |= was.4;
            strip_now |= want.4;
            if was != want {
                bar.spot_fade =
                    crate::taskbar::spot_fade(bar.spot_fade, was.3, want.3, now, fade_in);
                (
                    bar.start_hot,
                    bar.quick_hot,
                    bar.pager_hot,
                    bar.task_hot,
                    bar.show_desktop_hot,
                    bar.more_hot,
                    bar.chevron_hot,
                ) = want;
                bar.start_glow.set(want.0, now, fade_in, fade_out);
                changed.push(bar.tree);
            } else {
                moved.push(bar.tree);
            }
        }
        for t in changed {
            self.redraw_taskbar(t);
            self.watch_bar(t);
        }
        for t in moved {
            self.spot_moved(t);
        }
        if strip_was != strip_now {
            crate::peek::show_desktop_hover(self, strip_now);
        }
    }

    /// Hover the bars afresh where the pointer rests: their hot cells are
    /// the last layout's, and a bar moved or relaid under a still pointer
    /// would keep one lit until the next motion.
    pub(crate) fn rehover_bars(&mut self) {
        if self.pointer_free() {
            let p = self.pointer_location();
            self.repoint(p, smithay::backend::input::InputTime::now());
        } else {
            self.taskbar_hover(None, TaskbarHit::Nothing);
        }
    }

    pub fn taskbar_press(
        &mut self,
        tree: TreeId,
        hit: TaskbarHit,
        button: u32,
        at: (i32, i32),
        shift: bool,
        closed: Option<MenuRoot>,
    ) {
        let pinned = self.config.taskbar.pinned;
        match hit {
            TaskbarHit::Task(i) => {
                if let Some(id) = self.task_button_dialog(tree, i) {
                    if button == BTN_LEFT {
                        self.focus_dialog(id);
                    }
                    return;
                }
                if pinned && button == BTN_MIDDLE {
                    self.task_button_launch(tree, i);
                    return;
                }
                if button == BTN_RIGHT {
                    self.task_button_menu(tree, i, at, shift, closed);
                    return;
                }
                if button != BTN_LEFT {
                    return;
                }
                let group = self
                    .bar(tree)
                    .and_then(|b| b.slots.get(i))
                    .is_some_and(|s| s.windows.len() > 1);
                let listed = crate::taskbar::press_timing(pinned, group)
                    == crate::taskbar::PressTiming::OnPress;
                if listed {
                    let list_was_open = closed == Some(MenuRoot::WindowList(i));
                    self.task_button_click(tree, i, list_was_open);
                }
                // A group whose list opened on the press is held too, so it can be dropped on a
                // pager number.
                let p = self.pointer_location();
                let held = self.bar(tree).and_then(|b| {
                    let key = crate::taskbar::task_key(&b.slots, i)?;
                    let slot = b.layout.tasks.get(i).map_or(0, |r| b.layout.to_along(*r).x);
                    let grab = self.bar_along(b, f64::from(at.0), f64::from(at.1)) - slot;
                    Some((key, grab, b.layout.along_f(p.x, p.y)))
                });
                if let Some((key, grab, along0)) = held {
                    self.interaction = Interaction::TaskPress {
                        bar: tree,
                        key,
                        along0,
                        grab,
                        dragging: false,
                        listed,
                    };
                    self.redraw_taskbar(tree);
                }
            }
            TaskbarHit::Start if button == BTN_LEFT => self.toggle_start(tree),
            TaskbarHit::Start if button == BTN_RIGHT => self.open_start_button_menu(at),
            TaskbarHit::Quick(index) if button == BTN_LEFT => {
                let icon_px = self.config.theme.icon_size();
                let grab = self.bar(tree).map_or((0, 0), |b| {
                    let Some(r) = b.layout.quick.get(index) else {
                        return (0, 0);
                    };
                    let (ix, iy) = crate::taskbar::quick_icon_origin(*r, icon_px, 1);
                    let (lx, ly) = self.bar_local(b, f64::from(at.0), f64::from(at.1));
                    (lx - ix, ly - iy)
                });
                let p = self.pointer_location();
                self.interaction = Interaction::QuickPress {
                    bar: tree,
                    index,
                    p0: (p.x, p.y),
                    grab,
                    dragging: false,
                };
                if let Some(b) = self.bar_mut(tree) {
                    b.quick_pressed = Some(index);
                }
                self.redraw_taskbar(tree);
            }
            TaskbarHit::Quick(index) if button == BTN_RIGHT => self.open_quick_menu(index, at),
            TaskbarHit::Pager(i) if button == BTN_RIGHT => self.open_taskbar_menu(at, Some(i)),
            TaskbarHit::Nothing | TaskbarHit::Resize | TaskbarHit::Clock | TaskbarHit::Meter
                if button == BTN_RIGHT =>
            {
                self.open_taskbar_menu(at, None)
            }
            TaskbarHit::ShowDesktop if button == BTN_LEFT => self.toggle_show_desktop(),
            TaskbarHit::More if button == BTN_LEFT => {
                if closed != Some(MenuRoot::TaskOverflow(tree)) {
                    self.open_task_overflow(tree);
                }
            }
            TaskbarHit::QuickMore if button == BTN_LEFT => {
                if closed != Some(MenuRoot::QuickOverflow(tree)) {
                    self.open_quick_overflow(tree);
                }
            }
            TaskbarHit::Pager(i) if button == BTN_LEFT => self.switch_desktop(i),
            TaskbarHit::Grip(i) if button == BTN_LEFT => {
                let Some(b) = self.bar(tree) else { return };
                let Some(g) = b.layout.grips.get(i) else {
                    return;
                };
                let dx =
                    self.bar_along(b, f64::from(at.0), f64::from(at.1)) - b.layout.to_along(*g).x;
                let band = b.layout.band_at_grip(i);
                let edge = b.layout.edge;
                self.interaction = Interaction::Band {
                    bar: tree,
                    band,
                    dx,
                };
                self.set_cursor(crate::taskbar::grip_cursor(edge));
            }
            TaskbarHit::Nothing if button == BTN_LEFT && !self.bar_shared.locked => {
                self.begin_bar_move(tree)
            }
            TaskbarHit::Resize if button == BTN_LEFT => self.begin_bar_size(tree),
            _ => {}
        }
    }

    fn task_button_dialog(&self, tree: TreeId, i: usize) -> Option<u64> {
        self.bar(tree)?.slots.get(i)?.dialog
    }

    fn task_button_menu(
        &mut self,
        tree: TreeId,
        i: usize,
        at: (i32, i32),
        shift: bool,
        closed: Option<MenuRoot>,
    ) {
        if self.config.taskbar.pinned && !shift {
            if closed != Some(MenuRoot::JumpList(i)) {
                self.open_jump_list(tree, i, at);
            }
            return;
        }
        let Some(wins) = self
            .bar(tree)
            .and_then(|b| b.slots.get(i).map(|s| s.windows.clone()))
        else {
            return;
        };
        match wins.as_slice() {
            [] => {}
            [w] => {
                if closed != Some(MenuRoot::Window(*w)) {
                    self.open_window_menu(*w, at, true);
                }
            }
            _ => {
                if closed != Some(MenuRoot::WindowList(i)) {
                    self.open_window_list(tree, i);
                }
            }
        }
    }

    pub fn taskbar_press_moved(&mut self) {
        let p = self.pointer_location();
        match self.interaction {
            Interaction::Band {
                bar: tree,
                band,
                dx,
            } => {
                let Some(b) = self.bar(tree) else { return };
                let at = self.bar_along(b, p.x, p.y);
                let next = b.layout.drag_band(self.bar_shared.bands, band, at - dx);
                if next != self.bar_shared.bands {
                    self.bar_shared.bands = next;
                    self.redraw_taskbars();
                }
            }
            Interaction::TaskPress {
                bar: tree,
                key,
                along0,
                grab,
                dragging,
                listed,
            } => {
                // A click that slips off a button onto its own bar's pager is no drop.
                let travelled = self
                    .bar(tree)
                    .is_some_and(|b| (b.layout.along_f(p.x, p.y) - along0).abs() >= DRAG_PX);
                let drop = self
                    .pager_drop(tree, key)
                    .filter(|&(on, _)| dragging || travelled || on != tree);
                if self.light_pager_drop(drop)
                    && drop.is_some()
                    && matches!(self.menu_root(), Some(MenuRoot::WindowList(_)))
                {
                    // The press moves the group now: the list it opened goes, with the hover
                    // and tip it lit.
                    self.close_menu();
                    self.taskbar_hover(None, TaskbarHit::Nothing);
                    crate::tooltip::hide(self);
                }
                if !dragging && let Some(b) = self.bar(tree) {
                    let held = self.held_task(b);
                    let x = held.and_then(|i| self.task_pointer_x(b, i));
                    let changed = held != b.task_held;
                    if let Some(b) = self.bar_mut(tree) {
                        b.task_hot_x = x;
                    }
                    if changed {
                        self.redraw_taskbar(tree);
                    } else {
                        self.spot_moved(tree);
                    }
                }
                // Over the pager the row holds still: the drop moves the window, not its button.
                if drop.is_some() {
                    return;
                }
                let Some((button, along, at)) = self.bar(tree).and_then(|b| {
                    let i = crate::taskbar::find_task(&b.slots, &key)?;
                    Some((i, b.layout.along_f(p.x, p.y), self.bar_point(b, p.x, p.y)))
                }) else {
                    return;
                };
                let moved = (along - along0).abs() >= DRAG_PX;
                if !crate::taskbar::press_drags(self.config.taskbar.pinned, dragging, moved) {
                    return;
                }
                if !dragging {
                    self.bar_shared.row_before = self.row_places();
                }
                let button = self.row_drag(tree, button, at);
                let key = self
                    .bar(tree)
                    .and_then(|b| crate::taskbar::task_key(&b.slots, button))
                    .unwrap_or(key);
                self.interaction = Interaction::TaskPress {
                    bar: tree,
                    key,
                    along0,
                    grab,
                    dragging: true,
                    listed,
                };
                self.slide_follow(tree, key, grab);
                if !dragging {
                    if let Some(b) = self.bar_mut(tree) {
                        b.task_hot_x = None;
                    }
                    self.redraw_taskbar(tree);
                }
            }
            Interaction::ArrowPress { bar } => crate::trayreveal::press_moved(self, bar),
            Interaction::TrayPress { bar, p0, dragging } => {
                crate::tray::drag::moved(self, bar, p0, dragging)
            }
            Interaction::QuickPress {
                bar: tree,
                index,
                p0,
                grab,
                dragging,
            } => {
                let Some(b) = self.bar(tree) else { return };
                let moved = b.layout.quick_drag(p.x - p0.0, p.y - p0.1);
                if !dragging && (self.bar_shared.locked || moved < DRAG_PX) {
                    let want =
                        (self.bar_hit(b, p.x, p.y) == TaskbarHit::Quick(index)).then_some(index);
                    if b.quick_pressed != want {
                        if let Some(b) = self.bar_mut(tree) {
                            b.quick_pressed = want;
                        }
                        self.redraw_taskbar(tree);
                    }
                    return;
                }
                let (lx, ly) = self.bar_local(b, p.x, p.y);
                let slot = b.layout.drop_slot(lx, ly);
                let output = b.output.clone();
                self.interaction = Interaction::QuickPress {
                    bar: tree,
                    index,
                    p0,
                    grab,
                    dragging: true,
                };
                if !dragging {
                    self.quick_ghost_start(&output, index);
                }
                if let Some(ghost) = self.bar_shared.quick_ghost {
                    let outputs =
                        self.scene
                            .move_on_outputs(ghost, p.x as i32 - grab.0, p.y as i32 - grab.1);
                    self.redraw_nodes(outputs, &[]);
                }
                let Some(b) = self.bar_mut(tree) else { return };
                if b.quick_pressed.is_some() || b.quick_drop != Some(slot) || b.quick_hot.is_some()
                {
                    b.quick_pressed = None;
                    b.quick_hot = None;
                    b.quick_drop = Some(slot);
                    self.redraw_taskbar(tree);
                }
            }
            _ => {}
        }
    }

    pub fn end_taskbar_press(&mut self) {
        match self.interaction {
            Interaction::Band { .. } => {
                self.interaction = Interaction::Idle;
                self.save_taskbar_state();
            }
            Interaction::TaskPress {
                bar: tree,
                key,
                dragging: true,
                ..
            } => {
                let drop = self.end_pager_drop();
                self.interaction = Interaction::Idle;
                let before = std::mem::take(&mut self.bar_shared.row_before);
                // The drop moves the window, so the row goes back to its order before the drag.
                let key = match drop {
                    Some(_) => self.put_row_places(tree, key, before),
                    None => key,
                };
                self.slide_release(tree);
                self.quick_store_order();
                if let Some(n) = drop {
                    self.drop_task_on_desktop(tree, key, n);
                }
                crate::taskpreview::release(self);
            }
            Interaction::TaskPress {
                bar: tree,
                key,
                listed,
                ..
            } => {
                if let Some(n) = self.end_pager_drop() {
                    self.interaction = Interaction::Idle;
                    self.redraw_taskbar(tree);
                    self.drop_task_on_desktop(tree, key, n);
                    crate::taskpreview::release(self);
                    return;
                }
                let pinned = self.config.taskbar.pinned;
                // A press that listed a group, or a button that became a group while held, does
                // nothing on release.
                let held = (!listed).then(|| self.bar(tree)).flatten().and_then(|b| {
                    let i = self.held_task(b)?;
                    let group = b.slots.get(i).is_some_and(|s| s.windows.len() > 1);
                    let timing = crate::taskbar::press_timing(pinned, group);
                    (timing == crate::taskbar::PressTiming::OnRelease).then_some(i)
                });
                self.interaction = Interaction::Idle;
                self.redraw_taskbar(tree);
                if let Some(i) = held {
                    self.task_button_click(tree, i, false);
                }
                crate::taskpreview::release(self);
            }
            Interaction::QuickPress {
                bar: tree,
                index,
                dragging,
                ..
            } => {
                self.interaction = Interaction::Idle;
                self.quick_ghost_end();
                let p = self.pointer_location();
                let on = self
                    .bar(tree)
                    .is_some_and(|b| self.bar_hit(b, p.x, p.y) == TaskbarHit::Quick(index));
                let slot = self.bar_mut(tree).and_then(|b| {
                    b.quick_pressed = None;
                    b.quick_drop.take()
                });
                self.redraw_taskbar(tree);
                if dragging {
                    if let Some(slot) = slot {
                        self.quick_move(index, slot);
                    }
                } else if on {
                    self.run_quick(index);
                }
            }
            Interaction::ArrowPress { bar } => {
                self.interaction = Interaction::Idle;
                crate::trayreveal::release(self, bar);
            }
            Interaction::TrayPress { bar, dragging, .. } => {
                self.interaction = Interaction::Idle;
                crate::tray::drag::release(self, bar, dragging);
            }
            _ => {}
        }
    }

    pub fn cancel_taskbar_press(&mut self, was: Interaction) {
        match was {
            Interaction::TaskPress {
                bar: tree,
                dragging: true,
                ..
            } => {
                self.end_pager_drop();
                self.slide_release(tree);
                self.quick_store_order();
                crate::taskpreview::release(self);
            }
            Interaction::TaskPress { bar: tree, .. } => {
                self.end_pager_drop();
                self.redraw_taskbar(tree);
                crate::taskpreview::release(self);
            }
            Interaction::QuickPress { bar: tree, .. } => {
                self.quick_ghost_end();
                if let Some(b) = self.bar_mut(tree) {
                    b.quick_pressed = None;
                    b.quick_drop = None;
                }
                self.redraw_taskbar(tree);
            }
            Interaction::ArrowPress { bar } => crate::trayreveal::set_held(self, bar, false),
            Interaction::TrayPress { bar, .. } => crate::tray::drag::cancel(self, bar),
            Interaction::Band { .. } => self.save_taskbar_state(),
            _ => {}
        }
    }

    pub fn save_taskbar_state(&self) {
        let Some(read) = self.state_read() else {
            return;
        };
        let s = &self.bar_shared;
        crate::state::save_taskbar(read, s.locked, s.bands, s.quick_shown);
    }

    pub fn toggle_taskbar_lock(&mut self) {
        self.bar_shared.locked = !self.bar_shared.locked;
        self.save_taskbar_state();
        self.redraw_taskbars();
    }

    pub fn toggle_quick_shown(&mut self) {
        self.bar_shared.quick_shown = !self.bar_shared.quick_shown;
        self.save_taskbar_state();
        self.redraw_taskbars();
    }

    /// Moves button `i` of bar `tree` to where it is dragged, `at` (along, across) on the task
    /// rows; returns its index there.
    fn row_drag(&mut self, tree: TreeId, i: usize, at: (i32, i32)) -> usize {
        let Some(bar) = self.bar(tree) else { return i };
        let Some(key) = crate::taskbar::task_key(&bar.slots, i) else {
            return i;
        };
        let slot = crate::taskbar::row_drop_slot(
            &bar.layout.along_rects(&bar.layout.tasks),
            bar.layout.task_rows(),
            &bar.slots,
            i,
            at,
        );
        let Some((order, anchors)) = crate::taskbar::reorder_shown(&bar.slots, bar.shown, i, slot)
        else {
            return i;
        };
        let before = taskslide::row(bar);
        let moved = anchored(bar, &anchors);
        if order.iter().enumerate().any(|(n, &k)| n != k) {
            self.reorder_pins(&order);
        }
        self.anchor_units(moved);
        self.redraw_taskbars();
        // A pin's index is its place in the old order; name it by the new one.
        let Some(key) = crate::taskbar::pin_renamed(key, &order) else {
            return i;
        };
        self.slide_row_moved(tree, &before, &order, key);
        self.bar(tree)
            .and_then(|b| crate::taskbar::find_task(&b.slots, &key))
            .unwrap_or(i)
    }

    /// Puts the Quick Launch items in `order` (old indices in new order).
    fn reorder_pins(&mut self, order: &[usize]) {
        let mut old: Vec<Option<QuickItem>> = std::mem::take(&mut self.quicklaunch)
            .into_iter()
            .map(Some)
            .collect();
        self.quicklaunch = order.iter().filter_map(|&k| old[k].take()).collect();
        self.bar_shared.quick_moved = true;
        self.pins_reordered(order);
    }

    fn row_places(&self) -> super::RowPlaces {
        super::RowPlaces {
            pins: self.quicklaunch.iter().map(|q| q.file.clone()).collect(),
            windows: (self.windows.iter())
                .map(|w| (w.id, w.anchor, w.seq, w.restored_rank))
                .collect(),
            dialogs: (self.dialogs.views.iter())
                .map(|v| (v.id, v.anchor, v.seq))
                .collect(),
        }
    }

    /// Puts back the places `p` recorded, as a held button `key` on bar `tree` drops: the pins'
    /// order, with any pinned since after them, and each window's and dialog's place. A window or
    /// dialog that opened since comes after them. Returns `key` named by the pins' new order.
    fn put_row_places(
        &mut self,
        tree: TreeId,
        key: TaskKey<WindowId>,
        p: super::RowPlaces,
    ) -> TaskKey<WindowId> {
        let before = self.bar(tree).map(taskslide::row).unwrap_or_default();
        let mut taken = vec![false; self.quicklaunch.len()];
        let mut order: Vec<usize> = (p.pins.iter())
            .filter_map(|f| {
                let k = (0..taken.len()).find(|&k| !taken[k] && self.quicklaunch[k].file == *f)?;
                taken[k] = true;
                Some(k)
            })
            .collect();
        order.extend((0..taken.len()).filter(|&k| !taken[k]));
        if order.iter().enumerate().any(|(n, &k)| n != k) {
            self.reorder_pins(&order);
        }
        let mut fresh = Vec::new();
        for win in &mut self.windows {
            match p.windows.iter().find(|e| e.0 == win.id) {
                Some(&(_, anchor, seq, rank)) => {
                    (win.anchor, win.seq, win.restored_rank) = (anchor, seq, rank);
                }
                None => fresh.push((win.seq, Some(win.id), None)),
            }
        }
        for v in &mut self.dialogs.views {
            match p.dialogs.iter().find(|e| e.0 == v.id) {
                Some(&(_, anchor, seq)) => (v.anchor, v.seq) = (anchor, seq),
                None => fresh.push((v.seq, None, Some(v.id))),
            }
        }
        fresh.sort_by_key(|&(seq, _, _)| seq);
        for (_, w, dialog) in fresh {
            let seq = crate::taskbar::next_seq();
            if let Some(win) = w.and_then(|w| self.win_mut(w)) {
                win.seq = seq;
            }
            if let Some(v) =
                dialog.and_then(|id| self.dialogs.views.iter_mut().find(|v| v.id == id))
            {
                v.seq = seq;
            }
        }
        crate::session::rerank(self);
        self.redraw_taskbars();
        let key = crate::taskbar::pin_renamed(key, &order).unwrap_or(key);
        self.slide_row_moved(tree, &before, &order, key);
        key
    }

    /// Where `n` launchers dropped into `gap` on bar `tree`'s task row go: the Quick Launch slot,
    /// and the row's unpinned buttons with the places that keep them on their side of the drop.
    pub(crate) fn row_insert(&self, tree: TreeId, gap: usize, n: usize) -> (usize, Vec<Anchored>) {
        let Some(bar) = self.bar(tree) else {
            return (self.quicklaunch.len(), Vec::new());
        };
        let (slot, anchors) = crate::taskbar::insert_shown(&bar.slots, bar.shown, gap, n);
        (slot, anchored(bar, &anchors))
    }

    /// Give the windows and dialogs of each of `units` its anchor, and fresh seqs in row order so a
    /// run keeps its order. The callers redraw the bars afterwards.
    pub(crate) fn anchor_units(&mut self, units: Vec<Anchored>) {
        let live = self.task_windows();
        for (wins, dialog, anchor) in units {
            let seq = crate::taskbar::next_seq();
            // Each window its own seq, in row order, so a run keeps its order.
            for (n, w) in wins.into_iter().filter(|w| live.contains(w)).enumerate() {
                let seq = if n == 0 {
                    seq
                } else {
                    crate::taskbar::next_seq()
                };
                if let Some(win) = self.win_mut(w) {
                    win.anchor = anchor;
                    win.seq = seq;
                    win.restored_rank = None;
                }
            }
            if let Some(v) =
                dialog.and_then(|id| self.dialogs.views.iter_mut().find(|v| v.id == id))
            {
                v.anchor = anchor;
                v.seq = seq;
            }
        }
    }

    fn pins_reordered(&mut self, order: &[usize]) {
        for b in &mut self.bars {
            crate::taskbar::pins_renamed(
                &mut b.task_hot,
                &mut b.task_float,
                &mut b.task_slides,
                order,
            );
        }
        self.task_preview.pins_reordered(order);
        if let Interaction::TaskPress { key, .. } = &mut self.interaction
            && let Some(k) = crate::taskbar::pin_renamed(*key, order)
        {
            *key = k;
        }
    }

    /// The bar and pager number under the pointer that button `key` of bar `tree`, held, would
    /// drop its windows on; None off every pager or where something covers it, over the current
    /// desktop's number or for a button without windows.
    fn pager_drop(&self, tree: TreeId, key: TaskKey<WindowId>) -> Option<(TreeId, usize)> {
        let b = self.bar(tree)?;
        let i = crate::taskbar::find_task(&b.slots, &key)?;
        if b.slots[i].windows.is_empty() {
            return None;
        }
        match self.scene_hit(self.pointer_location()) {
            Hit::Taskbar {
                bar,
                hit: TaskbarHit::Pager(n),
            } if n != self.desktops.current => Some((bar, n)),
            _ => None,
        }
    }

    /// Lights `drop`'s pager number as a drop target and unlights any other; whether one changed.
    fn light_pager_drop(&mut self, drop: Option<(TreeId, usize)>) -> bool {
        let mut changed = Vec::new();
        for b in &mut self.bars {
            let want = drop.filter(|&(on, _)| on == b.tree).map(|(_, n)| n);
            if std::mem::replace(&mut b.pager_drop, want) != want {
                changed.push(b.tree);
            }
        }
        for &t in &changed {
            self.redraw_taskbar(t);
        }
        !changed.is_empty()
    }

    /// Unlights the pager number a held task button was over, and returns it.
    fn end_pager_drop(&mut self) -> Option<usize> {
        let n = self.bars.iter().find_map(|b| b.pager_drop);
        self.light_pager_drop(None);
        n
    }

    /// Moves the windows of task button `key` on bar `tree` to desktop `n`.
    fn drop_task_on_desktop(&mut self, tree: TreeId, key: TaskKey<WindowId>, n: usize) {
        let Some(windows) = self.bar(tree).and_then(|b| {
            let i = crate::taskbar::find_task(&b.slots, &key)?;
            Some(b.slots[i].windows.clone())
        }) else {
            return;
        };
        self.move_seen_to_desktop(&windows, n);
    }

    /// The callers redraw the bars afterwards.
    pub fn end_task_press_for(&mut self, w: WindowId) {
        let Interaction::TaskPress {
            key: TaskKey::Window(x),
            dragging,
            ..
        } = self.interaction
        else {
            return;
        };
        if x != w {
            return;
        }
        self.interaction = Interaction::Idle;
        for b in &mut self.bars {
            b.pager_drop = None;
        }
        if dragging {
            for b in &mut self.bars {
                taskslide::forget(b, TaskKey::Window(w));
            }
            self.quick_store_order();
        }
    }

    fn quick_move(&mut self, from: usize, slot: usize) {
        if crate::taskbar::move_button(&mut self.quicklaunch, from, slot) {
            self.bar_shared.quick_moved = true;
            self.quick_store_order();
            self.redraw_taskbars();
        }
    }

    /// The folder read again after it changed (`startread::reread_quick`): take the buttons and
    /// the order file as they are now, keeping a move of our own not yet written. The folder is
    /// read from here on, so the order's saves open.
    pub fn quick_reread(&mut self, reread: crate::quicklaunch::Reread) {
        if reread.unkeyed() {
            crate::startread::quick_unkeyed(self);
        }
        let items = reread.buttons(&self.quicklaunch, self.bar_shared.quick_moved);
        self.quick_read = true;
        if items == self.quicklaunch {
            return;
        }
        // The held index may name another button now: let go, dropping nothing.
        if matches!(self.interaction, Interaction::QuickPress { .. }) {
            self.cancel_interaction();
        }
        self.quicklaunch = items;
        self.redraw_taskbars();
    }

    /// Write the Quick Launch order to the folder's order file after a
    /// move of ours, on the state writer's thread since it fsyncs; the
    /// order file is otherwise left to whoever wrote it last.
    pub fn quick_store_order(&mut self) {
        // The order is built from the buttons, which are owed until the folder is read.
        if !std::mem::take(&mut self.bar_shared.quick_moved) || !self.quick_read {
            return;
        }
        let Some(dir) = reprisefs::quicklaunch::dir() else {
            return;
        };
        let order: Vec<String> = self.quicklaunch.iter().map(|q| q.file.clone()).collect();
        crate::state::run_in_order(move || {
            if let Err(e) = reprisefs::quicklaunch::write_order(&dir, &order) {
                log::warn!("quicklaunch: could not write the order: {e}");
            }
        });
    }

    pub fn quick_order_changed(&mut self) {
        self.bar_shared.quick_moved = true;
        self.quick_store_order();
    }

    fn quick_ghost_start(&mut self, output: &Output, index: usize) {
        self.quick_ghost_end();
        let scale = self.draw_scale_at(Some(output)).max(1);
        let theme = self.config.theme.scaled(scale);
        let icon_px = theme.icon_size();
        let Some(item) = self.quicklaunch.get(index) else {
            return;
        };
        let mut canvas = quick_icon(&mut self.icons, item.entry.icon.as_deref(), icon_px)
            .map_or_else(
                || reprisekit::icon::chrome_fallback(&theme, icon_px),
                Arc::unwrap_or_clone,
            );
        canvas.fade(1, 2);
        let buffer = self.scene.buffer_create(self.layers.overlay);
        self.scene.set_input(buffer, Input::Passthrough);
        upload_scaled(&mut self.scene, buffer, &canvas, scale);
        self.bar_shared.quick_ghost = Some(buffer);
    }

    fn quick_ghost_end(&mut self) {
        if let Some(b) = self.bar_shared.quick_ghost.take() {
            self.destroy_redrawn(b);
        }
    }

    pub fn task_button_click(&mut self, tree: TreeId, i: usize, list_was_open: bool) {
        if let Some(id) = self.task_button_dialog(tree, i) {
            self.focus_dialog(id);
            return;
        }
        let Some(wins) = self
            .bar(tree)
            .and_then(|b| b.slots.get(i).map(|s| s.windows.clone()))
        else {
            return;
        };
        match wins.as_slice() {
            [] => self.task_button_launch(tree, i),
            [w] => {
                let w = *w;
                let Some(win) = self.win(w) else { return };
                if win.minimized || win.shaded {
                    self.bring_up(w);
                } else if self.active_task_window() == Some(w) {
                    self.set_minimized(w, true);
                } else {
                    self.pick_window(w);
                }
            }
            _ if !self.config.taskbar.pinned => {
                if !list_was_open {
                    self.open_window_list(tree, i);
                }
            }
            wins => self.cycle_group(wins),
        }
    }

    /// `taskbar-item-N`: task button `i` of the bar on the pointer's output, as a left click,
    /// except that a group cycles its windows rather than listing them.
    pub fn task_item_key(&mut self, i: usize) {
        let p = self.pointer_location();
        let Some(output) = self.output_at(p.x, p.y) else {
            return;
        };
        let Some(bar) = self.bar_for(&output) else {
            return;
        };
        let tree = bar.tree;
        match bar.slots.get(i) {
            Some(s) if s.windows.len() > 1 && s.dialog.is_none() => {
                let wins = s.windows.clone();
                self.cycle_group(&wins);
            }
            Some(_) => self.task_button_click(tree, i, false),
            None => {}
        }
    }

    /// Bring up the window of group `wins` a click picks (`taskbar::group_click_pick`).
    pub(crate) fn cycle_group(&mut self, wins: &[WindowId]) {
        let live = self.task_windows();
        let wins: Vec<WindowId> = wins.iter().copied().filter(|w| live.contains(w)).collect();
        let active = self.active_task_window();
        if let Some(w) = crate::taskbar::group_click_pick(&wins, &self.focus_order, active) {
            self.bring_up(w);
        }
    }

    /// Show `w` from its task button: restored if minimized, rolled down if rolled up, focused.
    /// Picked with the bar's keys, which took the keyboard from `w` itself, they go on to its
    /// newest box, as [`State::pick_window`] leads from a box back to `w`.
    pub(crate) fn bring_up(&mut self, w: WindowId) {
        self.set_shaded(w, false);
        let on = self.newest_box(w).filter(|_| self.bar_returns_to(w));
        match on {
            Some(d) => self.focus_window(d),
            None => self.pick_window(w),
        }
    }

    fn task_button_launch(&mut self, tree: TreeId, i: usize) {
        if let Some(k) = self
            .bar(tree)
            .and_then(|b| b.slots.get(i).and_then(|s| s.pin))
        {
            self.run_quick(k);
        }
    }

    pub fn run_quick(&mut self, k: usize) {
        let Some(item) = self.quicklaunch.get(k).cloned() else {
            return;
        };
        let run = move |state: &mut State| state.run_action(&item.entry.action, 0);
        match item.app {
            Some(app) => self.start_pin(app, crate::dialog::Pin::Button(item.file), run),
            None => run(self),
        }
    }

    /// Starts the program of `pin`, a copy of the entry `app`, by `start`; one that is gone gets
    /// [`Dialog::ask_remove_pin`](crate::dialog::Dialog::ask_remove_pin), and a Start menu entry of
    /// one uninstalled under Wine is asked about together with those left beside it
    /// ([`reprisefs::wine::leftovers`]). Off the loop, as it stats the program; with no thread to be
    /// had it starts unchecked.
    pub(crate) fn start_pin(
        &mut self,
        app: reprisefs::apps::AppEntry,
        pin: crate::dialog::Pin,
        start: impl FnOnce(&mut State) + Send + 'static,
    ) {
        if !self.fsjobs.has_start_thread() {
            return start(self);
        }
        use crate::dialog::{Dialog, Pin};
        let beside = match &pin {
            Pin::Entry(_) => self.wine_entries_beside(&app.id),
            _ => Vec::new(),
        };
        let start = std::sync::Arc::new(std::sync::Mutex::new(Some(start)));
        let take = |start: &std::sync::Mutex<Option<_>>| reprisebus::mutex::lock(start).take();
        let checked = start.clone();
        let work = move || -> crate::fsjobs::OnLoop {
            if reprisefs::wine::lacks_shortcut(&app) {
                let left = reprisefs::wine::leftovers(&app, beside);
                let pin = match pin {
                    Pin::Entry(file) if left.len() > 1 && left.iter().any(|l| l.file == file) => {
                        Pin::Leftovers(left)
                    }
                    pin => pin,
                };
                return Box::new(move |state: &mut State| {
                    state.open_dialog(Dialog::ask_remove_uninstalled(&app.name, pin))
                });
            }
            let gone = reprisefs::apps::gone(&app);
            Box::new(move |state: &mut State| match gone {
                Some(gone) => {
                    state.open_dialog(Dialog::ask_remove_pin(&app.name, &gone, pin));
                }
                None => {
                    if let Some(start) = take(&checked) {
                        start(state);
                    }
                }
            })
        };
        if !self.spawn_start_job(work, Box::new(|| true))
            && let Some(start) = take(&start)
        {
            start(self);
        }
    }

    pub fn forget_task_window(&mut self, w: WindowId) {
        for bar in &mut self.bars {
            if bar.task_hot == Some(TaskKey::Window(w)) {
                bar.task_hot = None;
            }
            taskslide::forget(bar, TaskKey::Window(w));
        }
    }

    pub fn taskbar_scene_hit(&self, tree: TreeId, x: f64, y: f64) -> Hit {
        let hit = self
            .bar(tree)
            .map_or(TaskbarHit::Nothing, |b| self.bar_hit(b, x, y));
        Hit::Taskbar { bar: tree, hit }
    }
}
