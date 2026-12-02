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
            MenuPick::NotifyAction { id, key } => crate::notifyview::invoke(self, id, &key),
            MenuPick::NotifyProgram { key, row } => {
                crate::notifycenter::pick_program(self, &key, row)
            }
            MenuPick::Layout(i) => self.set_layout(i),
            MenuPick::NightLight(row) => crate::nightlight::pick(self, row),
            MenuPick::GreeterPower(a) => crate::greeterview::power(self, a),
            MenuPick::LockPower(p) => crate::lockpower::pick(self, p),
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
            .filter(|&w| {
                self.win(w).is_some_and(|x| {
                    !x.hidden() && self.output_at(x.x as f64 + 1.0, x.y as f64 + 1.0) == out
                })
            })
            .collect();
        wins.sort_by_key(|w| self.focus_order.iter().position(|f| f == w));
        let rects = match cmd {
            Tc::Cascade => {
                crate::arrange::cascade(wins.len(), usable, self.config.theme.metrics.cascade_step)
            }
            Tc::TileHorizontal => crate::arrange::tile_horizontal(wins.len(), usable),
            Tc::TileVertical => crate::arrange::tile_vertical(wins.len(), usable),
            _ => return,
        };
        for (&w, r) in wins.iter().zip(&rects) {
            if self.win(w).is_some_and(|x| x.maximized) {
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
            self.move_to(w, r.x, r.y);
            self.request_size(w, cw, ch);
        }
        for &w in &wins {
            self.focus_order.retain(|p| *p != w);
            self.focus_order.push(w);
            if let Some(tree) = self.win(w).map(|x| x.tree) {
                self.scene.raise_to_top(tree);
            }
            self.raise_children(w);
        }
        if let Some(&top) = wins.last() {
            self.focus_window(top);
        }
    }

    /// Show Desktop: with any task window shown, minimise them all; with none, restore the ones
    /// the first press minimized (every minimized one once that record is gone), where they
    /// stood. The keyboard goes back to the window that had it, else to the last focused one on
    /// the pointer's output.
    pub fn toggle_show_desktop(&mut self) {
        crate::peek::leave(self);
        let items = self.task_windows();
        if (items.iter()).any(|&w| self.win(w).is_some_and(|x| !x.hidden())) {
            self.show_desktop_now();
            return;
        }
        let minimized: Vec<WindowId> = (items.into_iter())
            .filter(|&w| self.win(w).is_some_and(|x| x.minimized))
            .collect();
        let shown = self.shown_desktop.take().unwrap_or_default();
        let ours: Vec<WindowId> = (minimized.iter().copied())
            .filter(|w| shown.minimized.contains(w))
            .collect();
        let restore = if ours.is_empty() { minimized } else { ours };
        if restore.is_empty() {
            return;
        }
        // With nobody focused, a restore takes neither the keyboard nor a new place in the stack.
        self.unfocus();
        for w in restore {
            self.restore_unfocused(w);
        }
        let p = self.pointer_location();
        let here = self.output_at(p.x, p.y);
        let next = (shown.focus.filter(|&w| self.shown_here(w))).or_else(|| {
            (self.focus_order.iter().rev().copied())
                .find(|&w| self.falls_to(w) && self.window_output(w) == here.as_ref())
        });
        match next {
            Some(w) => self.focus_window(w),
            None => self.focus_top(),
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
        for &w in &shown {
            self.set_minimized(w, true);
        }
        self.focus_top();
        let minimized = (shown.into_iter())
            .filter(|&w| self.win(w).is_some_and(|x| x.minimized))
            .collect();
        self.shown_desktop = Some(ShownDesktop { focus, minimized });
    }

    fn quick_reload(&mut self) {
        let Some(dir) = reprisefs::quicklaunch::dir() else {
            return;
        };
        let order: Vec<String> = self.quicklaunch.iter().map(|q| q.file.clone()).collect();
        let mut items = crate::quicklaunch::scan(&dir, &self.config.terminal);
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
        self.spawn_fs_job(move || {
            let files: Vec<Option<String>> = srcs
                .iter()
                .map(|src| crate::quicklaunch::add(&dir, src))
                .collect();
            Box::new(move |state: &mut State| state.quick_added(&files, slot, anchored))
        });
    }

    fn quick_added(
        &mut self,
        files: &[Option<String>],
        slot: Option<usize>,
        anchored: Vec<crate::taskbarview::Anchored>,
    ) {
        if files.iter().any(Option::is_some) {
            self.anchor_units(anchored);
        }
        self.quick_reload();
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
        crate::quicklaunch::remove(&dir, file);
        self.quick_reload();
    }
}

/// What Show Desktop's first press minimized, and the window that had the keyboard then.
#[derive(Default)]
pub struct ShownDesktop {
    focus: Option<WindowId>,
    minimized: Vec<WindowId>,
}

impl ShownDesktop {
    /// Whether the first press minimized `w`.
    pub fn minimized(&self, w: WindowId) -> bool {
        self.minimized.contains(&w)
    }
}
