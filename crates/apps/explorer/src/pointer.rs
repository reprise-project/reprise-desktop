//! Where a pointer event goes: the chrome from the top layer down (popup, menu
//! bar, toolbar, address bar, Explorer bar, task pane, view). Every branch ends
//! in a [`Command`] and [`Explorer::run`]; nothing changes the model directly.

use crate::commands::{Command, Menu, next_mode, step_mode};
use crate::menus;
use crate::rename::RenameBox;
use crate::window::Popup;
use crate::{BTN_LEFT, BTN_RIGHT, Explorer, Focus};
use repriseapp::{Ctx, PointerInput, Reply};
use reprisekit::classic::widgets::{Axis, ScrollHit};
use reprisekit::controls::addressbar;
use reprisekit::controls::explorerbar;
use reprisekit::controls::menu::{MenuAction, MenuItem};
use reprisekit::controls::menubar::Action;
use reprisekit::controls::pathcomplete;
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

type BarPart = (Axis, ScrollHit);

/// One click of the tree's horizontal scrollbar arrows, in logical px: a little
/// under an indent level.
const HSCROLL_STEP: i32 = 16;

impl Explorer {
    /// A button holds a marquee, an item drag, a splitter, a column's width or place, or a
    /// scrollbar's thumb or part.
    pub(crate) fn holds_pointer(&self) -> bool {
        self.thumb.holding()
            || self.tree_thumb.holding()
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

    /// Abandon a drag in progress, putting back what the press found (drag image
    /// and drop highlight, the selection under a marquee, or the column's width).
    /// `true` when there was one.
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

    /// The release's end of every hold but an item drag's, each where the pointer left it; the
    /// Explorer bar's splitter, the search field's splitter and a column resize keep their widths.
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
        // The Recycle Bin's columns are not the ones the settings
        // keep.
        if self.resizing.take().is_some() && self.folder_columns() {
            (self.settings).keep_widths(&self.sv.fields, &self.sv.columns);
            self.settings_dirty = true;
        }
        self.thumb.release();
        self.tree_thumb.release();
        self.marquee_from = None;
        self.rename_drag = false;
        self.sv.marquee = None;
        self.toolbar.pressed = None;
        self.take_held_resort();
    }

    /// A modal child covers the window, which will not see the release: an armed item drag ends
    /// with no drop, and every other hold lets go where it is.
    pub(crate) fn cancel_pointer(&mut self) {
        self.click_open = None;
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
            PointerInput::Press {
                x,
                y,
                button,
                time,
                mods,
            } => match button {
                BTN_LEFT => {
                    // The scrollbar part or column title under the press stays held until the
                    // release; every look draws a held title, only a styled one a lit bar part.
                    self.nav_press_elsewhere(x, y, ctx);
                    let (tree, view) = self.bars_at(x, y, ctx);
                    let column = self.header_at(x, y, ctx);
                    let bars = self.tree.bars.press_bar(tree) | self.sv.bars.press_bar(view);
                    let lit = (bars && ctx.styled()) | self.sv.header.press(column, false);
                    let reply = self.press(x, y, time, mods, ctx);
                    Reply {
                        redraw: reply.redraw || lit,
                        ..reply
                    }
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
                match opens.and_then(|p| self.index_of(&p)) {
                    Some(i) => {
                        self.sv.selection.set_only(Some(i));
                        reply.and(self.open_selected(ctx))
                    }
                    None => reply,
                }
            }
            PointerInput::Motion { x, y } => {
                self.drop_menu_back();
                self.motion(x, y, ctx)
            }
            PointerInput::Wheel {
                x,
                y,
                v120,
                lines,
                mods,
            } => self.wheel((x, y), v120.1, lines, mods.ctrl, ctx),
            PointerInput::Scroll { .. } if std::mem::take(&mut self.wheel_eats.1) => Reply::none(),
            PointerInput::ScrollAcross { .. } if std::mem::take(&mut self.wheel_eats.0) => {
                Reply::none()
            }
            PointerInput::Scroll { x, y, rows } => self.scroll(x, y, rows, ctx),
            PointerInput::ScrollAcross { x, y, cols } => self.scroll_across(x, y, cols, ctx),
            PointerInput::Leave => {
                // The pointer off the window disarms a drag that never started; a started one
                // is the compositor's.
                self.click_open = None;
                self.cancel_item_drag();
                shellview::cancel_move(&mut self.sv);
                let waits = self.drop_menu_left();
                self.tab_strip_leave();
                (self.toolbar.hot, self.toolbar.more_hot) = (None, false);
                self.nav_row_leave();
                self.bar.leave();
                self.explorer_bar.hot_close = false;
                self.taskpane.hot = None;
                self.taskpane.hot_header = None;
                self.tree.bars.leave();
                self.tree.unhover();
                self.sv.unhover();
                self.sv.bars.leave();
                self.sv.header.leave();
                if let Some(n) = &mut self.sv.note {
                    n.button.leave();
                }
                Reply {
                    tick: waits,
                    ..Reply::redraw()
                }
            }
        }
    }

    /// A thumb button: Back or Forward, as Alt+Left and Alt+Right. An open menu
    /// closes first and an in-place rename commits instead; a drag ignores it.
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
                    return Reply {
                        redraw: true,
                        ..landed
                    };
                }
                _ => return Reply::redraw(),
            }
        }

        self.sync_menus();
        // The Folders tree's rename box takes a press in it; one anywhere else commits it and
        // does nothing more, as the rename may move the tree's rows.
        if matches!(self.rename_box(), Some(RenameBox::Tree(_))) {
            return match self.rename_index_at(x, y, ctx) {
                Some(at) => self.press_rename_at(at, x, y, time, mods.shift, ctx),
                None => self.commit_rename(ctx),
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
        // A click outside the view commits an in-place rename; inside
        // it, the view branch below decides.
        if self.sv.edit.is_some() && !lay.view.contains(x, y) {
            return self.commit_rename(ctx);
        }
        let ml = self.bar_layout(ctx);
        let (m, px) = (ctx.theme.clone(), ctx.theme.fonts.size_px);
        let shown = self.bar_shown(ctx);
        if shown && ml.hit(x, y).is_some() {
            self.fill_bar(ctx);
        }
        let bar = match shown {
            true => self.bar.press(x, y, &ml, &ctx.text, &m, px),
            false => Action::Ignored,
        };
        match bar {
            Action::Chosen { title, path, .. } => {
                let cmd = self.bar_command(title, &path);
                return self.run(cmd, ctx);
            }
            Action::Redraw => return Reply::redraw(),
            Action::Passed => {
                return Reply {
                    redraw: true,
                    ..self.press(x, y, time, mods, ctx)
                };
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
            && searchfield::hit(f, x, y)
        {
            self.focus = Focus::Search;
            (self.navrow.search).click(f, x, mods.shift, &ctx.text, px, 1);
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
                let ev = (self.address).click(hit, x, mods.shift, &al, &ctx.text, px, 1);
                return self.address_event(ev, ctx);
            }
            if r.contains(x, y) {
                return Reply::none();
            }
        }

        if let Some(bl) = &lay.bar {
            match explorerbar::hit(bl, x, y) {
                explorerbar::Hit::Close => return self.run(Command::CloseBar, ctx),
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
                        // A click opens the row as it picks it, and the
                        // view goes there.
                        treeview::Hit::Row(i) => {
                            if let Some(p) = self.tree.click_row(i, &tl) {
                                self.fill_node(p, ctx);
                            }
                            if let Some(p) =
                                self.tree.selected.clone().and_then(|p| self.place_of(&p))
                                && p != self.place
                            {
                                return self.go(p, ctx);
                            }
                        }
                        treeview::Hit::VBar(bar) => {
                            match self.tree_thumb.press(Axis::Vertical, bar) {
                                Press::Grab => return Reply::none(),
                                press => self.tree.scroll(press.by(1, tl.rows as i64), &tl),
                            };
                        }
                        // A deep chain overflows the bar; the tree grows
                        // its own horizontal bar for it.
                        treeview::Hit::HBar(bar) => {
                            let page = tl.body.width as i64;
                            match self.tree_thumb.press(Axis::Horizontal, bar) {
                                Press::Grab => return Reply::none(),
                                press => self
                                    .tree
                                    .hscroll(press.by(HSCROLL_STEP as i64, page) as i32, &tl),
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
            let hit = taskpane::hit(&self.taskpane, &tl, x, y);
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
            // An in-place rename commits on a click anywhere but the box itself.
            if let Some((i, _)) = self.sv.edit.clone() {
                if shellview::rename_rect(&self.sv, &sl, i, &ctx.text, px)
                    .is_some_and(|r| r.contains(x, y))
                {
                    return self.rename_press(&sl, x, y, time, mods.shift, ctx);
                }
                let reply = self.commit_rename(ctx);
                // The listing may have moved under the click; let the
                // next one land on the new layout.
                return reply;
            }
            match hit {
                // The double-click, the selection and the drag this
                // press arms are all `drag::press_entry`'s.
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
                    self.marquee_from = Some(shellview::MarqueeDrag::press(
                        &self.sv,
                        &sl,
                        (x, y),
                        mods.ctrl,
                    ));
                    self.clicks.reset();
                }
                shellview::Hit::Header(i) => {
                    shellview::press_header(&mut self.sv, i, x);
                    return Reply::redraw();
                }
                shellview::Hit::Divider(i) => {
                    if self
                        .divider_clicks
                        .press(i, ctx.theme.metrics.click(x, y, time))
                    {
                        return match self.fit_column(i, ctx) {
                            true => Reply::redraw(),
                            false => Reply::none(),
                        };
                    }
                    let width = self.sv.columns.get(i).map_or(0, |c| c.width);
                    self.resizing = Some((i, x, width));
                    return Reply::none();
                }
                // The view's own steps: a line or a page of whatever
                // the mode scrolls by.
                shellview::Hit::VBar(bar) => match self.thumb.press(Axis::Vertical, bar) {
                    Press::Lines(n) => _ = shellview::scroll(&mut self.sv, n as i32, &sl),
                    Press::Pages(n) => _ = shellview::page(&mut self.sv, n as i32, &sl),
                    Press::Grab => return Reply::none(),
                    Press::Nothing => {}
                },
                shellview::Hit::HBar(bar) => match self.thumb.press(Axis::Horizontal, bar) {
                    Press::Lines(n) => _ = shellview::hstep(&mut self.sv, n as i32, &sl),
                    Press::Pages(n) => _ = shellview::hpage(&mut self.sv, n as i32, &sl),
                    Press::Grab => return Reply::none(),
                    Press::Nothing => {}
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
                toolbar::BACK => {
                    let mut m = Menu::default();
                    for (title, cmd) in self.back_rows() {
                        m.row(reprisekit::controls::menu::MenuItem::entry(title), cmd);
                    }
                    m
                }
                // The Forward drop is Back's mirror: the places ahead, nearest first.
                toolbar::FORWARD => {
                    let mut m = Menu::default();
                    for (n, p) in self.history.forward_list().iter().enumerate() {
                        m.row(
                            reprisekit::controls::menu::MenuItem::entry(self.title_of(p)),
                            Command::GoForward(n + 1),
                        );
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

    /// What a click on the toolbar button `id` runs.
    fn button_command(&self, id: &str) -> Command {
        match id {
            toolbar::BACK => Command::Back,
            toolbar::FORWARD => Command::Forward,
            toolbar::UP => Command::Up,
            toolbar::FOLDERS => Command::ToggleFolders,
            toolbar::VIEWS => Command::Mode(next_mode(self.sv.mode)),
            _ => Command::Nothing,
        }
    }

    /// A press on the toolbar's » at `more`: it drops [`Explorer::toolbar_more_menu`] under it
    /// and shows held while the menu is open ([`Explorer::more_held`]).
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

    /// The » drop: a row for each button `fit` folded, live as the button is, Folders checked
    /// while its pane is open and Views the modes' submenu.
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

    /// A click in the task pane: a chevron collapses its section (remembered by
    /// title), a live row runs its [`crate::pane`] command.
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

    fn right_press(&mut self, x: i32, y: i32, ctx: &mut Ctx) -> Reply {
        self.popup = None;
        if let Some(reply) = self.address_press_outside(x, y, ctx) {
            return reply;
        }
        let lay = self.layout(ctx);
        let px = ctx.theme.fonts.size_px;
        // A right-click in the rename box moves its caret unless it lands in the selection, and
        // leaves it to the edit menu; anywhere else it commits the rename, before the menu it
        // opens sees the new selection.
        if self.renaming() {
            let at = self.rename_index_at(x, y, ctx);
            return match (at, self.rename_edit_mut()) {
                (Some(at), Some(ed)) => {
                    ed.press_for_menu(at);
                    Reply::redraw()
                }
                _ => self.commit_rename(ctx),
            };
        }
        if let Some(r) = lay.address {
            let al = addressbar::layout(&self.address, &ctx.text, px, r, &ctx.theme.controls());
            let hit = addressbar::hit(&self.address, &al, x, y);
            if self.address.right_press(hit, x, &al, &ctx.text, px, 1) != addressbar::Event::None {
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
            if let treeview::Hit::Row(i) = self.tree.hit(&tl, x, y) {
                self.tree.select(i, &tl);
            }
            return self.open_node_menu((x, y), false, ctx);
        }
        Reply::none()
    }

    /// A left press in the rename box: the caret goes to the byte under it (Shift extends) and
    /// the held pointer drag-selects, or a double click selects the word there.
    fn rename_press(
        &mut self,
        sl: &shellview::Layout,
        x: i32,
        y: i32,
        time: u32,
        shift: bool,
        ctx: &Ctx,
    ) -> Reply {
        let px = ctx.theme.fonts.size_px;
        match shellview::edit_index_at(&self.sv, sl, x, y, &ctx.text, px) {
            Some(at) => self.press_rename_at(at, x, y, time, shift, ctx),
            None => Reply::redraw(),
        }
    }

    /// [`Explorer::rename_press`] at byte `at` of the open rename box, the list's or the tree's.
    fn press_rename_at(
        &mut self,
        at: usize,
        x: i32,
        y: i32,
        time: u32,
        shift: bool,
        ctx: &Ctx,
    ) -> Reply {
        let double = self
            .rename_clicks
            .press((), ctx.theme.metrics.click(x, y, time));
        if let Some(ed) = self.rename_edit_mut() {
            if double {
                ed.select_word_at(at);
            } else {
                ed.place(at, shift);
            }
        }
        self.rename_drag = !double;
        Reply::redraw()
    }

    /// The pointer, held since a press in the rename box, extends its selection to the byte
    /// under it.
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
        let moved = match (at, self.rename_edit_mut()) {
            (Some(at), Some(ed)) => ed.place(at, true),
            _ => false,
        };
        if moved {
            Reply::redraw()
        } else {
            Reply::none()
        }
    }

    fn motion(&mut self, x: i32, y: i32, ctx: &mut Ctx) -> Reply {
        let pointer = self.shape_at(x, y, ctx);
        // A title held for a move follows the pointer over the tab strip too.
        if self.sv.moving.is_some_and(|m| m.live) {
            return Reply {
                pointer,
                ..self.motion_off_strip(x, y, ctx)
            };
        }
        let lit = match self.tab_strip_motion(x, y, ctx) {
            Ok(reply) => return Reply { pointer, ..reply },
            Err(lit) => lit,
        };
        let reply = self.motion_off_strip(x, y, ctx);
        Reply {
            redraw: reply.redraw || lit,
            pointer,
            ..reply
        }
    }

    /// The pointer's shape at (`x`, `y`), from the control under it as `press` finds it; a held
    /// splitter or column edge keeps its arrow through the drag.
    pub(crate) fn shape_at(&self, x: i32, y: i32, ctx: &Ctx) -> Shape {
        if self.dragging.is_some()
            || self.navrow.splitting.is_some()
            || self.resizing.is_some()
            || self.on_pane_divider(x, y, ctx)
        {
            return Shape::ColResize;
        }
        if self.popup.is_some() || self.bar.open.is_some() || self.drag.is_some() {
            return Shape::Default;
        }
        let px = ctx.theme.fonts.size_px;
        if let Some(shape) = self.nav_row_shape(x, y, ctx) {
            return shape;
        }
        if crate::window::search_field(self, ctx).is_some_and(|f| searchfield::hit(f, x, y)) {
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
        if self.rename_drag {
            return self.drag_rename(x, y, ctx);
        }
        // While something holds the pointer (a thumb, a marquee, a
        // column or the bar's splitter), only a held bar part follows it:
        // no other surface lights under a grab.
        let grab = self.thumb.holding()
            || self.tree_thumb.holding()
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

    /// The Folders pane's row under the pointer turns hot while nothing is held and
    /// no menu is open. True when that changed what draws.
    fn tree_hover(&mut self, free: bool, x: i32, y: i32, ctx: &Ctx) -> bool {
        let frame = self.layout(ctx).tree;
        match frame {
            Some(frame) if free && self.popup.is_none() => {
                let px = ctx.theme.fonts.size_px;
                let cm = ctx.theme.controls();
                let tl = treeview::layout(&self.tree, &ctx.text, px, frame, &cm);
                self.tree.hover(&tl, &ctx.text, px, x, y)
            }
            _ => self.tree.unhover(),
        }
    }

    /// The view's note button and entry under the pointer turn hot. True when that changed what
    /// draws.
    fn view_hover(&mut self, free: bool, x: i32, y: i32, ctx: &Ctx) -> bool {
        let on = self.on_note_button(x, y, ctx);
        let note = (self.sv.note.as_mut()).is_some_and(|n| n.button.motion(on));
        note | self.entry_hover(free, x, y, ctx)
    }

    /// The view's entry under the pointer turns hot while nothing is held and no
    /// menu is open, under a look that boxes its items. True when that changed what
    /// draws.
    fn entry_hover(&mut self, free: bool, x: i32, y: i32, ctx: &Ctx) -> bool {
        if !free || self.popup.is_some() || !item::boxed(&ctx.theme.paint()) {
            return self.sv.unhover();
        }
        let frame = self.layout(ctx).view;
        let sl = self.view_layout(frame, ctx);
        self.sv.hover(&sl, x, y, &ctx.text, ctx.theme.fonts.size_px)
    }

    /// The scrollbar parts at window point (`x`, `y`): the folder tree's
    /// and the view's, each `None` off its bars, under an open menu, or
    /// under a look that draws no part lit (which skips the layouts).
    fn bars_at(&self, x: i32, y: i32, ctx: &Ctx) -> (Option<BarPart>, Option<BarPart>) {
        if self.popup.is_some() || !ctx.styled() {
            return (None, None);
        }
        let on = |r: Option<Rect>| r.is_some_and(|r| r.contains(x, y));
        let lay = self.layout(ctx);
        let tree = lay.tree.filter(|r| r.contains(x, y)).and_then(|frame| {
            let px = ctx.theme.fonts.size_px;
            let cm = ctx.theme.controls();
            let tl = treeview::layout(&self.tree, &ctx.text, px, frame, &cm);
            (on(tl.scrollbar) || on(tl.hscroll))
                .then(|| self.tree.hit(&tl, x, y).bar())
                .flatten()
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
        if self.popup.is_some() || self.sv.mode != shellview::Mode::Details {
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

    /// A motion: thumbs, the view's and the bars' hover.
    fn hover_motion(&mut self, x: i32, y: i32, ctx: &mut Ctx) -> Reply {
        if self.thumb.holding() {
            let frame = self.layout(ctx).view;
            let sl = self.view_layout(frame, ctx);
            let moved = match (
                self.thumb.grab(Axis::Vertical),
                self.thumb.grab(Axis::Horizontal),
            ) {
                (Some(grab), _) => shellview::drag_thumb(&mut self.sv, y, grab, &sl),
                (_, Some(grab)) => shellview::drag_hthumb(&mut self.sv, x, grab, &sl),
                _ => false,
            };
            return if moved {
                Reply::redraw()
            } else {
                Reply::none()
            };
        }
        if self.tree_thumb.holding() {
            let Some(frame) = self.layout(ctx).tree else {
                return Reply::none();
            };
            let px = ctx.theme.fonts.size_px;
            let tl = treeview::layout(&self.tree, &ctx.text, px, frame, &ctx.theme.controls());
            let (top, left) = (self.tree.top, self.tree.left);
            if let Some(grab) = self.tree_thumb.grab(Axis::Vertical) {
                self.tree.top = self.tree.top_at(&tl, y, grab);
            }
            if let Some(grab) = self.tree_thumb.grab(Axis::Horizontal) {
                self.tree.left = self.tree.left_at(&tl, x, grab);
            }
            return if (top, left) == (self.tree.top, self.tree.left) {
                Reply::none()
            } else {
                Reply::redraw()
            };
        }
        if let Some((col, from, width)) = self.resizing {
            let u = ctx.theme.controls().text;
            return if shellview::resize_column(&mut self.sv, col, width, x - from, u) {
                Reply::redraw()
            } else {
                Reply::none()
            };
        }
        if self.sv.moving.is_some() {
            let frame = self.layout(ctx).view;
            let sl = self.view_layout(frame, ctx);
            let drawn = shellview::drag_header(&mut self.sv, &sl, x);
            if self.sv.moving.is_some_and(|m| m.live) {
                return if drawn {
                    Reply::redraw()
                } else {
                    Reply::none()
                };
            }
        }
        if let Some(mut m) = self.marquee_from.take() {
            let frame = self.layout(ctx).view;
            let sl = self.view_layout(frame, ctx);
            let before = self.sv.selection.set.clone();
            let changed = m.motion(
                &mut self.sv,
                &sl,
                (x, y),
                &ctx.text,
                ctx.theme.fonts.size_px,
            );
            self.marquee_from = Some(m);
            if self.sv.selection.set != before {
                self.refresh_chrome(ctx);
            }
            return if changed {
                Reply::redraw()
            } else {
                Reply::none()
            };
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
            let width = u
                .within(x - grab)
                .clamp(explorerbar::MIN_W, widest.max(explorerbar::MIN_W));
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
            return if p.motion(x, y, ctx) {
                Reply::redraw()
            } else {
                Reply::none()
            };
        }
        let lay = self.layout(ctx);
        let (m, px) = (ctx.theme.clone(), ctx.theme.fonts.size_px);
        if self.bar.open.is_some() {
            let ml = self.bar_layout(ctx);
            self.bar.motion(x, y, &ml, &ctx.text, &m, px);
            return Reply::redraw();
        }
        // The terms list lights the row under the pointer, and nothing under the list lights.
        let (on_terms, terms_lit) = self.terms_hover(x, y, ctx);
        if on_terms {
            return if terms_lit {
                Reply::redraw()
            } else {
                Reply::none()
            };
        }
        // The open list lights the row under the pointer, and nothing else lights under it.
        if self.address.combo.open.is_some() {
            let lit = self.address_layout(ctx).is_some_and(|al| {
                let hit = addressbar::hit(&self.address, &al, x, y);
                self.address.hover(hit)
            });
            return if lit { Reply::redraw() } else { Reply::none() };
        }
        let mut dirty = terms_lit;
        // The completion list lights the row under the pointer, and nothing under that row lights.
        if self.address.combo.completing()
            && let Some(al) = self.address_layout(ctx)
        {
            let hit = addressbar::hit(&self.address, &al, x, y);
            dirty = self.address.hover(hit);
            if let addressbar::Hit::Completion(_) = hit {
                return if dirty {
                    Reply::redraw()
                } else {
                    Reply::none()
                };
            }
        }
        dirty |= self.nav_row_hover(x, y, ctx);
        let ml = self.bar_layout(ctx);
        dirty |= self.bar_shown(ctx) && self.bar.hover(x, y, &ml) && ctx.styled();
        dirty |= self.hover_view(x, y, &lay, ctx);
        if let Some(r) = lay.toolbar {
            let on = crate::window::toolbar_fit(self, r, ctx).hit(&self.toolbar, x, y);
            let hot = (
                on.and_then(toolbar::Hit::item),
                on == Some(toolbar::Hit::More),
            );
            if (self.toolbar.hot, self.toolbar.more_hot) != hot {
                (self.toolbar.hot, self.toolbar.more_hot) = hot;
                dirty = true;
            }
        }
        if let Some(r) = lay.address {
            let al = addressbar::layout(&self.address, &ctx.text, px, r, &ctx.theme.controls());
            let go = matches!(
                addressbar::hit(&self.address, &al, x, y),
                addressbar::Hit::Go
            );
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
        if dirty {
            Reply::redraw()
        } else {
            Reply::none()
        }
    }

    /// The address field's completion list when it shows under (`x`, `y`): the wheel there
    /// scrolls only the list.
    fn completion_under(&self, x: i32, y: i32, ctx: &Ctx) -> Option<pathcomplete::Layout> {
        let l = self.address_layout(ctx)?.complete?;
        let pc = self.address.combo.complete.as_deref()?;
        (pc.is_open() && l.list.contains(x, y)).then_some(l)
    }

    /// A press at (`x`, `y`) while the address field's drop or completion list is up: a press on
    /// a completion row takes the row, anywhere else as [`addressbar::AddressBar::press_outside`]
    /// takes it. `Some` when the press goes no further.
    pub(crate) fn address_press_outside(&mut self, x: i32, y: i32, ctx: &mut Ctx) -> Option<Reply> {
        if self.address.combo.open.is_none() && !self.address.combo.completing() {
            self.address.combo.close_completion();
            return None;
        }
        let Some(al) = self.address_layout(ctx) else {
            return self
                .address
                .press_outside(addressbar::Hit::Nothing)
                .then(Reply::redraw);
        };
        let hit = addressbar::hit(&self.address, &al, x, y);
        if let addressbar::Hit::Completion(_) = hit {
            self.focus = Focus::Address;
            let ev = self
                .address
                .click(hit, x, false, &al, &ctx.text, ctx.theme.fonts.size_px, 1);
            return Some(self.address_event(ev, ctx));
        }
        self.address.press_outside(hit).then(Reply::redraw)
    }

    /// Light the task pane's title band or enabled link under `(x, y)`; whether
    /// anything changed.
    fn hover_tasks(&mut self, x: i32, y: i32, lay: &crate::window::Layout, ctx: &Ctx) -> bool {
        let hit = lay.tasks.filter(|r| r.contains(x, y)).map(|r| {
            let px = ctx.theme.fonts.size_px;
            let tl = taskpane::layout(&self.taskpane, &ctx.text, px, r, &ctx.theme.controls());
            taskpane::hit(&self.taskpane, &tl, x, y)
        });
        let header = match hit {
            Some(taskpane::Hit::Header(i)) => Some(i),
            _ => None,
        };
        let link = match hit {
            Some(taskpane::Hit::Row(i, j)) => Some((i, j)),
            _ => None,
        };
        let changed = self.taskpane.hot_header != header || self.taskpane.hot != link;
        self.taskpane.hot_header = header;
        self.taskpane.hot = link;
        changed
    }

    /// Ctrl+wheel over the view steps it through the View menu's modes, a notch at a time: down
    /// toward Details, up toward Thumbnails, and the scrolls of its `lines` are dropped. Under a
    /// held marquee, drag, column or scrollbar, or with a menu open, it scrolls.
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
            && self.popup.is_none()
            && self.bar.open.is_none()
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

    /// The wheel: the address bar's open list takes it wherever the
    /// pointer is, else the tree, task pane or view under the pointer
    /// scrolls.
    fn scroll(&mut self, x: i32, y: i32, rows: i32, ctx: &mut Ctx) -> Reply {
        // The open list lies over the view. It shows every place, so it
        // has nothing to scroll, and nothing beneath it moves either.
        if self.address.combo.open.is_some() {
            return if self.address.combo.scroll(rows) {
                Reply::redraw()
            } else {
                Reply::none()
            };
        }
        if let Some(l) = self.completion_under(x, y, ctx) {
            return if self.address.combo.wheel_completion(l.rows, rows) {
                Reply::redraw()
            } else {
                Reply::none()
            };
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
            self.tree.scroll(rows as i64, &tl);
            return Reply::redraw();
        }
        if let Some(r) = lay.tasks
            && r.contains(x, y)
        {
            let tl = taskpane::layout(&self.taskpane, &ctx.text, px, r, &ctx.theme.controls());
            return if self.taskpane.scroll(rows * 20, &tl) {
                Reply::redraw()
            } else {
                Reply::none()
            };
        }
        if lay.view.contains(x, y) {
            let sl = self.view_layout(lay.view, ctx);
            shellview::wheel(&mut self.sv, rows, &sl);
            return Reply::redraw();
        }
        Reply::none()
    }

    /// A sideways scroll: the folder tree or the view under the pointer moves `cols` columns.
    fn scroll_across(&mut self, x: i32, y: i32, cols: i32, ctx: &mut Ctx) -> Reply {
        if self.address.combo.open.is_some() || self.completion_under(x, y, ctx).is_some() {
            return Reply::none();
        }
        let lay = self.layout(ctx);
        let px = ctx.theme.fonts.size_px;
        let moved = if let Some(frame) = lay.tree
            && lay.bar.as_ref().is_some_and(|b| b.body.contains(x, y))
        {
            let tl = treeview::layout(&self.tree, &ctx.text, px, frame, &ctx.theme.controls());
            self.tree.hscroll(cols.saturating_mul(COLUMN_PX), &tl)
        } else if lay.view.contains(x, y) {
            let sl = self.view_layout(lay.view, ctx);
            shellview::scroll_across(&mut self.sv, cols, &sl)
        } else {
            false
        };
        if moved {
            Reply::redraw()
        } else {
            Reply::none()
        }
    }
}
