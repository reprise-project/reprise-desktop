//! Pushing, drawing, fading and closing menus on the stack, and their row icons.

use std::{sync::Arc, time::Instant};

use reprisekit::anim::{Unroll, UnrollFrom};
use reprisescene::{Input, NodeId, TreeId};
use smithay::output::Output;

use crate::{
    caret::Editor,
    compositor::{SceneOwner, State},
    config::{MenuAnimation, MenuEntry},
    output::upload_scaled,
    popupfade::PopupKey,
    raster::{Canvas, Rect},
    startmenu::{
        MenuItem, MenuLayout, MenuStyle, draw_drop_mark, draw_menu, draw_menu_shadow,
        draw_row_rename, shadow_reach,
    },
    taskbar::{JumpRow, TaskbarCommand},
    text::split_mnemonic,
    window::WindowId,
};

use super::*;

impl State {
    /// Icon `name` at `px` for menu row `row`, as [`State::menu_icon_first`] shows a list of one.
    pub(super) fn menu_icon(
        &mut self,
        row: usize,
        name: &str,
        px: i32,
        icons: &mut RowIcons,
    ) -> Option<Canvas> {
        self.menu_icon_first(row, [name], px, icons)
    }

    /// [`State::first_row_icon`] for menu row `row`, noting its list of `names` for a relook.
    pub(super) fn menu_icon_first<'a>(
        &mut self,
        row: usize,
        names: impl IntoIterator<Item = &'a str>,
        px: i32,
        icons: &mut RowIcons,
    ) -> Option<Canvas> {
        let names: Vec<String> = names.into_iter().map(str::to_string).collect();
        let icon = self.first_row_icon(row, &names, px, icons);
        icons.from.push((row, RowIcon::Names(names), px));
        icon
    }

    /// The first of `names` that draws at `px` for menu row `row` ([`crate::icon::unread`]): a
    /// name still decoding shows [`crate::icon::stand_in`] and goes on `waits` for
    /// [`State::menu_icons_landed`], one that decodes at no size gives way to the next.
    fn first_row_icon(
        &mut self,
        row: usize,
        names: &[String],
        px: i32,
        icons: &mut RowIcons,
    ) -> Option<Canvas> {
        for name in names {
            let icon = match self.icons.get_unread(name, px) {
                Some(None) => continue,
                Some(icon) => icon,
                None => {
                    self.wait_on(icons, row, name.clone(), px);
                    crate::icon::stand_in(&mut self.icons, name, px)
                }
            };
            return icon.map(Arc::unwrap_or_clone);
        }
        None
    }

    /// Notes row `row` waiting on icon file or theme name `key` at `px`, and on
    /// [`crate::icon::STAND_IN`] while an icon file's stand-in is still decoding too.
    fn wait_on(&mut self, icons: &mut RowIcons, row: usize, key: String, px: i32) {
        let stand_in = crate::icon::STAND_IN;
        let cold = key.starts_with('/') && self.icons.get_unread(stand_in, px).is_none();
        icons.waits.push((row, key, px));
        if cold {
            icons.waits.push((row, stand_in.to_string(), px));
        }
    }

    /// Window `w`'s icon at `px` for menu row `row`: one waiting on its icon file or theme name
    /// shows the stand-in and goes on `waits` for [`State::menu_icons_landed`].
    pub(super) fn menu_window_icon(
        &mut self,
        row: usize,
        w: WindowId,
        px: i32,
        icons: &mut RowIcons,
    ) -> Option<Canvas> {
        let icon = self.window_row_icon(row, w, px, icons)?;
        icons.from.push((row, RowIcon::Window(w), px));
        icon
    }

    /// [`State::menu_window_icon`]; None when `w` is gone.
    fn window_row_icon(
        &mut self,
        row: usize,
        w: WindowId,
        px: i32,
        icons: &mut RowIcons,
    ) -> Option<Option<Canvas>> {
        let win = self.windows.iter().find(|x| x.id == w)?;
        let (icon, file) =
            crate::icon::window_icon_waiting(&mut self.icons, &self.app_index, win, px);
        if let Some(file) = file {
            self.wait_on(icons, row, file, px);
        }
        Some(icon.map(Arc::unwrap_or_clone))
    }

    /// Row `row`'s icon from `source` at `px`, looked up again. A name list starts past `failed`,
    /// a name whose wait came back empty. None leaves the row as it is: its window is gone.
    fn row_icon(
        &mut self,
        row: usize,
        source: &RowIcon,
        failed: Option<&str>,
        px: i32,
        icons: &mut RowIcons,
    ) -> Option<Option<Canvas>> {
        match source {
            RowIcon::Names(names) => {
                let past = failed.and_then(|f| names.iter().position(|n| n == f));
                let rest = &names[past.map_or(0, |i| i + 1)..];
                Some(self.first_row_icon(row, rest, px, icons))
            }
            RowIcon::Window(w) => self.window_row_icon(row, *w, px, icons),
        }
    }

    pub(crate) fn set_row_icons(&mut self, depth: usize, icons: RowIcons) {
        if let Some(m) = self.menus.get_mut(depth) {
            m.icons = icons;
        }
    }

    /// Looks every open menu row's icon up again, after the icon theme changed. The caller
    /// redraws the menus.
    pub(crate) fn relook_menu_icons(&mut self) {
        for depth in 0..self.menus.len() {
            let from = std::mem::take(&mut self.menus[depth].icons.from);
            let mut icons = RowIcons::default();
            let mut looked = Vec::with_capacity(from.len());
            for (row, source, px) in from {
                if let Some(icon) = self.row_icon(row, &source, None, px, &mut icons) {
                    looked.push((row, icon));
                }
                icons.from.push((row, source, px));
            }
            let m = &mut self.menus[depth];
            for (row, art) in looked {
                if let Some(MenuItem::Entry { icon, .. }) = m.items.get_mut(row) {
                    *icon = art;
                }
            }
            m.icons = icons;
        }
    }

    /// Icons `landed` (icon file or theme name, px, image): the menu rows waiting on one take it,
    /// and each menu that took one draws once. A row whose own icon came back empty moves on to
    /// the next name it lists.
    pub(crate) fn menu_icons_landed(&mut self, landed: &[(String, i32, Option<Canvas>)]) {
        for depth in 0..self.menus.len() {
            let m = &mut self.menus[depth];
            let mut took = false;
            let mut empty = Vec::new();
            for (key, px, art) in landed {
                let rows = land_icon(&mut m.items, &mut m.icons.waits, key, *px, art);
                took |= !rows.is_empty();
                if art.is_none() && key != crate::icon::STAND_IN {
                    empty.extend(rows.into_iter().map(|row| (row, key.as_str(), *px)));
                }
            }
            for (row, key, px) in empty {
                self.next_row_icon(depth, row, key, px);
            }
            if took {
                self.redraw_menu(depth);
            }
        }
    }

    /// Menu `depth`'s row `row` waited on `failed` at `px`, which decoded at no size: it shows
    /// what it looks up next.
    fn next_row_icon(&mut self, depth: usize, row: usize, failed: &str, px: i32) {
        let m = &mut self.menus[depth];
        let Some((_, source, _)) = (m.icons.from.iter()).find(|(r, _, p)| *r == row && *p == px)
        else {
            return;
        };
        let source = source.clone();
        let mut icons = std::mem::take(&mut m.icons);
        let icon = self.row_icon(row, &source, Some(failed), px, &mut icons);
        let m = &mut self.menus[depth];
        m.icons = icons;
        if let Some(icon) = icon
            && let Some(MenuItem::Entry { icon: shown, .. }) = m.items.get_mut(row)
        {
            *shown = icon;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn push_menu(
        &mut self,
        depth: usize,
        (x, y): (i32, i32),
        layout: MenuLayout,
        items: Vec<MenuItem>,
        output: Output,
        kind: MenuKind,
        from: MenuFrom,
    ) {
        // A balloon's reply field sits on the overlay layer: its edit menu goes there too. The
        // lock's power menu goes over the lock's covers.
        let layer = match kind {
            MenuKind::Edit {
                editor: crate::caret::Editor::NotifyReply,
            } => self.layers.overlay,
            MenuKind::LockPower(_) => self.layers.lock,
            _ => self.layers.menu,
        };
        let scene = &mut self.scene;
        let tree = scene.tree_create(layer);
        scene.set_data(tree, Some(SceneOwner::Menu(depth)));
        crate::glass::leave_out(scene, tree);
        crate::output::keep_on(scene, tree, &output);
        let shadow = scene.buffer_create(tree);
        scene.set_input(shadow, Input::Passthrough);
        let buffer = scene.buffer_create(tree);
        scene.set_position(tree, x, y);
        let rect = Rect::new(x, y, layout.width, layout.height);
        let mut opening = match self.config.menu_opening() {
            MenuAnimation::None => None,
            MenuAnimation::Fade => Some(Opening::Fade),
            MenuAnimation::Slide => Some(Opening::Unroll(match self.menus.last() {
                Some(parent) if depth > 0 => UnrollFrom::beside(
                    rect,
                    Rect::new(
                        parent.x,
                        parent.y,
                        parent.layout.width,
                        parent.layout.height,
                    ),
                ),
                _ if from == MenuFrom::Bar => unroll_from_bar(self.bar_placement(&output).edge),
                _ => {
                    let p = self.pointer_location();
                    UnrollFrom::facing(rect, (p.x as i32, p.y as i32))
                }
            })),
        };
        let key = PopupKey::Menu {
            depth,
            rect,
            output: output.clone(),
        };
        let reclaimed = crate::popupfade::reclaim(self, &key).filter(|_| opening.is_some());
        if let Some(at) = reclaimed {
            opening = Some(Opening::Fade);
            self.scene.set_opacity(tree, at);
        } else if opening == Some(Opening::Fade) {
            self.scene.set_opacity(tree, 0.0);
        }
        let opened = crate::popupfade::opened_at(self, reclaimed.unwrap_or(0.0));
        self.menus.push(Menu {
            tree,
            buffer,
            shadow,
            shadow_floor: None,
            shadow_drawn: None,
            layout,
            items,
            x,
            y,
            hovered: None,
            output,
            kind,
            from,
            name: None,
            parent_row: None,
            skin: Skin::Theme,
            opened,
            opening,
            shift: (0, 0),
            icons: RowIcons::default(),
            rename: None,
            drop_mark: None,
        });
        if opening.is_some() {
            self.open_menu_frame(self.menus.len() - 1, reclaimed.unwrap_or(0.0));
            self.animate(crate::animclock::Anim::MenuOpen);
        }
        crate::autohideview::poke(self);
    }

    /// The theme a menu in `skin` is laid out (at `scale` 1) and drawn in.
    pub(crate) fn menu_theme(&self, skin: Skin, scale: i32) -> reprisekit::theme::Theme {
        let theme = self.config.theme.scaled(scale);
        match skin {
            Skin::Theme => theme,
            Skin::Options | Skin::StartPopup => theme.for_start_popup(),
            Skin::BlueStart => {
                reprisekit::interfaces::blue_start_menus(&theme, self.blue_start_variant())
            }
        }
    }

    pub(crate) fn redraw_menu(&mut self, depth: usize) {
        let Some(m) = self.menus.get(depth) else {
            return;
        };
        let tree = m.tree;
        let was = self.scene.outputs_of(tree);
        let target = self.target_at(Some(&m.output));
        let scale = target.scale();
        let theme = self.menu_theme(m.skin, scale);
        let layout = m.layout.scaled(scale);
        let mut canvas = Canvas::new(layout.width.max(1) as u32, layout.height.max(1) as u32);
        draw_menu(
            &mut canvas,
            &theme,
            self.text.for_target(target),
            &layout,
            &m.items,
            m.hovered,
            &self.config.startmenu_banner,
            self.menu_keys,
        );
        if let Some((row, edit)) = &m.rename {
            let text = self.text.for_target(target);
            let preedit = self.ime_field_preedit(Editor::StartRename);
            draw_row_rename(
                &mut canvas,
                &theme,
                text,
                &layout,
                *row,
                edit,
                self.caret.on,
                preedit.as_ref(),
            );
        }
        if let Some(slot) = m.drop_mark {
            draw_drop_mark(&mut canvas, &theme, &layout, slot);
        }
        let size = shadow_reach(&theme);
        let floor = m.shadow_floor.map_or(layout.height + size, |f| f * scale);
        let shadow_key = (layout.width, layout.height, size, floor, scale);
        let shadow = (m.shadow_drawn != Some(shadow_key))
            .then(|| draw_menu_shadow(&theme, layout.width, layout.height, floor));
        let (buffer, shadow_buffer) = (m.buffer, m.shadow);
        let renaming = m.rename.is_some();
        let origin = (m.x + m.shift.0, m.y + m.shift.1);
        if renaming || self.start_renaming().is_none() {
            let spot = canvas.take_spot().filter(|_| renaming);
            self.ime_field_drawn(Editor::StartRename, spot, origin, scale);
        }
        upload_scaled(&mut self.scene, buffer, &canvas, scale);
        if let Some(drawn) = shadow {
            upload_scaled(&mut self.scene, shadow_buffer, &drawn, scale);
            self.menus[depth].shadow_drawn = Some(shadow_key);
        }
        self.redraw_nodes(was, &[tree.into()]);
        crate::access::touch(self);
    }

    /// Fits every open menu's columns to the fonts loaded now, never narrower, and places it
    /// again. Rows keep their height: `configwatch::reload` closes menus on a text size or
    /// interface change.
    pub(crate) fn refit_menus(&mut self) {
        for depth in 0..self.menus.len() {
            let m = &self.menus[depth];
            if !self.scene.outputs().contains(&m.output) {
                continue;
            }
            let usable = self.usable_area(Some(&m.output));
            let old = Rect::new(m.x, m.y, m.layout.width, m.layout.height);
            let submenu = depth > 0 && m.parent_row.is_some();
            if submenu {
                self.rewiden_documents(depth, usable);
            }
            let m = &self.menus[depth];
            let size_px = self.menu_theme(m.skin, 1).fonts.size_px;
            let column =
                (m.layout).fit_column(&self.text, &m.items, size_px, m.kind.widest(usable));
            let m = &mut self.menus[depth];
            m.layout.set_column_width(&m.items, column);
            if submenu {
                self.place_submenu_again(depth, usable);
            } else {
                self.place_resized_menu(depth, old, usable);
            }
        }
    }

    /// Moves the menu at `depth`, resized from `old`, back inside `usable`: a grows-left
    /// Documents menu keeps its right edge, one standing on the area's bottom its bottom.
    pub(crate) fn place_resized_menu(&mut self, depth: usize, old: Rect, usable: Rect) {
        let Some(m) = self.menus.get_mut(depth) else {
            return;
        };
        let (w, h) = (m.layout.width, m.layout.height);
        let left = matches!(
            m.kind,
            MenuKind::Documents {
                grows_left: true,
                ..
            }
        );
        let x = if left { old.right() - w } else { old.x };
        let x = x.min(usable.right() - w).max(usable.x);
        let y = crate::recentdocs::keep_bottom(old.y, old.height, h, usable);
        (m.x, m.y) = (x, y);
        self.scene
            .set_position(m.tree, x + m.shift.0, y + m.shift.1);
    }

    pub(super) fn entry_items(
        &mut self,
        entries: &[MenuEntry],
        px: i32,
    ) -> (Vec<MenuItem>, RowIcons) {
        let user = crate::text::escape_mnemonic(&crate::lock::shown_name());
        let mut waits = RowIcons::default();
        let items = (entries.iter().enumerate())
            .map(|(row, e)| match e {
                MenuEntry::Separator => MenuItem::Separator,
                MenuEntry::Item { label, icon, .. } => {
                    let (label, mnemonic) =
                        split_mnemonic(&crate::startmenu::expand_label(label, &user));
                    // A row of the user's own may name no icon; it wears what Settings shows.
                    let icon = icon.as_deref().unwrap_or(match e.opens_submenu() {
                        true => "folder",
                        false => crate::icon::STAND_IN,
                    });
                    MenuItem::entry(label)
                        .icon(self.menu_icon(row, icon, px, &mut waits))
                        .submenu(e.opens_submenu())
                        .mnemonic(mnemonic)
                }
            })
            .collect();
        (items, waits)
    }

    pub(super) fn submenu_open_for(&self, depth: usize, row: usize) -> bool {
        self.menus
            .get(depth + 1)
            .is_some_and(|m| m.parent_row == Some(row))
    }

    pub(super) fn is_tray_menu(&self, depth: usize) -> bool {
        matches!(
            self.menus.get(depth).map(|m| &m.kind),
            Some(MenuKind::Tray { .. })
        )
    }

    pub(super) fn row_opens_submenu(&self, depth: usize, idx: usize) -> bool {
        match self.menus.get(depth).map(|m| &m.kind) {
            Some(MenuKind::Entries(entries)) => entries.get(idx).is_some_and(|e| e.opens_submenu()),
            Some(MenuKind::Groups { groups, .. }) => idx < groups.len(),
            Some(
                kind @ (MenuKind::Desktop { .. }
                | MenuKind::File { .. }
                | MenuKind::Taskbar { .. }
                | MenuKind::Window { .. }
                | MenuKind::JumpList { .. }
                | MenuKind::WindowList { .. }),
            ) => match kind.pick(idx) {
                MenuPick::Desktop { command, .. } | MenuPick::File { command, .. } => {
                    command.opens_submenu()
                }
                MenuPick::Taskbar(c) => c == TaskbarCommand::Toolbars,
                MenuPick::Window { row, .. } => row.opens_submenu(),
                MenuPick::Jump { row, .. } => row == JumpRow::MoveToMenu,
                MenuPick::WindowList { row, .. } => row.opens_submenu(),
                _ => false,
            },
            Some(kind @ MenuKind::StartPanel { .. }) => {
                kind.pick(idx) == MenuPick::StartPanel(crate::startmenu::StartRow::RestartInto)
            }
            _ => false,
        }
    }

    pub fn menu_root(&self) -> Option<MenuRoot> {
        Some(match &self.menus.first()?.kind {
            MenuKind::Window { window, .. } => MenuRoot::Window(*window),
            MenuKind::WindowList { button, .. } => MenuRoot::WindowList(*button),
            MenuKind::JumpList { button, .. } => MenuRoot::JumpList(*button),
            MenuKind::TaskOverflow { bar, .. } => MenuRoot::TaskOverflow(*bar),
            MenuKind::QuickOverflow { bar, .. } => MenuRoot::QuickOverflow(*bar),
            _ => MenuRoot::Other,
        })
    }

    pub fn open_start_menu(&mut self, bar: TreeId) {
        self.close_menu();
        self.close_launcher();
        self.key_input.start_word.clear();
        let Some((output, start)) = self.bar(bar).map(|b| (b.output.clone(), b.layout.start))
        else {
            return;
        };
        let b = self.layout_box(Some(&output));
        if b.width <= 0 {
            return;
        }
        let entries = self.config.startmenu.clone();
        let scale = self.draw_scale_at(Some(&output)).max(1);
        let style = MenuStyle::root(&self.config.theme).at_scale(scale);
        let px = style.icon_px() * scale;
        let (items, waits) = self.entry_items(&entries, px);
        // A typed word that starts with a session row's letter goes to the search, not the row.
        let items: Vec<MenuItem> = (items.into_iter().zip(&entries))
            .map(|(item, e)| match e.ends_session() {
                true => item.keyless(true).mnemonic(None),
                false => item,
            })
            .collect();
        let area = self.usable_area(Some(&output));
        let style = style.hold_banner(
            &self.config.theme.scaled(scale),
            self.text.for_output(scale),
            &self.config.startmenu_banner,
        );
        let size_px = self.config.theme.fonts.size_px;
        let one = style.fit(&self.text, &items, size_px, area.width);
        let one = MenuLayout::compute_styled(&one, &items, usize::MAX);
        // `layout_in` wraps by the tallest row, so a column with separators that fits stays one.
        let layout = if one.height <= area.height {
            one
        } else {
            style.layout_in(&self.config.theme, &self.text, &items, area)
        };
        let dock = self.config.theme.taskbar_shape().start_menu;
        let p = self.bar_placement(&output);
        let start = Rect::new(
            p.shown.x + start.x,
            p.shown.y + start.y,
            start.width,
            start.height,
        );
        let at = start_menu_at(dock, &p, start, (layout.width, layout.height), area);
        self.push_menu(
            0,
            at,
            layout,
            items,
            output,
            MenuKind::Entries(entries),
            MenuFrom::Bar,
        );
        if let Some(m) = self.menus.first_mut() {
            m.shadow_floor = start_menu_shadow_floor(dock, &p);
        }
        self.set_row_icons(0, waits);
        if let Some(b) = self.bar_mut(bar) {
            b.start_pressed = true;
        }
        self.redraw_menu(0);
        self.redraw_taskbars();
    }

    pub(crate) fn classic_toggle_start_menu(&mut self, bar: TreeId) {
        if self.menus.is_empty() {
            self.open_start_menu(bar);
        } else {
            self.close_menu();
        }
    }

    pub(crate) fn classic_toggle_start_menu_from_keys(&mut self) {
        if !self.menus.is_empty() {
            self.close_menu();
            return;
        }
        let Some(output) = self.keys_output() else {
            return;
        };
        let Some(bar) = self.bar_for(&output).map(|b| b.tree) else {
            return;
        };
        self.open_start_menu(bar);
        self.enter_menu_keys();
    }

    pub(crate) fn enter_menu_keys(&mut self) {
        if self.menu_keys {
            return;
        }
        self.menu_keys = true;
        for depth in 0..self.menus.len() {
            self.redraw_menu(depth);
        }
        self.redraw_taskbars();
    }

    pub(crate) fn close_menus_above(&mut self, depth: usize) {
        if self.start_renaming().is_some_and(|d| d > depth) {
            self.commit_start_rename();
        }
        self.start_drag_menus_closed(depth + 1);
        self.schedule_menu_hover(None);
        crate::tray::menus_closed_above(self, depth);
        crate::tooltip::menus_closed_above(self, depth);
        if self.menus.len() > depth + 1 {
            crate::recentwatch::lists_closed(self);
        }
        while self.menus.len() > depth + 1 {
            if let Some(m) = self.menus.pop() {
                self.menu_leaves(m, self.menus.len());
            }
        }
        crate::access::touch(self);
    }

    /// Close every open menu. Also cancels a tray menu that was asked for
    /// and has not arrived yet, so callers may use it as "no menu from here
    /// on" even when nothing is open.
    pub fn close_menu(&mut self) {
        self.commit_start_rename();
        self.start_lit = None;
        self.start_drag_menus_closed(0);
        self.schedule_menu_hover(None);
        crate::tooltip::menus_closed(self);
        crate::tray::menus_closed(self);
        if self.menus.is_empty() {
            return;
        }
        for (depth, m) in std::mem::take(&mut self.menus).into_iter().enumerate() {
            self.menu_leaves(m, depth);
        }
        self.menus_emptied();
    }

    pub(super) fn close_topmost_menu(&mut self) {
        if self
            .start_renaming()
            .is_some_and(|d| d + 1 == self.menus.len())
        {
            self.commit_start_rename();
        }
        self.start_drag_menus_closed(self.menus.len().saturating_sub(1));
        self.schedule_menu_hover(None);
        let Some(m) = self.menus.pop() else {
            return;
        };
        self.menu_leaves(m, self.menus.len());
        if self.menus.is_empty() {
            crate::tray::menus_closed(self);
            crate::tooltip::menus_closed(self);
            self.menus_emptied();
        } else {
            crate::recentwatch::lists_closed(self);
            crate::tray::menus_closed_above(self, self.menus.len() - 1);
            crate::tooltip::menus_closed_above(self, self.menus.len() - 1);
            crate::access::touch(self);
        }
    }

    /// Closed menu `m`, which was at `depth`, fades out (`popupfade`).
    fn menu_leaves(&mut self, m: Menu, depth: usize) {
        let key = PopupKey::Menu {
            depth,
            rect: Rect::new(m.x, m.y, m.layout.width, m.layout.height),
            output: m.output,
        };
        if let Some(Opening::Unroll(_)) = m.opening {
            crate::popupfade::unrolled_so_far(self, m.tree, m.opened);
        }
        crate::popupfade::leave(self, m.tree, key, None);
    }

    fn menus_emptied(&mut self) {
        crate::recentwatch::lists_closed(self);
        self.menu_keys = false;
        self.drop_menu_closed();
        let held = self.start_panel_bar();
        for b in &mut self.bars {
            b.start_pressed = held == Some(b.tree);
        }
        self.redraw_taskbars();
    }

    pub fn menus_access(&self) -> Option<reprisekit::access::Tree> {
        use reprisekit::access::{self, ROOT, Tree, accesskit::Role};
        let menus = &self.menus;
        let rect_of = |m: &Menu| Rect::new(m.x, m.y, m.layout.width, m.layout.height);
        let first = menus.first()?;
        let all = menus
            .iter()
            .skip(1)
            .fold(rect_of(first), |u, m| u.union(&rect_of(m)));
        let name = first.name.clone().unwrap_or_else(|| stack_name(first));
        let mut tree = Tree::new(access::titled(Role::Window, all, &name));
        let (mut up, mut rows, mut focus) = (ROOT, Vec::new(), ROOT);
        for (k, m) in menus.iter().enumerate() {
            if k > 0 {
                let row = m.parent_row.or(menus[k - 1].hovered);
                up = row.and_then(|r| rows.get(r).copied()).unwrap_or(up);
            }
            let open = menus.get(k + 1).and_then(|n| n.parent_row.or(m.hovered));
            let (menu, ids, hot) = crate::startmenu::access_menu(
                &mut tree,
                up,
                k,
                &m.items,
                &m.layout,
                rect_of(m),
                m.hovered,
                open,
            );
            if k == 0
                && let Some(n) = tree.get_mut(menu)
            {
                n.set_label(name.as_str());
            }
            for (row, &id) in ids.iter().enumerate() {
                let greyed = matches!(
                    m.items.get(row),
                    Some(MenuItem::Entry { enabled: false, .. })
                );
                if let Some(why) = m.kind.tip(row).filter(|_| greyed)
                    && let Some(n) = tree.get_mut(id)
                {
                    n.set_description(why);
                }
            }
            focus = hot.unwrap_or(menu);
            if let Some((row, edit)) = &m.rename
                && let Some(&parent) = ids.get(*row)
            {
                let px = self.menu_theme(m.skin, 1).fonts.size_px;
                let (layout, rect) = (&m.layout, rect_of(m));
                focus = crate::startmenu::access_row_rename(
                    &mut tree, parent, layout, rect, *row, edit, &self.text, px,
                );
            }
            rows = ids;
            up = menu;
        }
        tree.set_focus(focus);
        Some(tree)
    }

    pub fn close_window_menu_for(&mut self, w: WindowId) {
        if self.menu_root() == Some(MenuRoot::Window(w)) {
            self.close_menu();
        }
    }

    /// Shows menu `idx` at `t` (0 to 1) of its opening; at 1 the opening ends.
    fn open_menu_frame(&mut self, idx: usize, t: f32) {
        let Some(skin) = self.menus.get(idx).map(|m| m.skin) else {
            return;
        };
        let reach = shadow_reach(&self.menu_theme(skin, 1));
        let Some(m) = self.menus.get_mut(idx) else {
            return;
        };
        let done = t >= 1.0;
        match m.opening {
            None => {}
            Some(Opening::Fade) => self.scene.set_opacity(m.tree, t),
            Some(Opening::Unroll(from)) => {
                let size = (m.layout.width + reach, m.layout.height + reach);
                let Unroll { shift, clip } = Unroll::at(from, size, t);
                m.shift = if done { (0, 0) } else { shift };
                self.scene
                    .set_position(m.tree, m.x + m.shift.0, m.y + m.shift.1);
                self.scene.set_clip(
                    m.tree,
                    (!done).then(|| {
                        smithay::utils::Rectangle::new(
                            (clip.x, clip.y).into(),
                            (clip.width, clip.height).into(),
                        )
                    }),
                );
            }
        }
        if done {
            m.opening = None;
        }
        if m.rename.is_some() {
            let origin = (m.x + m.shift.0, m.y + m.shift.1);
            self.ime_field_moved(Editor::StartRename, origin);
        }
    }

    /// One frame of every opening menu; whether one still opens.
    pub(crate) fn menu_open_step(&mut self, now: Instant) -> bool {
        let ms = crate::popupfade::open_ms(self);
        let mut done = true;
        let trees: Vec<NodeId> = self.menus.iter().map(|m| m.tree.into()).collect();
        let mut was = self.outputs_of_nodes(&trees);
        for idx in 0..self.menus.len() {
            if self.menus[idx].opening.is_none() {
                continue;
            }
            // A menu faded or unrolled to nothing yet shows on no output.
            if !was.contains(&self.menus[idx].output) {
                was.push(self.menus[idx].output.clone());
            }
            let t = crate::popupfade::progress(self.menus[idx].opened, now, ms);
            self.open_menu_frame(idx, t);
            done &= t >= 1.0;
        }
        self.redraw_nodes(was, &trees);
        !done
    }
}
