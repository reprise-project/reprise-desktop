//! Context menus: window, taskbar, desktop, icon, drop and Quick Launch menus.

use smithay::output::Output;

use crate::{
    compositor::State,
    config::Action,
    desktopview::DesktopCommand,
    keys,
    raster::Rect,
    startmenu::{ContextBitmaps, MenuItem, MenuStyle, place_popup},
    window::WindowId,
    winmenu::{WindowMenuRow, WindowMenuState},
};

use super::*;

impl State {
    pub(super) fn context_icon_px(&self, output: &Output) -> i32 {
        MenuStyle::context(&self.config.theme, ContextBitmaps::Icons).icon_px()
            * self.draw_scale_at(Some(output)).max(1)
    }

    pub(crate) fn push_context_menu(
        &mut self,
        at: (i32, i32),
        items: Vec<MenuItem>,
        kind: MenuKind,
        from: MenuFrom,
    ) {
        self.push_context_menu_placed(at, items, kind, from, place_popup);
    }

    pub(crate) fn push_context_menu_placed(
        &mut self,
        at: (i32, i32),
        items: Vec<MenuItem>,
        kind: MenuKind,
        from: MenuFrom,
        place: impl FnOnce((i32, i32), (i32, i32), Rect) -> (i32, i32),
    ) {
        self.push_context_menu_looked(at, items, kind, from, place, Skin::Theme);
    }

    /// [`State::push_context_menu_placed`] in `skin`.
    pub(crate) fn push_context_menu_looked(
        &mut self,
        at: (i32, i32),
        items: Vec<MenuItem>,
        kind: MenuKind,
        from: MenuFrom,
        place: impl FnOnce((i32, i32), (i32, i32), Rect) -> (i32, i32),
        skin: Skin,
    ) {
        self.push_context_menu_at(0, at, items, kind, from, place, skin);
    }

    /// [`State::push_context_menu_looked`] as menu `depth`, over the menus below it.
    #[allow(clippy::too_many_arguments)]
    fn push_context_menu_at(
        &mut self,
        depth: usize,
        at: (i32, i32),
        items: Vec<MenuItem>,
        kind: MenuKind,
        from: MenuFrom,
        place: impl FnOnce((i32, i32), (i32, i32), Rect) -> (i32, i32),
        skin: Skin,
    ) {
        let send_to = Some(DesktopCommand::SendTo);
        if let MenuKind::Desktop { commands, .. } | MenuKind::File { commands, .. } = &kind
            && commands.contains(&send_to)
        {
            self.restat_drives();
        }
        let Some(output) = self.output_at(at.0 as f64, at.1 as f64) else {
            return;
        };
        let usable = self.usable_area(Some(&output));
        let theme = self.menu_theme(skin, 1);
        let layout = MenuStyle::context_for(&theme, &items)
            .at_scale(self.draw_scale_at(Some(&output)))
            .layout_within(
                &self.text,
                &items,
                self.config.theme.fonts.size_px,
                (kind.widest(usable), usable.height),
            );
        let pos = place(at, (layout.width, layout.height), usable);
        self.push_menu(depth, pos, layout, items, output, kind, from);
        if let Some(m) = self.menus.last_mut() {
            m.skin = skin;
        }
        self.redraw_menu(depth);
    }

    /// The menu of the recent file on row `row` of the Documents menu at `depth`, at `at` over
    /// that menu, which stays open under it so a removed file leaves the rest listed. False when
    /// the row is no recent file or no menu opened.
    pub(crate) fn open_recent_file_menu(
        &mut self,
        depth: usize,
        row: usize,
        at: (i32, i32),
    ) -> bool {
        let Some(m) = self.menus.get(depth) else {
            return false;
        };
        let (MenuKind::Documents { .. }, MenuPick::Document(path)) = (&m.kind, m.kind.pick(row))
        else {
            return false;
        };
        if self.recent.is_document_dir(&path) {
            return false;
        }
        let from = m.from;
        self.close_menus_above(depth);
        self.set_menu_hover(depth, Some(row));
        let (items, rows) = crate::startmenu::recent_file_menu(&path);
        let kind = MenuKind::StartPanel { rows };
        self.push_context_menu_at(depth + 1, at, items, kind, from, place_popup, Skin::Theme);
        let Some(m) = self.menus.get_mut(depth + 1) else {
            return false;
        };
        m.parent_row = Some(row);
        true
    }

    fn window_menu_state(&self, w: WindowId, from_taskbar: bool) -> Option<WindowMenuState> {
        let win = self.win(w)?;
        Some(WindowMenuState {
            maximized: win.maximized,
            minimized: win.minimized,
            snapped: win.snapped.is_some(),
            from_taskbar,
            owned: win.is_owned() || win.dialog_tag != crate::window::DialogTag::None,
            resizable: win.is_resizable(),
            on_top: self.stays_on_top(w),
            open_here: self.open_here_state(w),
            mini: self.mini_views.of(w).is_some(),
            desktops: self.desktops.count,
            sticky: self.win(self.home(w)).is_some_and(|h| h.sticky),
            screens: self.carry_outputs().len(),
            tabs: self.tabbable(w).then(|| crate::winmenu::TabRows {
                targets: !self.tab_targets(w).is_empty(),
                grouped: self.tabs.groups.group_of(w).is_some(),
            }),
            shade: (win.shaded || (win.has_frame() && self.tabs.groups.group_of(w).is_none()))
                .then_some(win.shaded),
        })
    }

    pub fn open_window_menu(&mut self, w: WindowId, at: (i32, i32), from_taskbar: bool) {
        self.close_menu();
        let Some(state) = self.window_menu_state(w, from_taskbar) else {
            return;
        };
        let binds = &self.config.keybinds;
        let close_binds = || binds.iter().filter(|b| b.action == Action::Close);
        let close_keys = close_binds()
            .find(|b| b.keysym == keys::KEY_F4 && b.mods == keys::MOD_ALT)
            .or_else(|| close_binds().next())
            .map(|b| crate::keysheetview::chord_spelling(b.mods, b.keysym));
        let mut menu = crate::winmenu::window_menu(state, close_keys.as_deref());
        if from_taskbar && self.has_recent(w) {
            menu = crate::winmenu::with_recent(menu);
        }
        let (items, rows) = menu;
        let from = if from_taskbar {
            MenuFrom::Bar
        } else {
            MenuFrom::Elsewhere
        };
        self.push_context_menu(at, items, MenuKind::Window { window: w, rows }, from);
    }

    pub fn open_window_menu_below(&mut self, w: WindowId, from_taskbar: bool) {
        let Some(at) = self
            .win(w)
            .map(|x| (x.x + x.geom.caption.x, x.y + x.geom.caption.bottom()))
        else {
            return;
        };
        self.open_window_menu(w, at, from_taskbar);
    }

    pub(super) fn window_menu_action(&mut self, w: WindowId, row: WindowMenuRow) {
        let Some(win) = self.win(w) else {
            return;
        };
        let (minimized, maximized) = (win.minimized, win.maximized);
        match row {
            WindowMenuRow::Restore => {
                if minimized {
                    self.set_minimized(w, false);
                } else if maximized {
                    self.set_maximized(w, false);
                } else {
                    self.unsnap(w);
                }
            }
            WindowMenuRow::Minimize => self.set_minimized(w, true),
            WindowMenuRow::Maximize => {
                if minimized {
                    self.set_minimized(w, false);
                }
                self.set_maximized(w, true);
            }
            WindowMenuRow::Shade => {
                let on = !self.win(w).is_some_and(|x| x.shaded);
                self.set_shaded(w, on);
            }
            WindowMenuRow::Move => self.begin_key_move(w),
            WindowMenuRow::Size => self.begin_key_size(w),
            WindowMenuRow::AlwaysOnTop => {
                let on = self.win(w).is_some_and(|x| x.on_top);
                self.set_on_top(w, !on);
            }
            WindowMenuRow::OpenHere => self.toggle_open_here(w),
            WindowMenuRow::MiniView => crate::miniview::toggle(self, w),
            WindowMenuRow::Close => self.close(w),
            WindowMenuRow::AllDesktops => {
                let on = !self.win(self.home(w)).is_some_and(|h| h.sticky);
                self.set_all_desktops(w, on);
            }
            WindowMenuRow::MoveTo(n) => self.move_to_desktop(&[w], n),
            WindowMenuRow::MoveToScreen(i) => {
                if let Some(to) = self.scene.outputs().get(i).cloned() {
                    self.move_to_output(w, &to);
                }
            }
            WindowMenuRow::TabsOf(target) => self.join_tabs(w, target, usize::MAX, false),
            WindowMenuRow::LeaveTabs => self.leave_tabs(w),
            WindowMenuRow::MoveToMenu
            | WindowMenuRow::ScreenMenu
            | WindowMenuRow::TabsOfMenu
            | WindowMenuRow::RecentMenu => {}
        }
    }

    /// The taskbar's menu at `at`; over the pager's desktop `pager` it offers to rename it.
    pub fn open_taskbar_menu(&mut self, at: (i32, i32), pager: Option<usize>) {
        self.close_menu();
        let has_windows = !self.task_windows().is_empty();
        let (items, commands) =
            crate::taskbar::taskbar_menu(self.bar_shared.locked, has_windows, pager);
        self.push_context_menu(at, items, MenuKind::Taskbar { commands }, MenuFrom::Bar);
    }

    /// The Start button's menu at `at`.
    pub fn open_start_button_menu(&mut self, at: (i32, i32)) {
        self.close_menu();
        let (items, commands) = crate::taskbar::start_button_menu();
        self.push_context_menu(at, items, MenuKind::Taskbar { commands }, MenuFrom::Bar);
    }

    pub fn open_desktop_menu(&mut self, at: (i32, i32)) {
        self.close_menu();
        let (items, commands) = crate::desktopview::desktop_menu(
            if self.clip_has_files() {
                crate::desktopview::Pastable::Files
            } else if self.clip_has_image() {
                crate::desktopview::Pastable::Picture
            } else {
                crate::desktopview::Pastable::Nothing
            },
            self.config.desktop_icons,
            (self.desktop.as_ref()).and_then(|v| {
                let (id, label) = v.undos.head()?;
                Some((id, label, !self.desktop_undoing()))
            }),
            self.slideshow_running(),
        );
        self.desktop_menu_at = Some(at);
        let kind = MenuKind::Desktop {
            commands,
            target: None,
        };
        self.push_context_menu(at, items, kind, MenuFrom::Elsewhere);
    }

    pub fn open_icon_menu(&mut self, index: usize, at: (i32, i32)) {
        self.close_menu();
        let Some(target) = self
            .desktop
            .as_ref()
            .and_then(|d| d.entries.get(index))
            .map(|e| e.id())
        else {
            return;
        };
        let Some((items, commands)) = self.icon_menu_rows(index) else {
            return;
        };
        self.desktop_menu_at = None;
        let kind = MenuKind::Desktop {
            commands,
            target: Some(target),
        };
        self.push_context_menu(at, items, kind, MenuFrom::Elsewhere);
    }

    pub fn open_drop_menu(
        &mut self,
        at: (i32, i32),
        default: crate::dragview::DropOp,
        allowed: crate::dragview::Allowed,
    ) {
        self.close_menu();
        let system = self
            .drags
            .pending_drop
            .as_ref()
            .is_some_and(|(sources, _)| sources.iter().any(crate::dragview::DragSource::is_system));
        let (items, commands) = crate::desktopview::drop_menu(system, default, allowed);
        let kind = MenuKind::Desktop {
            commands,
            target: None,
        };
        self.push_context_menu(at, items, kind, MenuFrom::Elsewhere);
    }

    /// A right press on program `app` in a Start menu program list: the list's menus give way to
    /// the program's menu at the pointer.
    pub fn open_list_program_menu(&mut self, app: usize) {
        let Some((items, rows)) = self.program_menu_of(app, false) else {
            return;
        };
        self.close_menu();
        let p = self.pointer_location();
        let kind = MenuKind::StartPanel { rows };
        self.push_context_menu((p.x as i32, p.y as i32), items, kind, MenuFrom::Elsewhere);
    }

    pub fn open_quick_menu(&mut self, index: usize, at: (i32, i32)) {
        let Some(file) = self.quicklaunch.get(index).map(|q| q.file.clone()) else {
            return;
        };
        self.close_menu();
        let (items, commands) = crate::taskbar::quick_menu();
        self.push_context_menu(at, items, MenuKind::Quick { file, commands }, MenuFrom::Bar);
    }
}
