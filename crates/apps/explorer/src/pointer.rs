//! Where a pointer event goes: the chrome from the top layer down (popup, menu bar, toolbar,
//! address bar, Explorer bar, task pane, view).

use crate::commands::{Command, LayoutPart, Menu, step_mode};
use crate::menus;
use crate::rename::RenameBox;
use crate::window::Popup;
use crate::{BTN_LEFT, BTN_RIGHT, Explorer, Focus};
use repriseapp::{Ctx, PointerInput, Reply};
use reprisekit::classic::widgets::{Axis, FIELD_PAD, ScrollHit};
use reprisekit::controls::addressbar;
use reprisekit::controls::droplist;
use reprisekit::controls::explorerbar;
use reprisekit::controls::menu::{MenuAction, MenuItem};
use reprisekit::controls::menubar::Action;
use reprisekit::controls::scrollbar::Press;
use reprisekit::controls::searchfield;
use reprisekit::controls::shellview;
use reprisekit::controls::statusbar;
use reprisekit::controls::taskpane;
use reprisekit::controls::toolbar;
use reprisekit::controls::treeview;
use reprisekit::look::widgets::item;
use reprisekit::pointer::{COLUMN_PX, Nav, Shape};
use reprisekit::raster::Rect;
use reprisekit::textedit::TextEdit;
use std::time::Instant;

type BarPart = (Axis, ScrollHit);

fn tree_scrolled(moved: bool, pane: Rect) -> Reply {
    match moved {
        true => Reply::changed(vec![pane]),
        false => Reply::none(),
    }
}

/// What a press landed on, by what a rename leaves alone.
#[derive(PartialEq)]
enum Pressed {
    /// The entry's path; None on the background.
    View(Option<std::path::PathBuf>),
    /// The `Node::id` of a row of the Folders tree.
    Node(u64),
}

impl Explorer {
    pub(crate) fn holds_pointer(&self) -> bool {
        self.thumb.holding()
            || self.tree_thumb.holding()
            || self.taskpane.bar.holding()
            || self.sv.bars.holding()
            || self.tree.bars.holding()
            || self.marquee_from.is_some()
            || self.drag.is_some()
            || self.dragging.is_some()
            || self.navrow.splitting.is_some()
            || self.resizing.is_some()
            || self.sv.moving.is_some()
            || self.sv.header.holding()
    }

    /// Abandons a drag in progress, putting back what the press found. `true` when there was one.
    pub(crate) fn cancel_drag(&mut self) -> bool {
        if shellview::cancel_move(&mut self.sv) {
            return true;
        }
        if self.cancel_item_drag() {
            return true;
        }
        if let Some(m) = self.marquee_from.take() {
            m.cancel(&mut self.sv);
            return true;
        }
        if let Some((col, _, width)) = self.resizing.take() {
            if let Some(c) = self.sv.columns.get_mut(col) {
                c.width = width;
            }
            return true;
        }
        false
    }

    /// Ends every hold but an item drag's where the pointer left it; the splitters and a column
    /// resize keep their widths.
    fn let_go(&mut self) {
        self.pane_release();
        self.navrow.splitting = None;
        self.tree.bars.release_bar();
        self.sv.bars.release_bar();
        self.sv.header.release();
        shellview::cancel_move(&mut self.sv);
        if self.dragging.take().is_some() {
            if !self.shell_on {
                self.settings.bar_width = self.explorer_bar.width;
            }
            self.settings_dirty = true;
        }
        // The Recycle Bin's columns are not the ones the settings keep.
        if self.resizing.take().is_some() && self.folder_columns() {
            (self.settings).keep_widths(&self.sv.fields, &self.sv.columns);
            self.settings_dirty = true;
        }
        self.thumb.release();
        self.tree_thumb.release();
        self.taskpane.release();
        self.marquee_from = None;
        self.rename_press.release();
        self.address.press.release();
        self.navrow.end_sweep();
        self.sv.marquee = None;
        self.toolbar.pressed = None;
        self.take_held_resort();
    }

    /// A modal child covers the window, which will not see the release: an armed item drag ends
    /// with no drop, and every other hold lets go where it is.
    pub(crate) fn cancel_pointer(&mut self) {
        (self.click_open, self.finger_row) = (None, None);
        self.cancel_item_drag();
        self.tab_strip_let_go();
        self.let_go();
    }

    pub fn pointer_inner(&mut self, p: PointerInput, ctx: &mut Ctx) -> Reply {
        // A button takes the keyboard away from a half-finished Alt: its release will
        // not mean the menu bar.
        if matches!(p, PointerInput::Press { .. }) {
            self.alt_arm.interrupt();
        }
        match p {
            PointerInput::Press { x, y, button, time, mods } => match button {
                BTN_LEFT => {
                    // The scrollbar part or column title under the press stays held until the
                    // release; every look draws a held title, only a styled one a lit bar part.
                    self.nav_press_elsewhere(x, y, ctx);
                    let (tree, view) = self.bars_at(x, y, ctx);
                    let column = self.header_at(x, y, ctx);
                    let bars = self.tree.bars.press_bar(tree) | self.sv.bars.press_bar(view);
                    let lit = (bars && ctx.styled()) | self.sv.header.press(column, false);
                    let reply = self.press(x, y, time, mods, ctx);
                    Reply { redraw: reply.redraw || lit, ..reply }
                }
                BTN_RIGHT => self.right_press(x, y, ctx),
                crate::tabs::BTN_MIDDLE => self.middle_press(x, y, ctx),
                b => match reprisekit::pointer::nav_button(b) {
                    Some(nav) => self.nav_press(nav, ctx),
                    None => Reply::none(),
                },
            },
            // A thumb button acts on its press alone: its release must not end a drag the
            // left button holds.
            PointerInput::Release { button, .. }
                if reprisekit::pointer::nav_button(button).is_some() =>
            {
                Reply::none()
            }
            PointerInput::Release { x, y, button, .. } => {
                if button == BTN_LEFT {
                    let pick = self.text_field_mut().and_then(TextEdit::settle_pick);
                    repriseapp::keys::note_pick(pick);
                }
                if let Some(reply) = self.nav_row_release(x, y, ctx) {
                    self.let_go();
                    return reply;
                }
                if let Some(reply) = self.tab_strip_release(x, y, ctx) {
                    return reply;
                }
                // A drag owns the release: it drops, or acts on what the press meant.
                let opens = self.click_open.take();
                let row = self.finger_row.take().and_then(|id| self.tree.path_to(id));
                let dropped = self.drag.is_some().then(|| self.drag_release(x, y, ctx));
                // A press and a release on one column title is the click that sorts by it; a title
                // dragged away moves its column instead.
                let sort = self.sv.header.release();
                if let Some((from, to)) = shellview::drop_header(&mut self.sv) {
                    self.move_column(from, to);
                }
                let asks = (self.sv.note.as_mut()).and_then(|n| n.button.release());
                self.let_go();
                let reply = dropped.unwrap_or_else(Reply::redraw);
                let reply = match asks {
                    Some(i) => reply.and(self.note_pressed(i, ctx)),
                    None => reply,
                };
                let reply = match sort {
                    Some(i) => reply.and(self.run(Command::Sort(i), ctx)),
                    None => reply,
                };
                if let Some(i) = opens.and_then(|p| self.index_of(&p)) {
                    self.sv.selection.set_only(Some(i));
                    return reply.and(self.open_selected(ctx));
                }
                let rows = self.tree.visible();
                match row.and_then(|p| rows.iter().position(|r| r.path == p)) {
                    Some(i) => reply.and(self.open_row(i, ctx)),
                    None => reply,
                }
            }
            PointerInput::Motion { x, y } => {
                self.drop_menu_back();
                self.motion(x, y, ctx)
            }
            PointerInput::Wheel { x, y, v120, lines, mods } => {
                self.wheel((x, y), v120.1, lines, mods.ctrl, ctx)
            }
            PointerInput::Scroll { .. } if std::mem::take(&mut self.wheel_eats.1) => Reply::none(),
            PointerInput::ScrollAcross { .. } if std::mem::take(&mut self.wheel_eats.0) => {
                Reply::none()
            }
            PointerInput::Scroll { x, y, rows } => self.scroll(x, y, rows, ctx),
            PointerInput::ScrollAcross { x, y, cols } => self.scroll_across(x, y, cols, ctx),
            PointerInput::Leave => {
                // The pointer off the window disarms a drag that never started; a started one
                // is the compositor's.
                (self.click_open, self.finger_row) = (None, None);
                self.cancel_item_drag();
                shellview::cancel_move(&mut self.sv);
                let waits = self.drop_menu_left();
                self.tab_strip_leave();
                (self.toolbar.hot, self.toolbar.more_hot) = (None, false);
                self.nav_row_leave();
                self.address.press.release();
                self.bar.leave();
                self.explorer_bar.hot_close = false;
                self.taskpane.leave();
                self.tree.bars.leave();
                self.tree.unhover();
                self.sv.unhover();
                self.sv.bars.leave();
                self.sv.header.leave();
                if let Some(n) = &mut self.sv.note {
                    n.button.leave();
                }
                Reply { tick: waits, ..Reply::redraw() }
            }
        }
    }

    /// An open menu closes first and an in-place rename commits instead; a drag ignores it.
    fn nav_press(&mut self, nav: Nav, ctx: &mut Ctx) -> Reply {
        if self.drag.is_some() {
            return Reply::none();
        }
        self.popup = None;
        if self.renaming() {
            return self.commit_rename(ctx);
        }
        self.run(
            match nav {
                Nav::Back => Command::Back,
                Nav::Forward => Command::Forward,
            },
            ctx,
        )
    }

    fn press(&mut self, x: i32, y: i32, time: u32, mods: repriseapp::Mods, ctx: &mut Ctx) -> Reply {
        // A press off the menu closes it and goes on to what it landed on, but for the toolbar
        // drop that opened it, which only closes it.
        if let Some(p) = self.popup.as_mut() {
            match p.click(x, y, ctx) {
                MenuAction::Chosen(path) => {
                    let cmd = p.command(&path);
                    self.popup = None;
                    return self.run(cmd, ctx);
                }
                MenuAction::Close => {
                    let from = p.from_tool;
                    self.popup = None;
                    if from.is_some() && from == self.toolbar_drop_at(x, y, ctx) {
                        return Reply::redraw();
                    }
                    let landed = self.press(x, y, time, mods, ctx);
                    return Reply { redraw: true, ..landed };
                }
                _ => return Reply::redraw(),
            }
        }

        self.sync_menus();
        let again = move |ex: &mut Explorer, ctx: &mut Ctx| ex.press(x, y, time, mods, ctx);
        if matches!(self.rename_box(), Some(RenameBox::Tree(_))) {
            return match self.rename_index_at(x, y, ctx) {
                Some(at) => self.press_rename_at(at, x, y, time, mods.shift, ctx),
                None => self.end_rename((x, y), ctx, again),
            };
        }
        let lay = self.layout(ctx);
        if let Some(reply) = self.terms_press(x, y, ctx) {
            return reply;
        }
        if let Some(reply) = self.address_press_outside(x, y, ctx) {
            return reply;
        }
        if let Some(reply) = self.tab_strip_press(x, y, BTN_LEFT, ctx) {
            return reply;
        }
        // Inside the view, the view branch below decides.
        if self.sv.edit.is_some() && !lay.view.contains(x, y) {
            return self.end_rename((x, y), ctx, again);
        }
        let ml = self.bar_layout(ctx);
        let px = ctx.theme.fonts.size_px;
        let shown = self.bar_shown(ctx);
        if shown && ml.hit(x, y).is_some() {
            self.fill_bar(ctx);
        }
        let bar = match shown {
            true => self.bar.press(x, y, &ml, &ctx.text, &ctx.theme),
            false => Action::Ignored,
        };
        match bar {
            Action::Chosen { title, path } => {
                let cmd = self.bar_command(title, &path);
                return self.run(cmd, ctx);
            }
            Action::Redraw => return Reply::redraw(),
            Action::Passed => {
                return Reply { redraw: true, ..self.press(x, y, time, mods, ctx) };
            }
            Action::Ignored => {}
        }

        if let Some(r) = lay.status
            && statusbar::hit_grip(&self.status, r, x, y)
        {
            return Reply::resize();
        }

        if let Some(reply) = self.nav_row_press(x, y, time, mods.shift, ctx) {
            return reply;
        }
        if let Some(reply) = self.pane_press(x, y, mods.shift, ctx) {
            return reply;
        }

        if let Some(f) = crate::window::search_field(self, ctx)
            && f.contains(x, y)
        {
            self.focus = Focus::Search;
            let inner = searchfield::inner(f, 1);
            let at = ctx.theme.metrics.click(x, y, time);
            self.navrow.search.click(inner, at, mods.shift, &ctx.text, px);
            return Reply::redraw();
        }

        if let Some(r) = lay.toolbar {
            let fit = crate::window::toolbar_fit(self, r, ctx);
            if let Some(more) = fit.more.filter(|m| m.contains(x, y)) {
                return self.toolbar_more(&fit, more, ctx);
            }
            if let Some((i, part)) =
                toolbar::hit_part(&self.toolbar, &fit.rects, x, y, &ctx.theme.controls())
            {
                return self.toolbar_press(i, part, fit.rects[i], ctx);
            }
            if r.contains(x, y) {
                return Reply::none();
            }
        }

        if let Some(r) = lay.address {
            let al = addressbar::layout(&self.address, &ctx.text, px, r, &ctx.theme.controls());
            let hit = addressbar::hit(&self.address, &al, x, y);
            if hit != addressbar::Hit::Nothing {
                self.focus = Focus::Address;
                let at = ctx.theme.metrics.click(x, y, time);
                let ev = (self.address).click(hit, at, mods.shift, &al, &ctx.text, px);
                return self.address_event(ev, ctx);
            }
            if r.contains(x, y) {
                return Reply::none();
            }
        }

        if let Some(bl) = &lay.bar {
            match explorerbar::hit(bl, x, y) {
                explorerbar::Hit::Close => {
                    return self.run(Command::ToggleLayout(LayoutPart::Folders), ctx);
                }
                explorerbar::Hit::Splitter => {
                    self.dragging = Some(x - bl.splitter.x);
                    return Reply::redraw();
                }
                explorerbar::Hit::Body => {
                    let Some(frame) = lay.tree else {
                        return Reply::none();
                    };
                    self.focus = Focus::Tree;
                    let tl =
                        treeview::layout(&self.tree, &ctx.text, px, frame, &ctx.theme.controls());
                    match self.tree.hit(&tl, x, y) {
                        treeview::Hit::Expander(i) => {
                            // Closing the folder over the view picks it and leaves the view:
                            // going there would open its node again.
                            if let Some(p) = self.tree.toggle(i, &tl).fill {
                                self.fill_node(p, ctx);
                            }
                        }
                        // Held there, the finger opens the row's menu instead.
                        treeview::Hit::Row(i) if ctx.finger => {
                            self.finger_row =
                                self.tree.node(&self.tree.visible()[i].path).map(|n| n.id);
                        }
                        treeview::Hit::Row(i) => return self.open_row(i, ctx),
                        treeview::Hit::VBar(bar) => {
                            match self.tree_thumb.press(Axis::Vertical, bar) {
                                Press::Grab => return Reply::none(),
                                by => self.tree.bar_by(Axis::Vertical, by, &tl),
                            };
                        }
                        treeview::Hit::HBar(bar) => {
                            match self.tree_thumb.press(Axis::Horizontal, bar) {
                                Press::Grab => return Reply::none(),
                                by => self.tree.bar_by(Axis::Horizontal, by, &tl),
                            };
                        }
                        _ => {}
                    }
                    return Reply::redraw();
                }
                explorerbar::Hit::Nothing => {}
            }
        }

        if let Some(r) = lay.tasks
            && r.contains(x, y)
        {
            let tl = taskpane::layout(&self.taskpane, &ctx.text, px, r, &ctx.theme.controls());
            let hit = taskpane::hit(&tl, x, y);
            let ev = self.taskpane.click(hit, &tl);
            return self.taskpane_event(ev, ctx);
        }

        if lay.view.contains(x, y) {
            self.focus = Focus::View;
            if let Some(i) = self.on_note_button(x, y, ctx)
                && let Some(note) = &mut self.sv.note
            {
                note.button.press(Some(i), false);
                return Reply::redraw();
            }
            let sl = self.view_layout(lay.view, ctx);
            let hit = shellview::hit(&self.sv, &sl, x, y, &ctx.text, px);
            if let Some((i, _)) = self.sv.edit.clone() {
                if shellview::rename_rect(&self.sv, &sl, i, &ctx.text, px)
                    .is_some_and(|r| r.contains(x, y))
                {
                    return match shellview::edit_index_at(&self.sv, &sl, x, y, &ctx.text, px) {
                        Some(at) => self.press_rename_at(at, x, y, time, mods.shift, ctx),
                        None => Reply::redraw(),
                    };
                }
                return self.end_rename((x, y), ctx, again);
            }
            match hit {
                shellview::Hit::Entry(i) => {
                    return self.press_entry(i, (x, y), time, mods, sl.cells.get(i).copied(), ctx);
                }
                shellview::Hit::Background => {
                    // The keyboard stays on its entry; the selection and the Shift anchor go.
                    self.sv.selection.placed = false;
                    if !mods.ctrl {
                        self.sv.selection.set.clear();
                        self.sv.selection.anchor = None;
                    }
                    self.marquee_from =
                        Some(shellview::MarqueeDrag::press(&self.sv, &sl, (x, y), mods.ctrl));
                    self.clicks.reset();
                }
                shellview::Hit::Header(i) => {
                    shellview::press_header(&mut self.sv, i, x);
                    return Reply::redraw();
                }
                shellview::Hit::Divider(i) => {
                    if self.divider_clicks.press(i, ctx.theme.metrics.click(x, y, time)) {
                        return Reply::redraw_if(self.fit_column(i, ctx));
                    }
                    let width = self.sv.columns.get(i).map_or(0, |c| c.width);
                    self.resizing = Some((i, x, width));
                    return Reply::none();
                }
                shellview::Hit::VBar(bar) => match self.thumb.press(Axis::Vertical, bar) {
                    Press::Grab => return Reply::none(),
                    by => _ = shellview::bar_by(&mut self.sv, Axis::Vertical, by, &sl),
                },
                shellview::Hit::HBar(bar) => match self.thumb.press(Axis::Horizontal, bar) {
                    Press::Grab => return Reply::none(),
                    by => _ = shellview::bar_by(&mut self.sv, Axis::Horizontal, by, &sl),
                },
                _ => {}
            }
            self.refresh_chrome(ctx);
            return Reply::redraw();
        }
        Reply::none()
    }
    fn toolbar_press(&mut self, i: usize, part: toolbar::Part, rect: Rect, ctx: &mut Ctx) -> Reply {
        self.toolbar.pressed = Some(i);
        let id = match &self.toolbar.items[i] {
            toolbar::Item::Button { id, .. } | toolbar::Item::DropButton { id, .. } => *id,
            toolbar::Item::Separator => return Reply::none(),
        };
        if part == toolbar::Part::Drop {
            let at = (rect.x, rect.bottom());
            let menu = match id {
                toolbar::VIEWS => menus::views_menu(self.sv.mode, &menus::no_glyphs),
                toolbar::BACK | toolbar::FORWARD => {
                    let mut m = Menu::default();
                    let rows =
                        if id == toolbar::BACK { self.back_rows() } else { self.place_rows(1) };
                    for (title, cmd) in rows {
                        m.row(reprisekit::controls::menu::MenuItem::entry(title), cmd);
                    }
                    m
                }
                _ => return Reply::redraw(),
            };
            if menu.items().is_empty() {
                return Reply::redraw();
            }
            let popup = Popup::new(at, menu, ctx, false).for_tool(toolbar::Hit::Item(i));
            self.popup = Some(popup);
            return Reply::redraw();
        }
        let mut reply = self.run(self.button_command(id), ctx);
        reply.redraw = true;
        reply
    }

    fn button_command(&self, id: &str) -> Command {
        match id {
            toolbar::BACK => Command::Back,
            toolbar::FORWARD => Command::Forward,
            toolbar::UP => Command::Up,
            toolbar::FOLDERS => Command::ToggleLayout(LayoutPart::Folders),
            toolbar::VIEWS => Command::Mode(self.sv.mode.next()),
            _ => Command::Nothing,
        }
    }

    fn toolbar_more(&mut self, fit: &toolbar::Fit, more: Rect, ctx: &mut Ctx) -> Reply {
        let menu = self.toolbar_more_menu(fit);
        let popup = Popup::new((more.x, more.bottom()), menu, ctx, false);
        self.popup = Some(popup.for_tool(toolbar::Hit::More));
        Reply::redraw()
    }

    /// The toolbar part at `(x, y)` that drops a menu: the », or a button's drop part as
    /// `Hit::Item`.
    fn toolbar_drop_at(&self, x: i32, y: i32, ctx: &Ctx) -> Option<toolbar::Hit> {
        let fit = crate::window::toolbar_fit(self, self.layout(ctx).toolbar?, ctx);
        if fit.more.is_some_and(|m| m.contains(x, y)) {
            return Some(toolbar::Hit::More);
        }
        let cm = ctx.theme.controls();
        match toolbar::hit_part(&self.toolbar, &fit.rects, x, y, &cm)? {
            (i, toolbar::Part::Drop) => Some(toolbar::Hit::Item(i)),
            _ => None,
        }
    }

    /// A row for each button `fit` folded, live as the button is.
    pub(crate) fn toolbar_more_menu(&self, fit: &toolbar::Fit) -> Menu {
        let tb = &self.toolbar;
        let mut m = Menu::default();
        for i in fit.folded(tb) {
            let (toolbar::Item::Button { id, enabled, .. }
            | toolbar::Item::DropButton { id, enabled, .. }) = &tb.items[i]
            else {
                continue;
            };
            let name = toolbar::name(tb, i, &[]).unwrap_or_default();
            let item = MenuItem::item(&reprisekit::text::escape_mnemonic(&name)).enabled(*enabled);
            match *id {
                toolbar::VIEWS => m.sub(item, menus::views_menu(self.sv.mode, &menus::no_glyphs)),
                _ => m.row(item.checked(tb.latched == Some(i)), self.button_command(id)),
            }
        }
        m
    }

    pub(crate) fn taskpane_event(&mut self, ev: taskpane::Event, ctx: &mut Ctx) -> Reply {
        match ev {
            taskpane::Event::Toggle(i) => {
                if let Some(s) = self.taskpane.sections.get(i) {
                    self.settings.pane_open.insert(s.title.clone(), s.open);
                    self.settings_dirty = true;
                }
                Reply::redraw()
            }
            taskpane::Event::Row(i, j) => {
                let cmd = self
                    .pane_cmds
                    .get(i)
                    .and_then(|rows| rows.get(j))
                    .cloned()
                    .unwrap_or(Command::Nothing);
                self.run(cmd, ctx)
            }
            taskpane::Event::None => Reply::none(),
            taskpane::Event::Redraw => Reply::redraw(),
        }
    }

    /// On an item, the empty view or a folder of the tree, with no menu or name box open.
    pub(crate) fn hold_opens_menu(&self, (x, y): (i32, i32), ctx: &Ctx) -> bool {
        if self.popup.is_some() || self.renaming() {
            return false;
        }
        let (lay, px) = (self.layout(ctx), ctx.theme.fonts.size_px);
        if lay.view.contains(x, y) {
            let hit =
                shellview::hit(&self.sv, &self.view_layout(lay.view, ctx), x, y, &ctx.text, px);
            return matches!(hit, shellview::Hit::Entry(_) | shellview::Hit::Background);
        }
        let (Some(bl), Some(frame)) = (&lay.bar, lay.tree) else {
            return false;
        };
        let tl = treeview::layout(&self.tree, &ctx.text, px, frame, &ctx.theme.controls());
        bl.body.contains(x, y) && matches!(self.tree.hit(&tl, x, y), treeview::Hit::Row(_))
    }

    /// Picks row `i` of the Folders tree and goes to its folder.
    fn open_row(&mut self, i: usize, ctx: &mut Ctx) -> Reply {
        let filled = self.tree_layout(ctx).and_then(|tl| self.tree.click_row(i, &tl));
        if let Some(p) = filled {
            self.fill_node(p, ctx);
        }
        match self.tree.selected.clone().and_then(|p| self.place_of(&p)) {
            Some(p) if p != self.place => self.go(p, ctx),
            _ => Reply::redraw(),
        }
    }

    fn right_press(&mut self, x: i32, y: i32, ctx: &mut Ctx) -> Reply {
        self.popup = None;
        if let Some(reply) = self.address_press_outside(x, y, ctx) {
            return reply;
        }
        let lay = self.layout(ctx);
        let px = ctx.theme.fonts.size_px;
        // A right-click in the rename box moves its caret unless it lands in the selection, and
        // leaves it to the edit menu.
        if self.renaming() {
            let at = self.rename_index_at(x, y, ctx);
            return match (at, self.rename_edit_mut()) {
                (Some(at), Some(ed)) => {
                    ed.press_for_menu(at);
                    Reply::redraw()
                }
                _ => self.end_rename((x, y), ctx, |ex, ctx| ex.right_press(x, y, ctx)),
            };
        }
        if let Some(r) = lay.address {
            let al = addressbar::layout(&self.address, &ctx.text, px, r, &ctx.theme.controls());
            let hit = addressbar::hit(&self.address, &al, x, y);
            if self.address.right_press(hit, x, &al, &ctx.text, px) != addressbar::Event::None {
                self.focus = Focus::Address;
                return Reply::redraw();
            }
        }
        if lay.view.contains(x, y) {
            self.focus = Focus::View;
            let sl = self.view_layout(lay.view, ctx);
            let hit = shellview::hit(&self.sv, &sl, x, y, &ctx.text, px);
            if let shellview::Hit::Header(col) | shellview::Hit::Divider(col) = hit {
                let menu =
                    crate::menus::header_menu(&self.header_rows(), col, self.folder_columns());
                self.popup = Some(Popup::new((x, y), menu, ctx, false));
                return Reply::redraw();
            }
            if let shellview::Hit::Entry(i) = hit {
                // An entry's menu waits for the release: the same press starts a right drag.
                // The selection follows the press, and an entry already in it keeps the rest.
                if !self.sv.selection.set.contains(&i) {
                    self.sv.selection.set_only(Some(i));
                    self.refresh_chrome(ctx);
                }
                let armed =
                    sl.cells.get(i).is_some() && self.arm_drag(i, BTN_RIGHT, x, y).is_some();
                // Without an armed drag nothing waits for the release, so the menu opens now. A
                // drag left by a press whose release never came goes too.
                if !armed {
                    self.drag = None;
                    return self.entry_menu_at(i, (x, y), ctx, false);
                }
                return Reply::redraw();
            }
            return self.item_menu_at(x, y, ctx);
        }
        if let (Some(bl), Some(frame)) = (&lay.bar, lay.tree)
            && bl.body.contains(x, y)
        {
            self.focus = Focus::Tree;
            let tl = treeview::layout(&self.tree, &ctx.text, px, frame, &ctx.theme.controls());
            let (treeview::Hit::Row(i) | treeview::Hit::Expander(i)) = self.tree.hit(&tl, x, y)
            else {
                return Reply::redraw();
            };
            self.tree.select(i, &tl);
            return self.open_node_menu((x, y), false, ctx);
        }
        Reply::none()
    }

    /// Goes on with `press` after the rename that it ends, unless the rename raised a box. Where
    /// the rows moved, it only picks what was under `at`, or opens the tree's folder.
    fn end_rename(
        &mut self,
        at: (i32, i32),
        ctx: &mut Ctx,
        press: impl FnOnce(&mut Explorer, &mut Ctx) -> Reply,
    ) -> Reply {
        let Some(mut on) = self.pressed(at, ctx) else {
            return self.commit_rename(ctx);
        };
        let (boxes, shown) = (self.dialogs.len(), self.place.path());
        let renamed = self.commit_rename(ctx);
        // Behind the work of a paste it is not up yet.
        if self.dialogs.len() > boxes {
            return renamed;
        }
        self.touches += 1;
        // The tree's box may have renamed the folder shown.
        if let Pressed::View(Some(path)) = &mut on
            && let Some((from, to)) = shown.zip(self.place.path())
            && let Some(now) = reprisefs::names::renamed_path(path, &from, &to)
        {
            *path = now;
        }
        if self.pressed(at, ctx).as_ref() == Some(&on) {
            return renamed.and(press(self, ctx));
        }
        match on {
            Pressed::View(entry) => {
                self.focus = Focus::View;
                self.select_paths(entry.as_slice());
            }
            Pressed::Node(id) => {
                self.focus = Focus::Tree;
                // A pick alone goes back to the folder shown once the tree is filled again.
                if let Some(place) = self.tree.path_to(id).and_then(|p| self.place_of(&p)) {
                    return renamed.and(self.go(place, ctx));
                }
            }
        }
        self.refresh_chrome(ctx);
        renamed
    }

    /// None on the entry in the rename box too, which its rename selects.
    fn pressed(&self, (x, y): (i32, i32), ctx: &Ctx) -> Option<Pressed> {
        let sl = self.view_layout(self.layout(ctx).view, ctx);
        match shellview::hit(&self.sv, &sl, x, y, &ctx.text, ctx.theme.fonts.size_px) {
            shellview::Hit::Entry(i) if self.rename_box() == Some(RenameBox::List(i)) => None,
            shellview::Hit::Entry(i) => Some(Pressed::View(Some(self.items.get(i)?.path.clone()))),
            shellview::Hit::Background => Some(Pressed::View(None)),
            shellview::Hit::Nothing => match self.tree.hit(&self.tree_layout(ctx)?, x, y) {
                treeview::Hit::Row(i) => {
                    Some(Pressed::Node(self.tree.node(&self.tree.visible()[i].path)?.id))
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn press_rename_at(
        &mut self,
        at: usize,
        x: i32,
        y: i32,
        time: u32,
        shift: bool,
        ctx: &Ctx,
    ) -> Reply {
        let mut press = self.rename_press;
        if let Some(ed) = self.rename_edit_mut() {
            press.press(ed, at, ctx.theme.metrics.click(x, y, time), shift);
        }
        self.rename_press = press;
        self.field_changed(self.field_rects(ctx), ctx)
    }

    fn drag_rename(&mut self, x: i32, y: i32, ctx: &Ctx) -> Reply {
        // The list's box takes the byte nearest the pointer, off the box too.
        let at = match self.rename_box() {
            Some(RenameBox::List(_)) => {
                let sl = self.view_layout(self.layout(ctx).view, ctx);
                let px = ctx.theme.fonts.size_px;
                shellview::edit_index_at(&self.sv, &sl, x, y, &ctx.text, px)
            }
            _ => self.rename_index_at(x, y, ctx),
        };
        let press = self.rename_press;
        let moved = match (at, self.rename_edit_mut()) {
            (Some(at), Some(ed)) => press.motion(ed, at),
            _ => false,
        };
        if moved { self.field_changed(self.field_rects(ctx), ctx) } else { Reply::none() }
    }

    /// `None` while no press on the address or the search field is held.
    fn sweep_field(&mut self, x: i32, ctx: &Ctx) -> Option<Reply> {
        let px = ctx.theme.fonts.size_px;
        let moved = if self.address.press.holding() {
            let al = self.address_layout(ctx)?;
            self.address.sweep(x, &al, &ctx.text, px)?
        } else if self.navrow.search.press.holding() {
            let inner = match self.shell_layout(ctx) {
                Some(sl) => searchfield::nav_text(sl.row.search, ctx.theme.controls().text),
                None => searchfield::inner(crate::window::search_field(self, ctx)?, 1),
            };
            self.navrow.search.sweep(inner, x, &ctx.text, px)?
        } else {
            return None;
        };
        let reply =
            if moved { self.field_changed(self.field_rects(ctx), ctx) } else { Reply::none() };
        Some(Reply { pointer: Shape::Text, ..reply })
    }

    fn motion(&mut self, x: i32, y: i32, ctx: &mut Ctx) -> Reply {
        if let Some(reply) = self.sweep_field(x, ctx) {
            return reply;
        }
        let pointer = self.shape_at(x, y, ctx);
        // A title held for a move follows the pointer over the tab strip too.
        if self.sv.moving.is_some_and(|m| m.live) {
            return Reply { pointer, ..self.motion_off_strip(x, y, ctx) };
        }
        let lit = match self.tab_strip_motion(x, y, ctx) {
            Ok(reply) => return Reply { pointer, ..reply },
            Err(lit) => lit,
        };
        let reply = self.motion_off_strip(x, y, ctx);
        Reply { redraw: reply.redraw || lit, pointer, ..reply }
    }

    /// The held marquee reaches to `at`, None for where it was once the view scrolled under it. It
    /// asks for ticks while the pointer is past the rows' edge ([`Explorer::marquee_tick`]).
    fn marquee_to(&mut self, at: Option<(i32, i32)>, ctx: &mut Ctx) -> Option<Reply> {
        let mut m = self.marquee_from.take()?;
        let sl = self.view_layout(self.layout(ctx).view, ctx);
        let before = self.sv.selection.set.clone();
        let (text, px) = (&ctx.text, ctx.theme.fonts.size_px);
        let redraw = match at {
            Some(at) => m.motion(&mut self.sv, &sl, at, text, px),
            None => m.follow(&mut self.sv, &sl, text, px),
        };
        let tick = m.edge(&self.sv, &sl).is_some();
        self.marquee_from = Some(m);
        if self.sv.selection.set != before {
            self.refresh_chrome(ctx);
        }
        Some(Reply { redraw, tick, ..Reply::none() })
    }

    pub(crate) fn marquee_tick(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let m = self.marquee_from.take()?;
        let sl = self.view_layout(self.layout(ctx).view, ctx);
        let scrolled = m.scroll_step(&mut self.sv, &sl);
        self.marquee_from = Some(m);
        scrolled.then(|| self.marquee_to(None, ctx)).flatten()
    }

    /// A context menu or one of the menu bar's: nothing under it lights.
    pub(crate) fn menu_open(&self) -> bool {
        self.popup.is_some() || self.bar.open.is_some()
    }

    /// A held splitter or column edge keeps its arrow through the drag.
    pub(crate) fn shape_at(&self, x: i32, y: i32, ctx: &Ctx) -> Shape {
        if self.dragging.is_some()
            || self.navrow.splitting.is_some()
            || self.resizing.is_some()
            || self.on_pane_divider(x, y, ctx)
        {
            return Shape::ColResize;
        }
        if self.menu_open() || self.drag.is_some() {
            return Shape::Default;
        }
        let px = ctx.theme.fonts.size_px;
        if let Some(shape) = self.nav_row_shape(x, y, ctx) {
            return shape;
        }
        if crate::window::search_field(self, ctx).is_some_and(|f| f.contains(x, y)) {
            return Shape::Text;
        }
        if self.rename_index_at(x, y, ctx).is_some() {
            return Shape::Text;
        }
        let lay = self.layout(ctx);
        if let Some(r) = lay.address.filter(|r| r.contains(x, y)) {
            let al = addressbar::layout(&self.address, &ctx.text, px, r, &ctx.theme.controls());
            return addressbar::hit(&self.address, &al, x, y).shape(&self.address);
        }
        if let Some(bl) = &lay.bar {
            let hit = explorerbar::hit(bl, x, y);
            if hit != explorerbar::Hit::Nothing {
                return hit.shape();
            }
        }
        if !lay.view.contains(x, y) {
            return Shape::Default;
        }
        let sl = self.view_layout(lay.view, ctx);
        shellview::cell_hit(&self.sv, &sl, x, y).shape()
    }

    fn motion_off_strip(&mut self, x: i32, y: i32, ctx: &mut Ctx) -> Reply {
        if self.drag.is_some() {
            return self.drag_motion(x, y, ctx);
        }
        if self.rename_press.holding() {
            return self.drag_rename(x, y, ctx);
        }
        // While something holds the pointer only a held bar part follows it: no other surface
        // lights under a grab.
        let grab = self.thumb.holding()
            || self.tree_thumb.holding()
            || self.taskpane.bar.holding()
            || self.marquee_from.is_some()
            || self.resizing.is_some()
            || self.dragging.is_some()
            || self.navrow.splitting.is_some()
            || self.sv.moving.is_some_and(|m| m.live);
        let held = self.tree.bars.holding() || self.sv.bars.holding() || self.sv.header.holding();
        let was = self.sv.lights();
        let (tree, view) = self.bars_at(x, y, ctx);
        let free = !grab && !held;
        let tree_lit = (free || self.tree.bars.holding()) && self.tree.bars.motion(tree);
        let view_lit = (free || self.sv.bars.holding()) && self.sv.bars.motion(view);
        let column = self.header_at(x, y, ctx);
        let head_held = self.sv.header.holding();
        let head_lit = (free || head_held) && self.sv.header.motion(column);
        let view_bars = (view_lit && ctx.styled()) || (head_lit && (head_held || ctx.styled()));
        let hot = self.tree_hover(free, x, y, ctx);
        let view_hot = self.view_hover(free, x, y, ctx);
        let mut reply = self.hover_motion(x, y, ctx);
        if reply.redraw {
            return reply;
        }
        let lay = self.layout(ctx);
        if (tree_lit && ctx.styled()) || hot {
            reply.changed.extend(lay.tree);
        }
        if view_bars || view_hot {
            (reply.changed).extend(self.sv.relit(&self.view_layout(lay.view, ctx), was));
        }
        reply
    }

    /// The navigation pane's expanders fade in while the pointer is over the pane or the pane
    /// has the keyboard, and out after: whether they changed and whether they still fade (a tick).
    pub(crate) fn nav_fade(&mut self) -> (bool, bool) {
        if self.tree.style != treeview::Style::Nav {
            return (false, false);
        }
        let shown = self.tree.over.inside || self.focus == Focus::Tree;
        let was = self.tree.expanders.level();
        let now = std::time::Instant::now();
        let fading = self.tree.show_expanders(shown, now).is_some();
        (self.tree.expanders.level() != was, fading)
    }

    /// True when what draws changed.
    fn tree_hover(&mut self, free: bool, x: i32, y: i32, ctx: &Ctx) -> bool {
        let frame = self.layout(ctx).tree;
        match frame {
            Some(frame) if free && !self.menu_open() => {
                let px = ctx.theme.fonts.size_px;
                let cm = ctx.theme.controls();
                let tl = treeview::layout(&self.tree, &ctx.text, px, frame, &cm);
                self.tree.hover(&tl, &ctx.text, px, x, y)
            }
            _ => self.tree.unhover(),
        }
    }

    /// True when what draws changed.
    fn view_hover(&mut self, free: bool, x: i32, y: i32, ctx: &Ctx) -> bool {
        let on = self.on_note_button(x, y, ctx);
        let note = (self.sv.note.as_mut()).is_some_and(|n| n.button.motion(on));
        note | self.entry_hover(free, x, y, ctx)
    }

    /// Only under a look that boxes its items. True when what draws changed.
    fn entry_hover(&mut self, free: bool, x: i32, y: i32, ctx: &Ctx) -> bool {
        if !free || self.menu_open() || !item::boxed(&ctx.theme.paint()) {
            return self.sv.unhover();
        }
        let frame = self.layout(ctx).view;
        let sl = self.view_layout(frame, ctx);
        self.sv.hover(&sl, x, y, &ctx.text, ctx.theme.fonts.size_px)
    }

    /// Whether a scroll bar's arrow is held, which [`Explorer::bars_tick`] repeats.
    pub(crate) fn arrow_held(&self) -> bool {
        let pane = self.pane.as_ref().is_some_and(|p| p.qv.ticking());
        pane || self.thumb.ticking() || self.tree_thumb.ticking() || self.taskpane.bar.ticking()
    }

    pub(crate) fn bars_tick(&mut self, now: Instant, ctx: &mut Ctx) -> Reply {
        if let Some((axis, hit)) = self.thumb.tick(now, self.sv.bars.lit()) {
            let frame = self.layout(ctx).view;
            let sl = self.view_layout(frame, ctx);
            let was = self.sv.place(&sl);
            shellview::bar_by(&mut self.sv, axis, Press::of(hit), &sl);
            return self.view_moved(was, ctx);
        }
        let (px, cm) = (ctx.theme.fonts.size_px, ctx.theme.controls());
        let lay = self.layout(ctx);
        if let Some(r) = lay.tasks.filter(|_| self.taskpane.bar.ticking()) {
            let tl = taskpane::layout(&self.taskpane, &ctx.text, px, r, &cm);
            return Reply::redraw_if(self.taskpane.tick(now, &tl));
        }
        if let Some(frame) = lay.tree
            && let Some((axis, hit)) = self.tree_thumb.tick(now, self.tree.bars.lit())
        {
            let tl = treeview::layout(&self.tree, &ctx.text, px, frame, &cm);
            return tree_scrolled(self.tree.bar_by(axis, Press::of(hit), &tl), frame);
        }
        Reply::redraw_if(self.pane_tick(now, ctx))
    }

    /// The folder tree's and the view's part, each `None` off its bars or under an open menu.
    fn bars_at(&self, x: i32, y: i32, ctx: &Ctx) -> (Option<BarPart>, Option<BarPart>) {
        if self.menu_open() {
            return (None, None);
        }
        let on = |r: Option<Rect>| r.is_some_and(|r| r.contains(x, y));
        let lay = self.layout(ctx);
        let tree = lay.tree.filter(|r| r.contains(x, y)).and_then(|frame| {
            let px = ctx.theme.fonts.size_px;
            let cm = ctx.theme.controls();
            let tl = treeview::layout(&self.tree, &ctx.text, px, frame, &cm);
            (on(tl.scrollbar) || on(tl.hscroll)).then(|| self.tree.hit(&tl, x, y).bar()).flatten()
        });
        let view = lay.view.contains(x, y).then(|| {
            let sl = self.view_layout(lay.view, ctx);
            (on(sl.vscroll) || on(sl.hscroll))
                .then(|| shellview::cell_hit(&self.sv, &sl, x, y).bar())
                .flatten()
        });
        (tree, view.flatten())
    }

    /// The Details header column under (`x`, `y`), which a press holds in every look and the
    /// pointer lights in a styled one; `None` elsewhere or with a menu open.
    fn header_at(&self, x: i32, y: i32, ctx: &Ctx) -> Option<usize> {
        if self.menu_open() || self.sv.mode != shellview::Mode::Details {
            return None;
        }
        let lay = self.layout(ctx);
        if !lay.view.contains(x, y) {
            return None;
        }
        let sl = self.view_layout(lay.view, ctx);
        match shellview::cell_hit(&self.sv, &sl, x, y) {
            shellview::Hit::Header(i) => Some(i),
            _ => None,
        }
    }

    fn hover_motion(&mut self, x: i32, y: i32, ctx: &mut Ctx) -> Reply {
        if self.thumb.holding() {
            let frame = self.layout(ctx).view;
            let sl = self.view_layout(frame, ctx);
            let was = self.sv.place(&sl);
            match (self.thumb.grab(Axis::Vertical), self.thumb.grab(Axis::Horizontal)) {
                (Some(grab), _) => _ = shellview::drag_thumb(&mut self.sv, y, grab, &sl),
                (_, Some(grab)) => _ = shellview::drag_hthumb(&mut self.sv, x, grab, &sl),
                _ => {}
            }
            return self.view_moved(was, ctx);
        }
        if self.tree_thumb.holding() {
            let Some(frame) = self.layout(ctx).tree else {
                return Reply::none();
            };
            let px = ctx.theme.fonts.size_px;
            let tl = treeview::layout(&self.tree, &ctx.text, px, frame, &ctx.theme.controls());
            return tree_scrolled(self.tree.drag_bar(&self.tree_thumb, (x, y), &tl), frame);
        }
        if self.taskpane.bar.holding() {
            let lay = self.layout(ctx);
            let redraw = self.hover_tasks(x, y, &lay, ctx);
            return Reply { redraw, ..Reply::none() };
        }
        if let Some((col, from, width)) = self.resizing {
            let u = ctx.theme.controls().text;
            return Reply::redraw_if(shellview::resize_column(
                &mut self.sv,
                col,
                width,
                x - from,
                u,
            ));
        }
        if self.sv.moving.is_some() {
            let frame = self.layout(ctx).view;
            let sl = self.view_layout(frame, ctx);
            let drawn = shellview::drag_header(&mut self.sv, &sl, x);
            if self.sv.moving.is_some_and(|m| m.live) {
                return Reply::redraw_if(drawn);
            }
        }
        if let Some(reply) = self.marquee_to(Some((x, y)), ctx) {
            return reply;
        }
        if let Some(reply) = self.pane_drag_to(x, ctx) {
            return reply;
        }
        if let Some(reply) = self.nav_splitter_drag(x, ctx) {
            return reply;
        }
        if self.pane_motion(x, y, ctx) {
            return Reply::redraw();
        }
        if let Some(grab) = self.dragging {
            let u = ctx.theme.controls().text;
            let widest = match self.shell_on {
                // The view keeps at least 200 px, the width the task pane would have taken.
                true => {
                    let sl = self.shell_layout(ctx);
                    let preview = sl.and_then(|sl| sl.preview).map_or(0, |r| r.width);
                    u.within(ctx.size.0 - explorerbar::NAV_DIVIDER_W - preview - 200)
                }
                false => u.within(crate::window::bar_max_w(ctx.size.0, u)),
            };
            let width =
                u.within(x - grab).clamp(explorerbar::MIN_W, widest.max(explorerbar::MIN_W));
            let held = match self.shell_on {
                true => &mut self.settings.nav_width,
                false => &mut self.explorer_bar.width,
            };
            if width != *held {
                *held = width;
                return Reply::redraw();
            }
            return Reply::none();
        }
        if self.popup.is_some() {
            let Some(p) = self.popup.as_mut() else {
                return Reply::none();
            };
            return Reply::redraw_if(p.motion(x, y, ctx));
        }
        let lay = self.layout(ctx);
        let px = ctx.theme.fonts.size_px;
        if self.bar.open.is_some() {
            let ml = self.bar_layout(ctx);
            let redraw = self.bar.motion(x, y, &ml, &ctx.text, &ctx.theme);
            return Reply { redraw, ..Reply::none() };
        }
        // The terms list lights the row under the pointer, and nothing under the list lights.
        let (on_terms, terms_lit) = self.terms_hover(x, y, ctx);
        if on_terms {
            return Reply::redraw_if(terms_lit);
        }
        // The open list lights the row under the pointer, and nothing else lights under it.
        if self.address.combo.open.is_some() {
            let lit = self.address_layout(ctx).is_some_and(|al| {
                let hit = addressbar::hit(&self.address, &al, x, y);
                self.address.hover(hit)
            });
            return Reply::redraw_if(lit);
        }
        let mut dirty = terms_lit;
        // The completion list lights the row under the pointer, and nothing under that row lights.
        if self.address.combo.completing()
            && let Some(al) = self.address_layout(ctx)
        {
            let hit = addressbar::hit(&self.address, &al, x, y);
            dirty = self.address.hover(hit);
            if let addressbar::Hit::Completion(_) = hit {
                return Reply::redraw_if(dirty);
            }
        }
        dirty |= self.nav_row_hover(x, y, ctx);
        let ml = self.bar_layout(ctx);
        dirty |= self.bar_shown(ctx) && self.bar.hover(x, y, &ml) && ctx.styled();
        dirty |= self.hover_view(x, y, &lay, ctx);
        if let Some(r) = lay.toolbar {
            let on = crate::window::toolbar_fit(self, r, ctx).hit(&self.toolbar, x, y);
            let hot = (on.and_then(toolbar::Hit::item), on == Some(toolbar::Hit::More));
            if (self.toolbar.hot, self.toolbar.more_hot) != hot {
                (self.toolbar.hot, self.toolbar.more_hot) = hot;
                dirty = true;
            }
        }
        if let Some(r) = lay.address {
            let al = addressbar::layout(&self.address, &ctx.text, px, r, &ctx.theme.controls());
            let go = matches!(addressbar::hit(&self.address, &al, x, y), addressbar::Hit::Go);
            if self.address.go_hot != go {
                self.address.go_hot = go;
                dirty = true;
            }
        }
        dirty |= self.hover_tasks(x, y, &lay, ctx);
        if let Some(bl) = &lay.bar {
            let close = matches!(explorerbar::hit(bl, x, y), explorerbar::Hit::Close);
            if self.explorer_bar.hot_close != close {
                self.explorer_bar.hot_close = close;
                dirty = true;
            }
        }
        Reply::redraw_if(dirty)
    }

    /// The address field's completion list when it shows under (`x`, `y`): the wheel there
    /// scrolls only the list.
    fn completion_under(&self, x: i32, y: i32, ctx: &Ctx) -> Option<droplist::Layout> {
        let l = self.address_layout(ctx)?.complete?;
        let pc = self.address.combo.complete.as_deref()?;
        (pc.list.is_open() && l.list.contains(x, y)).then_some(l)
    }

    /// A press on a completion row takes the row, anywhere else is
    /// [`addressbar::AddressBar::press_outside`]'s. `Some` when the press goes no further.
    pub(crate) fn address_press_outside(&mut self, x: i32, y: i32, ctx: &mut Ctx) -> Option<Reply> {
        if self.address.combo.open.is_none() && !self.address.combo.completing() {
            self.address.combo.close_completion();
            return None;
        }
        let Some(al) = self.address_layout(ctx) else {
            return self.address.press_outside(addressbar::Hit::Nothing).then(Reply::redraw);
        };
        let hit = addressbar::hit(&self.address, &al, x, y);
        if let addressbar::Hit::Completion(_) = hit {
            self.focus = Focus::Address;
            let at = ctx.theme.metrics.click(x, y, 0);
            let ev = self.address.click(hit, at, false, &al, &ctx.text, ctx.theme.fonts.size_px);
            return Some(self.address_event(ev, ctx));
        }
        self.address.press_outside(hit).then(Reply::redraw)
    }

    /// Whether anything changed.
    fn hover_tasks(&mut self, x: i32, y: i32, lay: &crate::window::Layout, ctx: &Ctx) -> bool {
        let (px, cm) = (ctx.theme.fonts.size_px, ctx.theme.controls());
        lay.tasks.is_some_and(|r| self.taskpane.motion(r, (x, y), &ctx.text, px, &cm))
    }

    /// Ctrl+wheel steps the view through the View menu's modes, a notch at a time, and the scrolls
    /// of its `lines` are dropped. While the pointer holds something, or with a menu open, it
    /// scrolls.
    fn wheel(
        &mut self,
        (x, y): (i32, i32),
        v120: i32,
        lines: (i32, i32),
        ctrl: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        let sizes = ctrl
            && v120 != 0
            && self.address.combo.open.is_none()
            && !self.menu_open()
            && !self.holds_pointer()
            && self.layout(ctx).view.contains(x, y);
        self.wheel_eats = (sizes && lines.0 != 0, sizes && lines.1 != 0);
        if !sizes {
            self.wheel_size = Default::default();
            return Reply::none();
        }
        let notches = self.wheel_size.notches(v120, 0.0);
        let mode = step_mode(self.sv.mode, notches);
        if mode == self.sv.mode {
            return Reply::none();
        }
        self.run(Command::Mode(mode), ctx)
    }

    /// The address bar's open list takes the wheel wherever the pointer is.
    fn scroll(&mut self, x: i32, y: i32, rows: i32, ctx: &mut Ctx) -> Reply {
        // The open list lies over the view. It shows every place, so it
        // has nothing to scroll, and nothing beneath it moves either.
        if self.address.combo.open.is_some() {
            return Reply::redraw_if(self.address.combo.scroll(rows));
        }
        if let Some(l) = self.completion_under(x, y, ctx) {
            return Reply::redraw_if(self.address.combo.wheel_completion(l.rows, rows));
        }
        if let Some(reply) = self.pane_scroll(x, y, rows, ctx) {
            return reply;
        }
        let lay = self.layout(ctx);
        let px = ctx.theme.fonts.size_px;
        if let Some(frame) = lay.tree
            && lay.bar.as_ref().is_some_and(|b| b.body.contains(x, y))
        {
            let tl = treeview::layout(&self.tree, &ctx.text, px, frame, &ctx.theme.controls());
            return tree_scrolled(self.tree.scroll(rows as i64, &tl), frame);
        }
        if let Some(r) = lay.tasks
            && r.contains(x, y)
        {
            let tl = taskpane::layout(&self.taskpane, &ctx.text, px, r, &ctx.theme.controls());
            return Reply::redraw_if(self.taskpane.scroll(rows * 20, &tl));
        }
        if lay.view.contains(x, y) {
            let sl = self.view_layout(lay.view, ctx);
            let was = self.sv.place(&sl);
            shellview::wheel(&mut self.sv, rows, &sl);
            return self.view_moved(was, ctx);
        }
        Reply::none()
    }

    /// What a scroll of the view, and nothing besides, changed in the window since `was`.
    fn view_moved(&mut self, was: shellview::Place, ctx: &mut Ctx) -> Reply {
        let lay = self.layout(ctx);
        let sl = self.view_layout(lay.view, ctx);
        if self.sv.place(&sl) == was {
            return Reply::none();
        }
        if let Some(reply) = self.marquee_to(None, ctx) {
            return reply;
        }
        // These may lie over the view.
        let covered = self.menu_open()
            || self.tip.is_some()
            || self.address.combo.open.is_some()
            || self.address.combo.completing();
        Reply::scrolled(self.sv.scrolled(&sl, &was).filter(|_| !covered).map(|(mut by, rects)| {
            // The panes and the frame are painted over the view's ring.
            by.area = by.area.intersect(&lay.view.inset(FIELD_PAD));
            (by, rects)
        }))
    }

    fn scroll_across(&mut self, x: i32, y: i32, cols: i32, ctx: &mut Ctx) -> Reply {
        if self.address.combo.open.is_some() || self.completion_under(x, y, ctx).is_some() {
            return Reply::none();
        }
        let lay = self.layout(ctx);
        let px = ctx.theme.fonts.size_px;
        if let Some(frame) = lay.tree
            && lay.bar.as_ref().is_some_and(|b| b.body.contains(x, y))
        {
            let tl = treeview::layout(&self.tree, &ctx.text, px, frame, &ctx.theme.controls());
            return tree_scrolled(self.tree.hscroll(cols.saturating_mul(COLUMN_PX), &tl), frame);
        }
        if lay.view.contains(x, y) {
            let sl = self.view_layout(lay.view, ctx);
            let was = self.sv.place(&sl);
            shellview::scroll_across(&mut self.sv, cols, &sl);
            return self.view_moved(was, ctx);
        }
        Reply::none()
    }
}
