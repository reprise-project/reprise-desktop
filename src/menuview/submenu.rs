//! Submenus: the rows a submenu row opens and placing them beside it.

use reprisekit::tr;
use std::{path::PathBuf, rc::Rc};

use reprisefs::apps::AppEntry;
use smithay::output::Output;

use crate::{
    compositor::State,
    config::{MenuEntry, MenuTarget},
    desktopview::DesktopCommand,
    raster::Rect,
    startmenu::{MenuItem, MenuStyle, place_submenu_beside, place_submenu_inset},
    taskbar::{JumpRow, TaskbarCommand, WindowListRow},
    window::WindowId,
    winmenu::WindowMenuRow,
};

use super::*;

impl State {
    fn submenu_rows(
        &mut self,
        depth: usize,
        row: usize,
    ) -> Option<(Vec<MenuItem>, MenuKind, bool, RowIcons)> {
        let parent = self.menus.get(depth)?;
        let output = parent.output.clone();
        match &parent.kind {
            MenuKind::StartPanel { rows }
                if rows.get(row).cloned().flatten()
                    == Some(crate::startmenu::StartRow::RestartInto) =>
            {
                let targets = self.boot_targets.clone();
                if targets.is_empty() {
                    return None;
                }
                return Some((
                    crate::restartinto::menu_items(&targets),
                    MenuKind::RestartInto(targets),
                    true,
                    RowIcons::default(),
                ));
            }
            MenuKind::Taskbar { commands } => {
                if commands.get(row).copied().flatten() != Some(TaskbarCommand::Toolbars) {
                    return None;
                }
                let (items, commands) = crate::taskbar::toolbars_menu(
                    self.bar_shared.quick_shown,
                    self.config.taskbar.pinned,
                );
                return Some((
                    items,
                    MenuKind::Taskbar { commands },
                    true,
                    RowIcons::default(),
                ));
            }
            MenuKind::Window { window, rows }
                if rows.get(row).copied().flatten() == Some(WindowMenuRow::MoveToMenu)
                    && matches!(
                        parent.items.get(row),
                        Some(MenuItem::Entry { enabled: true, .. })
                    ) =>
            {
                let window = *window;
                let own = self.win(self.home(window)).map_or(0, |h| h.desktop);
                let names = &self.config.workspace_names;
                let (items, rows) = crate::winmenu::move_to_menu(
                    self.desktops.count,
                    own,
                    names,
                    WindowMenuRow::MoveTo,
                );
                return Some((
                    items,
                    MenuKind::Window { window, rows },
                    true,
                    RowIcons::default(),
                ));
            }
            MenuKind::Window { window, rows }
                if rows.get(row).copied().flatten() == Some(WindowMenuRow::ScreenMenu) =>
            {
                let window = *window;
                let own = self.fit_output(window);
                let mut outs = self.carry_outputs();
                outs.sort_by_key(|o| {
                    let r = self.layout_box(Some(o));
                    (r.x, r.y)
                });
                let all = self.scene.outputs();
                let connected = crate::backend::heads(self);
                // Named among the connected heads, as Display settings names them.
                let heads: Vec<_> = (connected.iter())
                    .map(|h| crate::displays::Head::of(&h.output))
                    .collect();
                let names = crate::displays::labels(&heads);
                let at =
                    |o: &smithay::output::Output| connected.iter().position(|h| h.output == *o);
                let screens = (outs.iter())
                    .filter(|o| Some(*o) != own.as_ref())
                    .filter_map(|o| {
                        let n = at(o);
                        let label = n.map_or_else(|| o.name(), |n| names[n].clone());
                        Some((all.iter().position(|a| a == o)?, n.map(|n| n + 1), label))
                    })
                    .collect();
                let (items, rows) = crate::winmenu::move_to_screen_menu(screens);
                return Some((
                    items,
                    MenuKind::Window { window, rows },
                    true,
                    RowIcons::default(),
                ));
            }
            MenuKind::Window { window, rows }
                if rows.get(row).copied().flatten() == Some(WindowMenuRow::TabsOfMenu)
                    && matches!(
                        parent.items.get(row),
                        Some(MenuItem::Entry { enabled: true, .. })
                    ) =>
            {
                let window = *window;
                let px = self.context_icon_px(&output);
                let mut waits = RowIcons::default();
                let titled: Vec<(WindowId, String)> = (self.tab_targets(window).into_iter())
                    .filter_map(|t| Some((t, self.win(t)?.shown_title())))
                    .collect();
                let rows = (titled.into_iter().enumerate())
                    .map(|(n, (t, title))| (t, title, self.menu_window_icon(n, t, px, &mut waits)))
                    .collect();
                let (items, rows) = crate::winmenu::tabs_of_menu(rows);
                return Some((items, MenuKind::Window { window, rows }, true, waits));
            }
            MenuKind::Window { window, rows }
                if rows.get(row).copied().flatten() == Some(WindowMenuRow::RecentMenu) =>
            {
                let (target, button) = self.jump_target_of(*window)?;
                let (items, rows, waits) = self.recent_menu(&target, &output);
                let kind = MenuKind::JumpList {
                    rows,
                    target: Box::new(target),
                    button,
                };
                return Some((items, kind, true, waits));
            }
            MenuKind::WindowList {
                windows,
                rows,
                button,
            } if rows.get(row).copied().flatten() == Some(WindowListRow::RecentMenu) => {
                let button = *button;
                let (target, _) = self.jump_target_of(*windows.first()?)?;
                let (items, rows, waits) = self.recent_menu(&target, &output);
                let kind = MenuKind::JumpList {
                    rows,
                    target: Box::new(target),
                    button,
                };
                return Some((items, kind, true, waits));
            }
            MenuKind::JumpList {
                rows,
                target,
                button,
            } if rows.get(row).cloned().flatten() == Some(JumpRow::MoveToMenu) => {
                let d = self.desktops;
                let names = &self.config.workspace_names;
                let (items, rows) =
                    crate::winmenu::move_to_menu(d.count, d.current, names, JumpRow::MoveTo);
                let kind = MenuKind::JumpList {
                    rows,
                    target: target.clone(),
                    button: *button,
                };
                return Some((items, kind, true, RowIcons::default()));
            }
            MenuKind::WindowList {
                windows,
                rows,
                button,
            } if rows.get(row).copied().flatten() == Some(WindowListRow::MoveToMenu) => {
                let d = self.desktops;
                let names = &self.config.workspace_names;
                let (items, rows) =
                    crate::winmenu::move_to_menu(d.count, d.current, names, WindowListRow::MoveTo);
                let kind = MenuKind::WindowList {
                    windows: windows.clone(),
                    rows,
                    button: *button,
                };
                return Some((items, kind, true, RowIcons::default()));
            }
            MenuKind::Desktop { commands, target } => {
                let target = target.clone();
                let command = commands.get(row).cloned().flatten()?;
                let apps = |s: &mut Self| {
                    target
                        .as_ref()
                        .map(|t| s.open_with_apps(t))
                        .unwrap_or_default()
                };
                let folder = (target.as_ref())
                    .and_then(|t| crate::desktop::find(&self.desktop.as_ref()?.entries, t))
                    .is_some_and(|i| self.sends_folder(i));
                let (items, commands, waits) =
                    self.desktop_submenu(command, &output, folder, apps)?;
                return Some((items, MenuKind::Desktop { commands, target }, true, waits));
            }
            MenuKind::File {
                commands,
                path,
                facts,
            } => {
                let (path, facts) = (path.clone(), facts.clone());
                let command = commands.get(row).cloned().flatten()?;
                let apps = |s: &mut Self| s.open_with_apps_for(&path);
                let (items, commands, waits) =
                    self.desktop_submenu(command, &output, facts.is_dir, apps)?;
                let kind = MenuKind::File {
                    commands,
                    path,
                    facts,
                };
                return Some((items, kind, true, waits));
            }
            _ => {}
        }
        let (target, folder) = match &parent.kind {
            MenuKind::Entries(entries) => match entries.get(row) {
                Some(MenuEntry::Item { target, .. })
                    if !matches!(target, MenuTarget::Action(_)) =>
                {
                    (target.clone(), None)
                }
                _ => return None,
            },
            MenuKind::Groups { apps, groups } => {
                let g = groups.get(row)?;
                (
                    MenuTarget::Programs,
                    Some(AppRows {
                        apps: apps.clone(),
                        rows: g.apps.clone(),
                        names: g.names.clone(),
                        programs: apps.len(),
                        pages: Vec::new(),
                    }),
                )
            }
            _ => return None,
        };
        let style = MenuStyle::submenu(&self.config.theme);
        let px = style.icon_px() * self.draw_scale_at(Some(&output)).max(1);
        let mut waits = RowIcons::default();
        let mut app_items = |s: &mut State, apps: &AppRows| -> Vec<MenuItem> {
            (apps.iter().enumerate())
                .map(|(row, (a, name))| {
                    MenuItem::entry(name.to_owned()).icon(s.menu_icon(
                        row,
                        a.listed_icon(),
                        px,
                        &mut waits,
                    ))
                })
                .collect()
        };
        let (items, kind) = match target {
            MenuTarget::Programs => match folder {
                Some(apps) => (app_items(self, &apps), MenuKind::Programs(apps)),
                None => {
                    let (items, kind, icons) = self.program_groups_rows(px);
                    waits = icons;
                    (items, kind)
                }
            },
            MenuTarget::Settings(shown) => {
                let apps = control_panel_rows(&self.app_index, shown.as_deref());
                (app_items(self, &apps), MenuKind::Programs(apps))
            }
            MenuTarget::Documents => {
                self.refresh_recent();
                let (items, kind, icons) = self.documents_rows(px, true);
                waits = icons;
                (items, kind)
            }
            MenuTarget::Submenu(entries) => {
                let (mut items, entry_waits) = self.entry_items(&entries, px);
                waits = entry_waits;
                if items.is_empty() {
                    items.push(MenuItem::entry(tr!("start-empty")).enabled(false));
                }
                (items, MenuKind::Entries(entries))
            }
            MenuTarget::Action(_) => return None,
        };
        Some((items, kind, false, waits))
    }

    /// The Programs menu's rows: a folder per program group, each opening its programs.
    pub(crate) fn program_groups_rows(&mut self, px: i32) -> (Vec<MenuItem>, MenuKind, RowIcons) {
        let apps: Rc<[AppEntry]> = Rc::from(self.app_index.as_slice());
        let groups = reprisefs::apps::group(&apps);
        let mut icons = RowIcons::default();
        let items = (groups.iter().enumerate())
            .map(|(row, g)| {
                MenuItem::entry(g.name.clone())
                    .icon(self.menu_icon(row, "folder", px, &mut icons))
                    .submenu(true)
            })
            .collect();
        (items, MenuKind::Groups { apps, groups }, icons)
    }

    /// A Documents menu's rows from the last recent read and check: with `with_dirs` the document
    /// folders, then the recent files, else the recent files alone (Recent Items). A file sharing
    /// its name with another listed one shows its folder after the name.
    pub(crate) fn documents_rows(
        &mut self,
        px: i32,
        with_dirs: bool,
    ) -> (Vec<MenuItem>, MenuKind, RowIcons) {
        let dirs = if with_dirs {
            self.recent.document_dirs()
        } else {
            Vec::new()
        };
        let show_recent = self.config.recent_files || !with_dirs;
        let recent = if show_recent {
            self.recent.current(RECENT_DOCUMENTS)
        } else {
            Vec::new()
        };
        let mut items: Vec<MenuItem> = Vec::new();
        let mut paths: Vec<Option<PathBuf>> = Vec::new();
        let mut tips: Vec<Option<String>> = Vec::new();
        let name = |p: &PathBuf| {
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string())
        };
        let mut icons = RowIcons::default();
        for (dir, icon) in &dirs {
            let art = self.menu_icon(items.len(), icon, px, &mut icons);
            items.push(MenuItem::entry(name(dir)).icon(art));
            paths.push(Some(dir.clone()));
            tips.push(crate::desktop::document_tip(icon));
        }
        if show_recent && !dirs.is_empty() {
            items.push(MenuItem::Separator);
            paths.push(None);
            tips.push(None);
        }
        let names: Vec<String> = recent.iter().map(name).collect();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        for (file, shown) in recent.iter().zip(&names) {
            // A theme without the type's icon (Adwaita has no application-pdf) shows the generic.
            let looks = [
                reprisefs::icons::drawn_icon_for_file(file),
                "text-x-generic",
            ];
            let art = self.menu_icon_first(items.len(), looks, px, &mut icons);
            let twin = names.iter().filter(|n| *n == shown).count() > 1;
            let folder = (file.parent())
                .filter(|_| twin)
                .map(|d| crate::search::tilde(d, home.as_deref()));
            items.push(MenuItem::entry(shown.clone()).icon(art).detail(folder));
            paths.push(Some(file.clone()));
            tips.push(None);
        }
        if show_recent && recent.is_empty() {
            items.push(MenuItem::entry(tr!("start-empty")).enabled(false));
            paths.push(None);
            tips.push(None);
        }
        let clears = !recent.is_empty();
        if clears {
            items.push(MenuItem::Separator);
            items.push(MenuItem::item(&tr!("start-clear-recent")).enter_only(true));
            paths.extend([None, None]);
            tips.extend([None, None]);
        }
        let kind = MenuKind::Documents {
            paths,
            tips,
            dirs: with_dirs,
            icon_px: px,
            widest: None,
            grows_left: false,
            clears,
        };
        (items, kind, icons)
    }

    /// The submenu desktop row `command` opens: Arrange Icons By, New, Open
    /// With (listing `open_with`'s programs) or Send To (Mail Recipient greyed when it sends a
    /// `folder`).
    fn desktop_submenu(
        &mut self,
        command: DesktopCommand,
        output: &Output,
        folder: bool,
        open_with: impl FnOnce(&mut Self) -> Vec<(reprisefs::apps::DesktopId, String)>,
    ) -> Option<(Vec<MenuItem>, Vec<Option<DesktopCommand>>, RowIcons)> {
        let px = self.context_icon_px(output);
        let mut waits = RowIcons::default();
        let (items, commands) = match command {
            DesktopCommand::ArrangeIcons => {
                let sort = self.desktop.as_ref().map(|v| v.sort).unwrap_or_default();
                crate::desktopview::arrange_menu(self.desktop_auto_arrange(), sort)
            }
            DesktopCommand::Widgets => {
                crate::deskwidgets::widgets_menu(&self.config.desktop_widgets)
            }
            DesktopCommand::New => {
                let view = self.desktop.as_ref()?;
                let (mut items, commands) = crate::desktopview::new_menu(&view.templates);
                let names = reprisefs::templates::new_menu_icons(
                    &view.templates,
                    &|name| view.mime.mime_of_name(name),
                    &|n| self.icons.has_unread(n),
                );
                for (row, (item, name)) in items.iter_mut().zip(names).enumerate() {
                    if let (MenuItem::Entry { icon, .. }, Some(name)) = (item, name) {
                        *icon = self.menu_icon(row, &name, px, &mut waits);
                    }
                }
                (items, commands)
            }
            DesktopCommand::OpenWith => {
                let apps = open_with(self);
                let (mut items, commands) = crate::desktopview::open_with_menu(&apps);
                for (row, (item, (id, _))) in items.iter_mut().zip(&apps).enumerate() {
                    let name = self
                        .app_index
                        .iter()
                        .find(|a| &a.id == id)
                        .map(|a| a.listed_icon().to_string());
                    if let (MenuItem::Entry { icon, .. }, Some(name)) = (item, name) {
                        *icon = self.menu_icon(row, &name, px, &mut waits);
                    }
                }
                (items, commands)
            }
            DesktopCommand::SendTo => {
                let view = self.desktop.as_mut()?;
                let mut rows = view.drives.send_to_rows(
                    &view.send_dirs,
                    folder,
                    reprisefs::archive::has_bsdtar(),
                );
                rows.extend(reprisefs::sendto::phone_rows());
                let (mut items, commands) = crate::desktopview::send_to_menu(&rows);
                let has = |n: &&str| self.icons.has_unread(n);
                let names: Vec<&'static str> = (rows.iter())
                    .map(|r| {
                        self.icons
                            .rank(r.icons)
                            .into_iter()
                            .find(has)
                            .unwrap_or(r.icons[0])
                    })
                    .collect();
                view.send_to = rows;
                for (row, (item, name)) in items.iter_mut().zip(names).enumerate() {
                    if let MenuItem::Entry { icon, .. } = item {
                        *icon = self.menu_icon(row, name, px, &mut waits);
                    }
                }
                (items, commands)
            }
            _ => return None,
        };
        Some((items, commands, waits))
    }

    pub(super) fn open_submenu(&mut self, depth: usize, row: usize) {
        self.schedule_menu_hover(None);
        self.close_menus_above(depth);
        let Some((items, mut kind, context, waits)) = self.submenu_rows(depth, row) else {
            return;
        };
        let Some(parent) = self.menus.get(depth) else {
            return;
        };
        if parent.layout.rows.get(row).is_none() {
            return;
        }
        let parent_rect = menu_rect(parent);
        let output = parent.output.clone();
        // A submenu of a Start panel popup opens in its parent's look; other submenus in the theme's.
        let skin = match parent.skin {
            Skin::BlueStart => Skin::BlueStart,
            Skin::Options | Skin::StartPopup => Skin::StartPopup,
            Skin::Theme => Skin::Theme,
        };
        let usable = self.usable_area(Some(&output));
        if let MenuKind::Documents { widest, .. } = &mut kind {
            *widest = Some(self.documents_room(parent_rect, usable));
        }
        let theme = self.menu_theme(skin, 1);
        let style = if context || skin == Skin::BlueStart {
            MenuStyle::context_for(&theme, &items)
        } else {
            MenuStyle::submenu(&theme)
        }
        .at_scale(self.draw_scale_at(Some(&output)));
        let room = (kind.widest(usable), usable.height);
        let layout = style.layout_within(&self.text, &items, theme.fonts.size_px, room);
        let Some((x, y)) = place_beside(&self.menus[depth], row, &layout, usable, skin) else {
            return;
        };
        let floor = self.submenu_shadow_floor(&output, y);
        let from = self
            .menus
            .get(depth)
            .map_or(MenuFrom::Elsewhere, |m| m.from);
        self.push_menu(depth + 1, (x, y), layout, items, output, kind, from);
        if let Some(m) = self.menus.last_mut() {
            m.parent_row = Some(row);
            m.shadow_floor = floor;
            m.skin = skin;
            if let MenuKind::Documents { grows_left, .. } = &mut m.kind {
                *grows_left = m.x < parent_rect.x;
            }
        }
        self.set_row_icons(depth + 1, waits);
        crate::tooltip::submenu_opened(self, depth);
        self.redraw_menu(depth + 1);
    }

    /// The room a Documents submenu beside `parent` grows into ([`room_beside_menu`]).
    fn documents_room(&self, parent: Rect, usable: Rect) -> i32 {
        room_beside_menu(parent, usable, self.config.theme.text.len(RECENT_LEAST))
    }

    /// How far down a submenu standing at `y` on `output` casts its shadow: set while the Start
    /// menu is open there.
    fn submenu_shadow_floor(&self, output: &Output, y: i32) -> Option<i32> {
        let start_open = (self.bars.iter()).any(|b| b.output == *output && b.start_pressed);
        start_open
            .then(|| {
                let dock = self.config.theme.taskbar_shape().start_menu;
                start_submenu_shadow_floor(dock, &self.bar_placement(output), y)
            })
            .flatten()
    }

    /// A Documents submenu at `depth` takes the room beside its parent as it stands now.
    pub(super) fn rewiden_documents(&mut self, depth: usize, usable: Rect) {
        let Some(parent) = depth.checked_sub(1).and_then(|p| self.menus.get(p)) else {
            return;
        };
        let room = self.documents_room(menu_rect(parent), usable);
        if let Some(MenuKind::Documents { widest, .. }) =
            self.menus.get_mut(depth).map(|m| &mut m.kind)
        {
            *widest = Some(room);
        }
    }

    /// Places the submenu at `depth` beside its row again, after it or its parent changed size.
    pub(super) fn place_submenu_again(&mut self, depth: usize, usable: Rect) {
        let Some(parent) = depth.checked_sub(1).and_then(|p| self.menus.get(p)) else {
            return;
        };
        let Some(m) = self.menus.get(depth) else {
            return;
        };
        let Some(row) = m.parent_row else {
            return;
        };
        let Some((x, y)) = place_beside(parent, row, &m.layout, usable, m.skin) else {
            return;
        };
        let parent_x = parent.x;
        let floor = self.submenu_shadow_floor(&m.output, y);
        let m = &mut self.menus[depth];
        (m.x, m.y) = (x, y);
        m.shadow_floor = floor;
        if let MenuKind::Documents { grows_left, .. } = &mut m.kind {
            *grows_left = x < parent_x;
        }
        self.scene
            .set_position(m.tree, x + m.shift.0, y + m.shift.1);
    }
}

/// The Control Panel menu's rows out of the app index `index`, sorted by name: the settings
/// programs and, while Settings is one of them, a row per page of
/// [`repriseconf::pages::CONTROL_PANEL`] (those with a row id in `shown`, when given) running
/// Settings on that page. Another's program named like a page gives way to it, even while the
/// page is hidden. A row is told apart only from the other rows of its name
/// ([`reprisefs::apps::shown_names`] over the listed rows).
pub(super) fn control_panel_rows(index: &[AppEntry], shown: Option<&[String]>) -> AppRows {
    let mut rows = reprisefs::apps::control_panel(index);
    let mut apps = index.to_vec();
    let mut pages = Vec::new();
    let settings = (rows.iter().map(|&i| &index[i]))
        .find(|a| a.id.stem() == crate::search::SETTINGS_PROGRAM)
        .cloned();
    if let Some(settings) = settings {
        for &(page, icon) in repriseconf::pages::CONTROL_PANEL {
            let id = repriseconf::config::page_row_id(page);
            if shown.is_some_and(|s| !s.contains(&id)) {
                continue;
            }
            pages.push(id);
            apps.push(AppEntry {
                name: page.label(),
                plain_name: None,
                exec_line: format!("{} --page={}", crate::search::SETTINGS_PROGRAM, page.slug()),
                icon: Some(icon.into()),
                actions: Vec::new(),
                ..settings.clone()
            });
        }
        let names: Vec<String> = (repriseconf::pages::CONTROL_PANEL.iter())
            .map(|(page, _)| page.label().to_lowercase())
            .collect();
        let named_like_a_page = |a: &AppEntry| names.contains(&a.name.to_lowercase());
        rows.retain(|&i| reprisefs::apps::is_own(&index[i]) || !named_like_a_page(&index[i]));
        rows.extend(index.len()..apps.len());
    }
    rows.sort_by_cached_key(|&i| apps[i].name.to_lowercase());
    let listed: Vec<AppEntry> = rows.iter().map(|&i| apps[i].clone()).collect();
    let names = reprisefs::apps::shown_names(&listed, &(0..listed.len()).collect::<Vec<_>>());
    AppRows {
        apps: Rc::from(apps),
        rows,
        names,
        programs: index.len(),
        pages,
    }
}

fn menu_rect(m: &Menu) -> Rect {
    Rect::new(m.x, m.y, m.layout.width, m.layout.height)
}

/// Where a submenu laid out as `layout` in `skin` opens beside row `row` of `parent`, inside
/// `usable`; None when `parent` has no such row.
pub(super) fn place_beside(
    parent: &Menu,
    row: usize,
    layout: &MenuLayout,
    usable: Rect,
    skin: Skin,
) -> Option<(i32, i32)> {
    let r = parent.layout.rows.get(row)?;
    let row_rect = Rect::new(parent.x + r.x, parent.y + r.y, r.width, r.height);
    let size = (layout.width, layout.height);
    let parent_rect = menu_rect(parent);
    Some(match skin {
        Skin::BlueStart => place_submenu_beside(parent_rect, row_rect, size, usable, layout.inset),
        _ => place_submenu_inset(
            parent_rect,
            row_rect,
            size,
            usable,
            parent.layout.inset.right,
            layout.inset,
        ),
    })
}

/// The widest a recent files submenu gets: the wider room beside `parent`, so a long name is cut
/// rather than the menu covering its parent; all of `usable` when neither side has `least`.
fn room_beside_menu(parent: Rect, usable: Rect, least: i32) -> i32 {
    let clear = (usable.right() - parent.right()).max(parent.x - usable.x);
    if clear >= least { clear } else { usable.width }
}
