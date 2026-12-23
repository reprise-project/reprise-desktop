//! What a picked menu row does.

use crate::{
    compositor::State,
    startmenu::MenuItem,
    taskbar::{QuickCommand, TaskbarCommand},
    window::WindowId,
};

use super::*;

/// What the taskbar menu's Task Manager row and the task-manager bind start without a `task_manager` key.
const TASK_MANAGER: &str = "reprise-taskmgr";

/// Pin and Unpin's file work and the Quick Launch scans after it, run one at a time in the order
/// asked, so a scan never lands after a newer one.
pub(super) static QUICK_JOBS: std::sync::LazyLock<reprisexdg::worker::Worker> =
    std::sync::LazyLock::new(|| reprisexdg::worker::Worker::new("quick-launch"));

impl State {
    pub fn menu_activate(&mut self, depth: usize, idx: usize) {
        if self.is_tray_menu(depth) {
            crate::tray::menu_activate(self, depth, idx);
            return;
        }
        // A click on a row whose submenu is already open keeps it, and the keys go to it.
        if self.row_opens_submenu(depth, idx) {
            if self.submenu_open_for(depth, idx) {
                self.close_menus_above(depth + 1);
            } else {
                self.open_submenu(depth, idx);
            }
            return;
        }
        let Some((pick, enabled)) = self.menus.get(depth).map(|m| {
            let enabled = matches!(
                m.items.get(idx),
                Some(MenuItem::Entry { enabled: true, .. })
            );
            (m.kind.pick(idx), enabled)
        }) else {
            return;
        };
        if !enabled {
            crate::tooltip::explain_greyed(self, depth, idx);
            return;
        }
        // The field the menu edits stays open under it.
        if let MenuPick::Edit { editor, command } = pick {
            self.close_menu();
            self.edit_menu_pick(editor, command);
            return;
        }
        // A row that opens nothing leaves the menus under its menu open: the recent files without
        // the removed one, the program list a program was pinned from.
        if depth > 0
            && let MenuPick::StartPanel(row) = &pick
            && row.opens_nothing()
        {
            let row = row.clone();
            self.close_menus_above(depth - 1);
            self.start_row(row);
            return;
        }
        if pick_closes_start_panel(&pick) {
            self.close_start_panel();
        }
        // A menu open with the launcher is one of its rows'.
        self.close_launcher();
        self.close_menu();
        match pick {
            MenuPick::Nothing => {}
            MenuPick::Run(a) => self.run_action(&a, 0),
            MenuPick::App(a) => self.launch_app(&a),
            MenuPick::Document(d) => {
                // Documents lists the document folders, then recent files.
                if self.recent.is_document_dir(&d) {
                    self.spawn_argv_activated(&reprisefs::apps::open_folder_argv(&d));
                } else {
                    self.open_recent_with(None, &d);
                }
            }
            MenuPick::ClearRecent => self.clear_recent(),
            MenuPick::Window { window, row } => self.window_menu_action(window, row),
            MenuPick::Taskbar(cmd) => self.taskbar_command(cmd),
            MenuPick::Quick { file, command } => match command {
                QuickCommand::Open => {
                    if let Some(k) = self.quicklaunch.iter().position(|q| q.file == file) {
                        self.run_quick(k);
                    }
                }
                QuickCommand::Delete => self.quick_remove(&file),
            },
            MenuPick::Desktop { command, target } => self.desktop_command(command, target),
            MenuPick::File {
                command,
                path,
                facts,
            } => self.file_command(command, path, &facts),
            MenuPick::WindowList { windows, row } => self.window_list_activate(&windows, row),
            MenuPick::Jump { row, target } => self.jump_activate(row, &target),
            MenuPick::NotifyAction { id, key } => {
                crate::notifyview::invoke(self, id, &key);
                crate::notifycenter::close(self);
            }
            MenuPick::NotifyProgram { key, row } => {
                crate::notifycenter::pick_program(self, &key, row)
            }
            MenuPick::Layout(row) => self.pick_layout_row(row),
            MenuPick::NightLight(row) => crate::nightlight::pick(self, row),
            MenuPick::Sharing(sharer) => crate::sharingmenu::pick(self, sharer),
            MenuPick::GreeterPower(a) => crate::greeterview::power(self, a),
            MenuPick::LockPower(p) => crate::lockpower::pick(self, p),
            MenuPick::SecurityPower(p) => crate::securityview::power_pick(self, p),
            MenuPick::RestartInto(t) => crate::restartinto::pick(self, t),
            MenuPick::Dnd(row) => crate::notifydnd::pick(self, row),
            MenuPick::StartPanel(row) => self.start_row(row),
            MenuPick::QuickOverflow(file) => {
                if let Some(k) = self.quicklaunch.iter().position(|q| q.file == file) {
                    self.run_quick(k);
                }
            }
            MenuPick::Edit { .. } => {}
            MenuPick::TaskOverflow { bar, key } => {
                let button =
                    (self.bar(bar)).and_then(|b| crate::taskbar::find_task(&b.slots, &key));
                if let Some(button) = button {
                    self.task_button_click(bar, button, false);
                }
            }
        }
    }

    /// The `task_manager` command, else Reprise's Task Manager.
    pub fn start_task_manager(&mut self) {
        let cmd = (self.config.task_manager.clone()).unwrap_or_else(|| TASK_MANAGER.into());
        self.spawn_activated(&cmd);
    }

    fn taskbar_command(&mut self, cmd: TaskbarCommand) {
        use TaskbarCommand as Tc;
        match cmd {
            Tc::Cascade | Tc::TileHorizontal | Tc::TileVertical => self.arrange_windows(cmd),
            Tc::UndoArrange => self.undo_arrange(),
            Tc::ShowDesktop => self.toggle_show_desktop(),
            Tc::Toolbars => {}
            Tc::TaskManager => self.start_task_manager(),
            Tc::Properties => {
                self.spawn_argv_activated(&["reprise-settings", "--page", "taskbar"]);
            }
            Tc::OpenPrograms | Tc::ExplorePrograms => self.open_programs_folder(),
            Tc::StartProperties => {
                let page = repriseconf::pages::Page::StartMenu.slug();
                self.spawn_argv_activated(&["reprise-settings", "--page", &page]);
            }
            Tc::QuickLaunch => self.toggle_quick_shown(),
            Tc::LockTaskbar => self.toggle_taskbar_lock(),
            Tc::RenameDesktop(n) => {
                let d =
                    crate::dialog::Dialog::rename_desktop(n, self.config.workspace_names.get(n));
                self.open_dialog(d);
            }
        }
    }

    /// Explorer on the user's applications folder, made first when it is missing.
    fn open_programs_folder(&mut self) {
        let Some(dir) = reprisexdg::data_home().map(|d| d.join("applications")) else {
            return;
        };
        if let Err(e) = std::fs::create_dir_all(&dir) {
            log::warn!("{}: {e}", dir.display());
            return;
        }
        self.spawn_argv_activated(&reprisefs::apps::open_folder_argv(&dir));
    }

    fn arrange_windows(&mut self, cmd: TaskbarCommand) {
        use TaskbarCommand as Tc;
        let p = self.pointer_location();
        let out = self.output_at(p.x, p.y);
        let usable = self.usable_area(out.as_ref());
        let mut wins: Vec<WindowId> = self
            .task_windows()
            .into_iter()
            .filter(|&w| self.win(w).is_some_and(|x| !x.hidden()) && self.fit_output(w) == out)
            .collect();
        wins.sort_by_key(|w| self.focus_order.iter().position(|f| f == w));
        let undo = match cmd {
            Tc::Cascade => crate::arrange::Undo::Cascade,
            _ => crate::arrange::Undo::Tile,
        };
        let rects = match cmd {
            Tc::Cascade => {
                crate::arrange::cascade(wins.len(), usable, self.config.theme.metrics.cascade_step)
            }
            Tc::TileHorizontal => crate::arrange::tile_horizontal(wins.len(), usable),
            Tc::TileVertical => crate::arrange::tile_vertical(wins.len(), usable),
            _ => return,
        };
        let before: Vec<_> = (wins.iter())
            .filter_map(|&w| Some((w, self.win(w).map(Before::of)?, self.kept_entry(w))))
            .collect();
        let groups = self.wm.snap.take_out(&wins);
        for &w in &wins {
            if let Some(x) = self.win_mut(w) {
                x.snapped = None;
                x.zone = None;
            }
        }
        self.sync_tiled();
        let mut windows = Vec::new();
        for ((w, before, kept), r) in before.into_iter().zip(&rects) {
            if let Some(x) = self.win_mut(w).filter(|x| x.maximized) {
                // One size ask, the slot's: a client picking its own size would answer the
                // unmaximize with its maximized one first. Undo writes `own_size` back.
                x.own_size = false;
                self.set_maximized(w, false);
            }
            let Some(chrome) = self.win(w).map(|x| x.chrome()) else {
                continue;
            };
            let (cw, ch) = reprisekit::classic::frame::FrameGeometry::client_size_for_total(
                &self.config.theme.metrics,
                r.width,
                r.height,
                false,
                chrome,
            );
            self.place_for_arrange(w, *r, (cw, ch), None);
            if let Some(x) = self.win_mut(w) {
                let put = (x.x, x.y);
                x.arranged = Some((put, kept));
                windows.push(Placed { id: w, put, before });
            }
        }
        self.arranged = (!windows.is_empty()).then(|| Arranged {
            undo,
            output: out.as_ref().map(|o| o.name()),
            desktop: self.desktops.current,
            windows,
            groups,
        });
        for &w in &wins {
            self.queue_family(w);
            if let Some(tree) = self.win(w).map(|x| x.tree) {
                self.scene.raise_to_top(tree);
            }
            self.raise_children(w);
        }
        if let Some(&top) = wins.last() {
            self.focus_family(top);
        }
    }

    /// The taskbar menu's Undo row on the bar of `output`: the last Cascade or Tile, when it
    /// happened there on the desktop shown and [`State::arrange_held`].
    pub fn arrange_undo(&mut self, output: Option<&str>) -> Option<crate::arrange::Undo> {
        let a = self.arranged.as_ref()?;
        let here = a.output.as_deref() == output && a.desktop == self.desktops.current;
        let undo = a.undo;
        (here && self.arrange_held()).then_some(undo)
    }

    /// Whether each window the last Cascade or Tile placed is still mapped, unmaximized, on its
    /// desktop and where it put it.
    fn arrange_holds(&self) -> bool {
        self.arranged.as_ref().is_some_and(|a| {
            (a.windows.iter()).all(|p| {
                let there = self.desktop_of(p.id).is_none_or(|d| d == a.desktop);
                self.win(p.id).is_some_and(|x| {
                    there && x.mapped && !x.maximized && !x.fullscreen && (x.x, x.y) == p.put
                })
            })
        })
    }

    /// [`State::arrange_holds`]; the record goes when it does not.
    fn arrange_held(&mut self) -> bool {
        let held = self.arrange_holds();
        if !held {
            self.arranged = None;
        }
        held
    }

    /// Whether `w` stands at `at`, where the last Cascade or Tile put it, and that arrange still
    /// holds.
    pub(crate) fn arranged_at(&self, w: WindowId, at: (i32, i32)) -> bool {
        (self.arranged.as_ref()).is_some_and(|a| a.windows.iter().any(|p| p.id == w && p.put == at))
            && self.arrange_holds()
    }

    /// Reprise asks `w` for another size: a window the last Cascade or Tile placed ends its Undo.
    pub(crate) fn arrange_sized(&mut self, w: WindowId) {
        if (self.arranged.as_ref()).is_some_and(|a| a.windows.iter().any(|p| p.id == w)) {
            self.arranged = None;
        }
    }

    /// `w` put at `frame` and asked for `client` by Cascade, Tile or their Undo, a place the user
    /// gave it. An anchor left from a drag-resize would move it off `frame` later, and without a
    /// way its commit would place the old size at the new spot. The way holds the size sent, so a
    /// frame a minimum makes larger than `frame` keeps its overhang.
    fn place_for_arrange(
        &mut self,
        w: WindowId,
        frame: Rect,
        client: (i32, i32),
        most: Option<(i32, i32)>,
    ) {
        self.cancel_interaction_for(w);
        if let Some(x) = self.win_mut(w) {
            x.resize_anchor = None;
        }
        self.move_to(w, frame.x, frame.y);
        let sent = self.request_size_within(w, client, most);
        let (dw, dh) = (sent.0 - client.0, sent.1 - client.1);
        let frame = Rect::new(frame.x, frame.y, frame.width + dw, frame.height + dh);
        self.way_at(w, frame, sent);
    }

    /// Each window the last Cascade or Tile placed back as it stood: frame, size, maximized and
    /// its snap group and zone.
    fn undo_arrange(&mut self) {
        if !self.arrange_held() {
            return;
        }
        let Some(a) = self.arranged.take() else {
            return;
        };
        let ws: Vec<WindowId> = a.windows.iter().map(|p| p.id).collect();
        for Placed {
            id: w, before: b, ..
        } in a.windows
        {
            if b.maximized {
                self.set_maximized(w, true);
            } else if let Some(x) = self.win(w) {
                let (chrome, f) = (x.chrome(), x.unshaded_frame());
                let (dw, dh) = (f.width - x.client_w, f.height - x.client_h);
                let frame = Rect::new(b.at.0, b.at.1, b.client.0 + dw, b.client.1 + dh);
                // The bounds a placing pass sends: a minimum declared under larger ones stops there.
                let out = self.output_at(f64::from(b.at.0) + 1.0, f64::from(b.at.1) + 1.0);
                let work = self.usable_area(out.as_ref());
                let most = (work.width > 0 && work.height > 0)
                    .then(|| crate::window::area_client(&self.config.theme.metrics, work, chrome));
                self.place_for_arrange(w, frame, b.client, most);
            }
            if let Some(x) = self.win_mut(w) {
                x.saved = b.saved;
                x.own_size = b.own_size;
                x.way = b.way.or(x.way.take());
                x.restore_ways = b.restore_ways;
                x.snapped = b.snapped;
                x.zone = b.zone;
                x.arranged = b.arranged;
            }
        }
        self.wm.snap.put_back(a.groups, &ws);
        self.sync_tiled();
    }

    /// Show Desktop: with any task window shown, minimise them all; with none, restore the ones
    /// this desktop's last press minimized (every minimized one when it has no record), where
    /// they stood. The keyboard goes back to the window that had it, else to the last focused
    /// one on the pointer's output. A Show desktop strip's peek ends with the windows it hid
    /// already gone, so they minimize at once.
    pub fn toggle_show_desktop(&mut self) {
        self.after_peek(Self::toggle_desktop_shown);
    }

    /// The `minimize-all` bind: Show Desktop's minimizing press, whether or not any window is
    /// already down.
    pub fn minimize_all(&mut self) {
        self.after_peek(|s| {
            crate::peek::leave(s);
            s.show_desktop_now();
        });
    }

    /// The `restore-minimized` bind: Show Desktop's restoring press, limited to the windows this
    /// desktop's last press or Minimize all took down.
    pub fn restore_minimized(&mut self) {
        self.after_peek(|s| {
            crate::peek::leave(s);
            s.restore_desktop(false);
        });
    }

    fn toggle_desktop_shown(&mut self) {
        crate::peek::leave(self);
        let items = self.task_windows();
        if (items.iter()).any(|&w| self.win(w).is_some_and(|x| !x.hidden())) {
            self.show_desktop_now();
            return;
        }
        self.restore_desktop(true);
    }

    /// Restores the task windows this desktop's record holds, where they stood, and gives the
    /// keyboard back; with no record, every minimized one when `all`, else none.
    fn restore_desktop(&mut self, all: bool) {
        let minimized: Vec<WindowId> = (self.task_windows().into_iter())
            .filter(|&w| self.win(w).is_some_and(|x| x.minimized))
            .collect();
        let shown = self.shown_desktops.take(self.desktops.current);
        let restore: Vec<WindowId> = match &shown {
            Some(s) => (minimized.into_iter())
                .filter(|w| s.minimized.contains(w))
                .collect(),
            None if all => minimized,
            None => Vec::new(),
        };
        if restore.is_empty() {
            return;
        }
        // With nobody focused, a restore takes neither the keyboard nor a new place in the stack.
        // The desktop lets go of the keyboard too, or each window would go to the bottom; it takes
        // it back when no window here does.
        let held = self.desktop_holds();
        self.unfocus();
        self.desktop_pressed = false;
        self.bulk_minimize(&restore, |s| {
            for &w in &restore {
                s.restore_unfocused(w);
            }
        });
        let p = self.pointer_location();
        let here = self.output_at(p.x, p.y);
        let focus = shown.and_then(|s| s.focus);
        let next = (focus.filter(|&w| self.shown_here(w))).or_else(|| {
            (self.focus_order.iter().rev().copied())
                .find(|&w| self.falls_to(w) && self.window_output(w) == here.as_ref())
        });
        match next {
            Some(w) => self.focus_window(w),
            None => {
                self.desktop_pressed = held;
                self.focus_top();
            }
        }
    }

    /// Minimizes every shown task window, recording them and the focused one for the restore.
    /// With the keyboard let go first, no window takes it on the way down, so stacking and focus
    /// order stay.
    pub(crate) fn show_desktop_now(&mut self) {
        let shown: Vec<WindowId> = (self.task_windows().into_iter())
            .filter(|&w| self.win(w).is_some_and(|x| !x.hidden()))
            .collect();
        if shown.is_empty() {
            return;
        }
        let focus = self.focused;
        self.unfocus();
        self.bulk_minimize(&shown, |s| {
            for &w in &shown {
                s.set_minimized(w, true);
            }
        });
        self.focus_top();
        let minimized = (shown.into_iter())
            .filter(|&w| self.win(w).is_some_and(|x| x.minimized))
            .collect();
        self.shown_desktops.put(ShownDesktop {
            desktop: self.desktops.current,
            focus,
            minimized,
        });
    }

    /// Shows `scan`, a file job's scan of the Quick Launch folder, in the buttons' order.
    pub(crate) fn quick_scanned(&mut self, scan: crate::quicklaunch::Scan) {
        if scan.unkeyed {
            crate::startread::quick_unkeyed(self);
        }
        let mut items = scan.items;
        let order: Vec<String> = self.quicklaunch.iter().map(|q| q.file.clone()).collect();
        reprisefs::quicklaunch::apply_order(&mut items, &order, |q| &q.file);
        self.quicklaunch = items;
        self.redraw_taskbars();
    }

    /// Adds Quick Launch buttons for `srcs` from `slot` on (the end without one), once a file job
    /// has read each (a dragged `.desktop` file, or whether it is a folder) and written its
    /// button's file. Once one lands, the task row's unpinned buttons take their `anchored` places.
    pub(crate) fn quick_add(
        &mut self,
        srcs: Vec<std::path::PathBuf>,
        slot: Option<usize>,
        anchored: Vec<crate::taskbarview::Anchored>,
    ) {
        let Some(dir) = reprisefs::quicklaunch::dir() else {
            return;
        };
        let terminal = self.config.terminal.clone();
        self.spawn_quick_job(move || {
            let files: Vec<Option<String>> = srcs
                .iter()
                .map(|src| crate::quicklaunch::add(&dir, src))
                .collect();
            let items = crate::quicklaunch::scan(&dir, &terminal);
            Box::new(move |state: &mut State| state.quick_added(items, &files, slot, anchored))
        });
    }

    fn quick_added(
        &mut self,
        items: crate::quicklaunch::Scan,
        files: &[Option<String>],
        slot: Option<usize>,
        anchored: Vec<crate::taskbarview::Anchored>,
    ) {
        if files.iter().any(Option::is_some) {
            self.anchor_units(anchored);
        }
        self.quick_scanned(items);
        for (n, file) in files.iter().enumerate() {
            let Some(file) = file else {
                continue;
            };
            let len = self.quicklaunch.len();
            if let Some(from) = self.quicklaunch.iter().position(|q| q.file == *file) {
                let to = slot.map_or(len, |s| s + n);
                crate::taskbar::move_button(&mut self.quicklaunch, from, to);
                self.quick_order_changed();
            }
        }
        self.redraw_taskbars();
    }

    pub(crate) fn quick_remove(&mut self, file: &str) {
        let Some(dir) = reprisefs::quicklaunch::dir() else {
            return;
        };
        if !self.quicklaunch.iter().any(|q| q.file == file) {
            return;
        }
        let (file, terminal) = (file.to_string(), self.config.terminal.clone());
        self.spawn_quick_job(move || {
            crate::quicklaunch::remove(&dir, &file);
            let items = crate::quicklaunch::scan(&dir, &terminal);
            Box::new(move |state: &mut State| state.quick_scanned(items))
        });
    }

    /// Runs `work` on [`QUICK_JOBS`] and what it returns on the loop; inline without the file
    /// jobs' channel.
    fn spawn_quick_job(&mut self, work: impl FnOnce() -> crate::fsjobs::OnLoop + Send + 'static) {
        let Some(tx) = self.fsjobs.sender() else {
            return work()(self);
        };
        drop(QUICK_JOBS.send(move || drop(tx.send(work()))));
    }
}

/// The windows the last Cascade or Tile placed on `output` and `desktop`, and the snap groups
/// they left, for the taskbar menu's Undo row (`State::arrange_undo`).
pub struct Arranged {
    undo: crate::arrange::Undo,
    output: Option<String>,
    desktop: usize,
    windows: Vec<Placed>,
    groups: crate::snapview::LeftGroups,
}

/// A window an arrange placed at `put`, and how it stood before.
struct Placed {
    id: WindowId,
    put: (i32, i32),
    before: Before,
}

/// The window state an arrange changes, as Undo writes it back.
struct Before {
    at: (i32, i32),
    /// A pending ask's size over the committed one; for X11, the last configure.
    client: (i32, i32),
    maximized: bool,
    saved: Option<Rect>,
    own_size: bool,
    way: Option<crate::window::way::Way>,
    restore_ways: [Option<crate::window::way::Way>; crate::window::way::RESTORES],
    snapped: Option<Rect>,
    zone: Option<crate::window::SnapZone>,
    arranged: Option<((i32, i32), Option<crate::windowrules::Remembered>)>,
}

impl Before {
    fn of(x: &crate::window::Window) -> Before {
        Before {
            at: (x.x, x.y),
            client: x.pending_size().unwrap_or((x.client_w, x.client_h)),
            maximized: x.maximized,
            saved: x.saved,
            own_size: x.own_size,
            way: x.way.clone(),
            restore_ways: x.restore_ways.clone(),
            snapped: x.snapped,
            zone: x.zone.clone(),
            arranged: x.arranged.clone(),
        }
    }
}

/// Show Desktop's and Minimize all's records, at most one per desktop: what that desktop's last
/// press minimized, for its next Show Desktop or Restore minimized windows.
#[derive(Default)]
pub struct ShownDesktops(Vec<ShownDesktop>);

/// The task windows a press on `desktop` minimized, less those restored by other means, closed
/// or moved to another desktop since, and the window that had the keyboard then.
struct ShownDesktop {
    desktop: usize,
    focus: Option<WindowId>,
    minimized: Vec<WindowId>,
}

impl ShownDesktops {
    /// Takes desktop `d`'s record.
    fn take(&mut self, d: usize) -> Option<ShownDesktop> {
        let i = self.0.iter().position(|r| r.desktop == d)?;
        Some(self.0.swap_remove(i))
    }

    /// Records a press on `r.desktop`, replacing that desktop's last.
    fn put(&mut self, r: ShownDesktop) {
        self.take(r.desktop);
        if !r.minimized.is_empty() {
            self.0.push(r);
        }
    }

    /// `w` was restored by other means, closed or moved to another desktop: it leaves every
    /// record, and a record left empty goes.
    pub fn forget(&mut self, w: WindowId) {
        for r in &mut self.0 {
            r.minimized.retain(|&m| m != w);
        }
        self.0.retain(|r| !r.minimized.is_empty());
    }

    /// Down to `count` desktops: a removed desktop's record joins the last one's, as its windows
    /// do.
    pub fn resized(&mut self, count: usize) {
        let last = count.max(1) - 1;
        let (gone, mut kept): (Vec<_>, Vec<_>) =
            (std::mem::take(&mut self.0).into_iter()).partition(|r| r.desktop > last);
        for r in gone {
            match kept.iter_mut().find(|k| k.desktop == last) {
                Some(k) => {
                    k.minimized.extend(r.minimized);
                    k.focus = k.focus.or(r.focus);
                }
                None => kept.push(ShownDesktop { desktop: last, ..r }),
            }
        }
        self.0 = kept;
    }
}

#[cfg(test)]
mod tests {
    use crate::arrange::Undo;
    use crate::harness::{Harness, TestClient, Toplevel};
    use crate::taskbar::TaskbarCommand;

    fn row(h: &mut Harness) -> Option<Undo> {
        h.state.arrange_undo(Some("TEST-1"))
    }

    fn at(h: &Harness, t: Toplevel) -> Option<(i32, i32)> {
        h.state.win(t.id).map(|x| (x.x, x.y))
    }

    /// The client size Reprise last asked `t` for.
    fn asked(h: &Harness, t: Toplevel) -> Option<(i32, i32)> {
        let x = h.state.win(t.id)?.xdg()?;
        x.with_pending_state(|s| s.size).map(|s| (s.w, s.h))
    }

    fn command(h: &mut Harness, c: &mut TestClient, cmd: TaskbarCommand) {
        h.state.taskbar_command(cmd);
        h.roundtrip(c);
    }

    fn halves(h: &mut Harness, c: &mut TestClient, o: &smithay::output::Output, ts: [Toplevel; 2]) {
        let l = crate::snap::ZoneLayout::parse("1|1").expect("a layout");
        h.state.apply_layout(o, l.clone(), false, ts[0].id, 0);
        h.state.apply_layout(o, l, false, ts[1].id, 1);
        h.roundtrip(c);
        assert!(h.state.wm.snap.shares_group(ts[0].id, ts[1].id));
    }

    #[test]
    fn undo_tile_puts_the_windows_back_with_their_size_and_maximized_state() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "test.a", 300, 200);
        let b = h.map_toplevel(&mut c, "test.b", 300, 200);
        h.roundtrip(&mut c);
        h.state.move_to(a.id, 40, 50);
        h.state.set_maximized(b.id, true);
        h.roundtrip(&mut c);
        if let Some(x) = h.state.win_mut(b.id) {
            x.own_size = true;
        }
        let saved = h.state.win(b.id).and_then(|x| x.saved);
        h.pointer_to(500.0, 400.0);
        command(&mut h, &mut c, TaskbarCommand::TileVertical);
        assert_ne!(at(&h, a), Some((40, 50)));
        assert_ne!(asked(&h, a), Some((300, 200)));
        assert!(h.state.win(b.id).is_some_and(|x| !x.maximized));
        assert_eq!(
            row(&mut h),
            Some(Undo::Tile),
            "b's commit leaves it in its slot"
        );
        command(&mut h, &mut c, TaskbarCommand::UndoArrange);
        assert_eq!(at(&h, a), Some((40, 50)));
        assert_eq!(
            asked(&h, a),
            Some((300, 200)),
            "a is asked for its old size"
        );
        let bw = h.state.win(b.id).expect("b");
        assert!(bw.maximized, "b is maximized again");
        assert_eq!(bw.saved, saved, "with its old restore frame");
        assert!(bw.own_size, "and still picks its own size");
        assert_eq!(row(&mut h), None, "the undo is spent");
        h.state.set_maximized(b.id, false);
        assert_eq!(asked(&h, b), None, "restored, b picks its size");
    }

    #[test]
    fn cascaded_windows_keep_the_keyboard_with_the_question_each_has_up() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let [(a, ask_a), (b, ask_b)] = ["test.a", "test.b"].map(|app| {
            let w = h.map_toplevel(&mut c, app, 300, 200);
            (w, h.map_dialog(&mut c, app, Some(w), "", (100, 50)))
        });
        h.pointer_to(500.0, 400.0);
        command(&mut h, &mut c, TaskbarCommand::Cascade);
        assert_eq!(h.state.focused, Some(ask_b.id), "the window on top");
        h.state.set_minimized(b.id, true);
        assert_eq!(h.state.focused, Some(ask_a.id), "the next one down");
        assert!(!h.state.win(a.id).unwrap().minimized);
    }

    #[test]
    fn a_window_closed_where_a_cascade_or_tile_put_it_keeps_its_own_frame() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "test.a", 300, 200);
        let b = h.map_toplevel(&mut c, "test.b", 300, 200);
        h.roundtrip(&mut c);
        h.state.move_to(a.id, 40, 50);
        h.state.set_maximized(b.id, true);
        h.roundtrip(&mut c);
        let kept = |h: &Harness| [a, b].map(|t| h.state.kept_entry(t.id).expect("a frame"));
        let own = kept(&h);
        assert!(own[1].maximized && !own[0].maximized);
        h.pointer_to(500.0, 400.0);
        command(&mut h, &mut c, TaskbarCommand::Cascade);
        assert_ne!(at(&h, a), Some((40, 50)));
        assert_eq!(kept(&h), own, "after Cascade");
        command(&mut h, &mut c, TaskbarCommand::TileVertical);
        assert_eq!(kept(&h), own, "after Tile on top of it");
        command(&mut h, &mut c, TaskbarCommand::UndoArrange);
        assert_eq!(kept(&h), own, "after Undo Tile");
    }

    fn kept(h: &Harness, t: Toplevel) -> crate::windowrules::Remembered {
        h.state.kept_entry(t.id).expect("a frame")
    }

    /// A window of client size 300x200 at (40, 50), and what is kept for it, cascaded since.
    fn cascaded() -> (
        Harness,
        TestClient,
        Toplevel,
        crate::windowrules::Remembered,
    ) {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.a", 300, 200);
        h.roundtrip(&mut c);
        h.state.move_to(t.id, 40, 50);
        let own = kept(&h, t);
        h.pointer_to(500.0, 400.0);
        command(&mut h, &mut c, TaskbarCommand::Cascade);
        assert_ne!(asked(&h, t), Some((300, 200)));
        assert_eq!(kept(&h, t), own);
        (h, c, t, own)
    }

    #[test]
    fn a_cascaded_window_maximized_since_is_kept_maximized() {
        let (mut h, mut c, t, own) = cascaded();
        h.state.set_maximized(t.id, true);
        h.roundtrip(&mut c);
        let want = crate::windowrules::Remembered {
            maximized: true,
            ..own.clone()
        };
        assert_eq!(kept(&h, t), want);
        h.state.set_maximized(t.id, false);
        h.roundtrip(&mut c);
        assert_eq!(kept(&h, t), own, "restored");
    }

    #[test]
    fn a_cascaded_window_moved_or_snapped_since_keeps_its_own_size() {
        let (mut h, mut c, t, own) = cascaded();
        h.state
            .snap_to_zone(t.id, crate::raster::Rect::new(0, 0, 512, 700));
        h.roundtrip(&mut c);
        assert!(h.state.win(t.id).is_some_and(|w| w.snapped.is_some()));
        assert_eq!(kept(&h, t), own, "snapped");
        let caption = |h: &Harness| {
            let r = h.state.win(t.id).expect("window").frame_rect();
            (f64::from(r.x + r.width / 2), f64::from(r.y + 10))
        };
        for at in [(500.0, 400.0), (560.0, 430.0)] {
            let from = caption(&h);
            h.pointer_to(from.0, from.1);
            h.state.begin_move(t.id, true);
            h.pointer_to(at.0, at.1);
            h.state.end_interaction();
            h.roundtrip(&mut c);
            let w = h.state.win(t.id).expect("window");
            let want = crate::windowrules::Remembered {
                x: w.x,
                y: w.y,
                ..own.clone()
            };
            assert!(w.snapped.is_none() && (w.x, w.y) != (own.x, own.y));
            assert_eq!(kept(&h, t), want, "dropped at {at:?}");
        }
    }

    #[test]
    fn a_cascaded_window_sized_by_hand_keeps_the_size_the_hand_gave_it() {
        let (mut h, mut c, t, _) = cascaded();
        let r = h.state.win(t.id).expect("window").frame_rect();
        h.pointer_to(f64::from(r.right() - 1), 200.0);
        h.state
            .begin_resize(t.id, reprisekit::classic::frame::Edges::RIGHT);
        h.pointer_to(f64::from(r.right() - 101), 200.0);
        h.state.end_interaction();
        h.roundtrip(&mut c);
        let (client, entry) = (asked(&h, t).expect("a size"), kept(&h, t));
        assert_eq!((entry.width, entry.height), client);
    }

    #[test]
    fn undo_asks_a_window_for_the_size_it_was_waiting_for() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "test.a", 300, 200);
        h.roundtrip(&mut c);
        h.state.request_size(a.id, 250, 180);
        h.pointer_to(500.0, 400.0);
        command(&mut h, &mut c, TaskbarCommand::Cascade);
        command(&mut h, &mut c, TaskbarCommand::UndoArrange);
        assert_eq!(asked(&h, a), Some((250, 180)));
    }

    #[test]
    fn a_tile_slot_under_the_windows_minimum_keeps_their_frames_and_the_undo() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "test.a", 640, 520);
        let b = h.map_toplevel(&mut c, "test.b", 640, 520);
        for t in [a, b] {
            c.side.shells[t.shell].toplevel.set_min_size(600, 500);
            h.draw_self(&mut c, t, 0xff_ff_ff_ff);
        }
        h.pointer_to(500.0, 400.0);
        command(&mut h, &mut c, TaskbarCommand::TileVertical);
        let puts: Vec<(crate::window::WindowId, (i32, i32))> = (h.state.arranged.as_ref())
            .map(|r| r.windows.iter().map(|p| (p.id, p.put)).collect())
            .unwrap_or_default();
        assert_eq!(puts.len(), 2);
        for (id, put) in puts {
            let w = h.state.win(id).expect("window");
            assert!(w.client_w >= 600 && w.client_h >= 500, "within its minimum");
            assert_eq!((w.x, w.y), put, "in its slot");
        }
        assert_eq!(row(&mut h), Some(Undo::Tile));
    }

    #[test]
    fn a_window_drawing_larger_than_its_tile_slot_keeps_its_slot_and_the_undo() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "test.a", 640, 520);
        let b = h.map_toplevel(&mut c, "test.b", 640, 520);
        for t in [a, b] {
            c.side.shells[t.shell].floor = (600, 500);
        }
        h.pointer_to(500.0, 400.0);
        command(&mut h, &mut c, TaskbarCommand::TileVertical);
        let puts: Vec<(crate::window::WindowId, (i32, i32))> = (h.state.arranged.as_ref())
            .map(|r| r.windows.iter().map(|p| (p.id, p.put)).collect())
            .unwrap_or_default();
        assert_eq!(puts.len(), 2);
        for (id, put) in puts {
            let w = h.state.win(id).expect("window");
            assert!(w.client_w >= 600, "drawn at its own minimum");
            assert_eq!((w.x, w.y), put, "in its slot");
        }
        assert_eq!(row(&mut h), Some(Undo::Tile));
    }

    #[test]
    fn the_undo_goes_once_an_arranged_window_moves_resizes_maximizes_closes_or_changes_desktop() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "test.a", 300, 200);
        let b = h.map_toplevel(&mut c, "test.b", 300, 200);
        h.roundtrip(&mut c);
        h.pointer_to(500.0, 400.0);
        let arranged = |h: &mut Harness, c: &mut TestClient| {
            command(h, c, TaskbarCommand::Cascade);
            assert_eq!(row(h), Some(Undo::Cascade));
        };
        arranged(&mut h, &mut c);
        let (x, y) = at(&h, a).expect("a");
        h.state.move_to(a.id, x + 10, y);
        assert_eq!(row(&mut h), None, "moved");
        arranged(&mut h, &mut c);
        h.state.request_size(b.id, 123, 111);
        assert_eq!(row(&mut h), None, "resized");
        arranged(&mut h, &mut c);
        h.state.set_maximized(a.id, true);
        assert_eq!(row(&mut h), None, "maximized");
        arranged(&mut h, &mut c);
        c.destroy(b);
        h.roundtrip(&mut c);
        assert_eq!(row(&mut h), None, "closed");
        arranged(&mut h, &mut c);
        h.state.move_to_desktop(&[a.id], 1);
        assert_eq!(row(&mut h), None, "sent to another desktop");
    }

    #[test]
    fn the_undo_row_shows_on_the_arranged_output_and_desktop_alone() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 800, 600);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "test.a", 300, 200);
        h.roundtrip(&mut c);
        h.pointer_to(500.0, 400.0);
        command(&mut h, &mut c, TaskbarCommand::Cascade);
        assert_eq!(h.state.arrange_undo(Some("TEST-2")), None, "another bar");
        assert_eq!(row(&mut h), Some(Undo::Cascade));
        h.state.switch_desktop(1);
        assert_eq!(row(&mut h), None, "another desktop");
        h.state.switch_desktop(0);
        assert_eq!(row(&mut h), Some(Undo::Cascade));
    }

    #[test]
    fn a_cascade_takes_a_straddling_window_on_the_screen_it_mostly_lies_on() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 800, 600);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.a", 300, 200);
        h.roundtrip(&mut c);
        h.state.move_to(t.id, 1024 - 60, 100);
        h.roundtrip(&mut c);
        h.pointer_to(500.0, 400.0);
        command(&mut h, &mut c, TaskbarCommand::Cascade);
        assert_eq!(at(&h, t), Some((964, 100)), "TEST-1's cascade leaves it");
        assert!(h.state.arranged.is_none(), "TEST-1's cascade has no window");
        h.pointer_to(1400.0, 300.0);
        command(&mut h, &mut c, TaskbarCommand::Cascade);
        let x = at(&h, t).map(|(x, _)| x);
        assert!(
            x.is_some_and(|x| x >= 1024),
            "TEST-2's cascade takes it, at {x:?}"
        );
    }

    #[test]
    fn a_snapped_pair_leaves_its_group_for_a_tile_and_rejoins_it_on_undo() {
        let mut h = Harness::new();
        let o = h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "test.a", 300, 200);
        let b = h.map_toplevel(&mut c, "test.b", 300, 200);
        halves(&mut h, &mut c, &o, [a, b]);
        let frames = |h: &Harness| [a, b].map(|t| h.state.win(t.id).map(|x| x.frame_rect()));
        let was = frames(&h);
        h.pointer_to(500.0, 400.0);
        command(&mut h, &mut c, TaskbarCommand::TileHorizontal);
        assert!(h.state.wm.snap.group_of(a.id).is_none(), "out of its group");
        assert!(
            h.state
                .win(a.id)
                .is_some_and(|x| x.snapped.is_none() && x.zone.is_none())
        );
        command(&mut h, &mut c, TaskbarCommand::UndoArrange);
        assert_eq!(frames(&h), was);
        assert!(h.state.wm.snap.shares_group(a.id, b.id), "grouped again");
        assert!(
            h.state
                .win(b.id)
                .is_some_and(|x| x.snapped.is_some() && x.zone.is_some())
        );
    }

    #[test]
    fn a_dragged_shared_edge_leaves_no_anchor_to_move_an_arranged_window() {
        use crate::harness::LEFT;
        let mut h = Harness::new();
        let o = h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "test.a", 300, 200);
        let b = h.map_toplevel(&mut c, "test.b", 300, 200);
        halves(&mut h, &mut c, &o, [a, b]);
        let r = h.state.win(a.id).expect("a").frame_rect();
        let mid = f64::from(r.y + r.height / 2);
        h.pointer_to(f64::from(r.right()) - 1.0, mid);
        h.button(LEFT, true);
        h.pointer_to(f64::from(r.right()) + 59.0, mid);
        h.roundtrip(&mut c);
        h.button(LEFT, false);
        h.roundtrip(&mut c);
        // This client's size lands before the check, so the partner's anchor is set back by hand
        // as if its size were still on its way.
        let rb = h.state.win(b.id).expect("b").frame_rect();
        if let Some(x) = h.state.win_mut(b.id) {
            x.resize_anchor = Some(crate::window::ResizeAnchor {
                edges: reprisekit::classic::frame::Edges::LEFT,
                right: rb.right(),
                bottom: rb.bottom(),
                from: (rb.width, rb.height),
            });
        }
        h.pointer_to(500.0, 400.0);
        command(&mut h, &mut c, TaskbarCommand::Cascade);
        assert_eq!(
            row(&mut h),
            Some(Undo::Cascade),
            "every window stayed at its slot"
        );
    }
}
