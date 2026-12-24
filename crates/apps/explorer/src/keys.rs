//! Where a key goes. An open menu or address list owns the keyboard; otherwise the
//! window's accelerators answer first (they are [`Command`]s, and the
//! table in [`crate::commands`] is the only place that says what a key
//! means), then the menu bar's F10, Escape and Alt+letter access keys,
//! then the Address field, Tab's and F6's focus ring and whatever pane has the
//! focus. Nothing here changes the model directly: every branch ends in
//! a [`Command`] and [`Explorer::run`].

use crate::commands::{Command, command_for_key_in};
use crate::menus;
use crate::window::Popup;
use crate::{Explorer, Focus};
use repriseapp::detailslist::typed_char;
use repriseapp::{Ctx, KeyInput, Reply};
use reprisekit::controls::addressbar;
use reprisekit::controls::combo;
use reprisekit::controls::commandbar;
use reprisekit::controls::droplist::DropList;
use reprisekit::controls::form;
use reprisekit::controls::iconview::IconMove;
use reprisekit::controls::menu::{MenuAction, MenuKey};
use reprisekit::controls::menubar::{Action, Key};
use reprisekit::controls::shellview;
use reprisekit::controls::taskpane;
use reprisekit::controls::treeview;
use reprisekit::raster::Rect;
use reprisekit::selection::Mods;
use reprisekit::textedit::keysym::{self, ALT_L, ALT_R, ISO_LEFT_TAB, SPACE};

/// What `list`, open at `at`, draws on in the window; `None` while a host shows it on a popup.
pub(crate) fn list_rect(list: &DropList, at: Rect, ctx: &Ctx) -> Option<Rect> {
    let n = combo::list_shadow(&ctx.theme);
    (!list.hosted).then(|| Rect::new(at.x, at.y, at.width + n, at.height + n))
}

impl Explorer {
    pub fn key_inner(&mut self, k: KeyInput, ctx: &mut Ctx) -> Reply {
        // Alt on its own arms the menu bar (the release fires it);
        // any other key is what it is and cancels the arm.
        if k.sym == ALT_L || k.sym == ALT_R {
            self.alt_arm.press_alt(k.mods);
            return Reply::none();
        }
        self.alt_arm.interrupt();

        if self.popup.is_some() {
            return self.popup_key(k, ctx);
        }

        self.sync_menus();
        // Escape abandons a drag in progress: the band goes
        // and the selection or the column width goes back to what the
        // press found. The button is still down, so the state is cleared
        // here and the release finds nothing left to commit.
        if k.sym == keysym::ESCAPE && self.cancel_drag() {
            self.refresh_chrome(ctx);
            return Reply::redraw();
        }
        // The bar never goes active over a rename box, whose keys its menus would need: a key
        // arming it commits the box instead, as a press on the bar does.
        if self.renaming() && self.arms_bar(&k) {
            return self.commit_rename(ctx);
        }
        // The rename box swallows everything while it is up: the menu
        // bar's access keys would eat the letters otherwise.
        if let Some(reply) = self.rename_key(&k, ctx) {
            return reply;
        }

        // An open menu owns the keyboard outright: its arrows, Enter,
        // Escape and access keys are the menu's, not the window's.
        if self.bar.open.is_some()
            && let Some(reply) = self.bar_key(&k, ctx)
        {
            return reply;
        }

        // The address list's keys come ahead of the accelerators: open, it owns the keyboard
        // as a menu does, and F4 or Alt+Down open it from the field.
        let completing = (self.address.combo.complete)
            .as_ref()
            .is_some_and(|pc| pc.is_open() || pc.shows_tail());
        if (self.focus == Focus::Address || self.address.combo.open.is_some())
            && let Some(key) = form::special_key(k.sym, k.mods.shift, k.mods.alt)
            && let Some(ev) = self.address.list_key(&key)
        {
            // The arrows filled the field with the rows they passed.
            if key == form::Key::Escape && !completing {
                self.reset_address_here(ctx);
            }
            return self.address_event(ev, ctx);
        }

        if self.focus == Focus::Tasks
            && !k.mods.ctrl
            && !k.mods.alt
            && let Some(reply) = self.tasks_key(&k, ctx)
        {
            return reply;
        }

        // The accelerators, ahead of the bar's access keys: none of them
        // is a title's access key, and the bar must not swallow Alt+D
        // while it sits merely active.
        let cmd = command_for_key_in(
            k.sym,
            k.mods.ctrl,
            k.mods.shift,
            k.mods.alt,
            self.focus,
            self.renaming(),
        );
        let cmd = match self.focus == Focus::Tree {
            true => {
                self.note_node_subject();
                crate::commands::on_node(cmd, !self.tree_off_view())
            }
            false => cmd,
        };
        if cmd != Command::Nothing {
            if self.bar.is_active() {
                self.bar.close();
            }
            return self.run(cmd, ctx);
        }

        // An Alt+letter is never text, so the field lets it through to
        // the bar's access keys below.
        if self.focus == Focus::Address && !k.mods.alt {
            if matches!(k.sym, keysym::RETURN | keysym::KP_ENTER) {
                let ev = self.address.enter();
                return self.address_event(ev, ctx);
            }
            // Escape: the field goes back to where we actually are
            // and the focus drops into the view.
            if k.sym == keysym::ESCAPE {
                self.reset_address_here(ctx);
                self.focus = Focus::View;
                return Reply::redraw();
            }
            if let Some(ek) = k.edit.clone() {
                let was = self.address_rects(ctx);
                let ev = self.address.key(ek);
                let typed = ev == addressbar::Event::Redraw;
                let mut reply = self.address_event(ev, ctx);
                if let (true, Some(mut rects)) = (typed, was) {
                    rects.extend(self.address_rects(ctx).unwrap_or_default());
                    reply.redraw = false;
                    reply.changed = rects;
                }
                return reply;
            }
        }

        // Search field: the terms list takes its keys first; then Enter searches, Down goes to the
        // results, and Escape ends a search or empties the field and gives the keyboard back to the
        // file list.
        if self.focus == Focus::Search && !k.mods.alt {
            if let Some(fk) = repriseapp::keys::dialog_key(&k)
                && self.terms_key(&fk)
            {
                return Reply::redraw();
            }
            if matches!(k.sym, keysym::RETURN | keysym::KP_ENTER) {
                return self.run_search(ctx);
            }
            if matches!(k.sym, keysym::DOWN | keysym::KP_DOWN) {
                self.focus = Focus::View;
                return Reply::redraw();
            }
            if k.sym == keysym::ESCAPE {
                let reply = self.cancel_search(ctx).unwrap_or_else(|| {
                    self.navrow.search.clear();
                    Reply::redraw()
                });
                self.focus = Focus::View;
                return reply.and(Reply::redraw());
            }
            if let Some(ek) = k.edit.clone() {
                self.navrow.search.key(ek);
                return (self.search_rect(ctx))
                    .map_or_else(Reply::redraw, |r| Reply::changed(vec![r]));
            }
        }

        // Escape over search results goes back to the folder's own listing.
        if k.sym == keysym::ESCAPE
            && !self.bar.is_active()
            && let Some(reply) = self.cancel_search(ctx)
        {
            return reply;
        }

        // The note's buttons take their access keys ahead of the menu bar's.
        if let (Some(note), Some(reprisekit::controls::form::Key::Access(c))) =
            (&self.sv.note, repriseapp::keys::dialog_key(&k))
            && let Some(i) = (note.labels.iter())
                .position(|l| reprisekit::text::access_key(l) == c.to_lowercase().next())
        {
            return self.note_pressed(i, ctx);
        }
        if let Some(reply) = self.bar_key(&k, ctx) {
            return reply;
        }

        // Never while a rename is in progress: `rename_key` commits on
        // Tab and returns above, and the focus must not move out from
        // under an open box in any case. F6 takes Tab's ring from pane to pane.
        let f6 = k.sym == keysym::F6 && !k.mods.ctrl && !k.mods.alt;
        if (f6 || matches!(k.sym, keysym::TAB | ISO_LEFT_TAB)) && !self.renaming() {
            let back = k.mods.shift || k.sym == ISO_LEFT_TAB;
            // Tab walks the task pane's stops first and lets go past the ends.
            if !f6 && self.focus == Focus::Tasks && self.taskpane.step(back) {
                self.reveal_task(ctx);
                return Reply::redraw();
            }
            self.focus = self.next_focus(back, ctx);
            self.cmdbar.focus = None;
            if self.focus == Focus::Commands {
                return self.commands_key_to(commandbar::Key::First, ctx);
            }
            if self.focus == Focus::Tasks {
                self.taskpane.focus = None;
                self.taskpane.step(back);
                self.reveal_task(ctx);
            }
            return Reply::redraw();
        }

        // The rename box owns the keyboard: a key it does not edit with moves nothing under it.
        if self.renaming() {
            return Reply::none();
        }
        match self.focus {
            Focus::Tree => self.tree_key(k, ctx),
            Focus::View => self.view_key(k, ctx),
            Focus::Commands => self.commands_key(&k, ctx),
            Focus::Address | Focus::Search | Focus::Tasks => Reply::none(),
        }
    }

    /// The menu bar's turn at a key: F10, Escape, its navigation while active, and Alt+letter access keys. `None` when it wanted nothing.
    fn bar_key(&mut self, k: &KeyInput, ctx: &mut Ctx) -> Option<Reply> {
        let lay = self.bar_layout(ctx);
        let (m, px) = (ctx.theme.clone(), ctx.theme.fonts.size_px);
        let bar_key = Key::from_input(k.sym, k.utf8.as_deref(), k.mods.shift, k.mods.alt)?;
        // The selection's rows are read only for a key that opens one of the bar's menus.
        if self.bar.opens(bar_key) {
            self.fill_bar(ctx);
        }
        match self.bar.key(bar_key, &lay, &ctx.text, &m, px) {
            Action::Chosen { title, path, .. } => {
                let cmd = self.bar_command(title, &path);
                Some(self.run(cmd, ctx))
            }
            Action::Redraw => Some(Reply::redraw()),
            Action::Ignored | Action::Passed => None,
        }
    }

    /// Whether `k` makes the idle bar active: F10, or Alt with a title's access key.
    fn arms_bar(&self, k: &KeyInput) -> bool {
        if k.mods.ctrl {
            return false;
        }
        match Key::from_input(k.sym, k.utf8.as_deref(), k.mods.shift, k.mods.alt) {
            Some(Key::Activate) => true,
            Some(key @ Key::Char(_, true)) => self.bar.opens(key),
            _ => false,
        }
    }

    /// Tab's and F6's order: the address bar, the search field when the toolbar or the nav row shows it,
    /// the left column's pane (the Folders tree, or the task pane when it has a stop), then the
    /// view.
    fn next_focus(&self, back: bool, ctx: &Ctx) -> Focus {
        let lay = self.layout(ctx);
        let bar = match self.settings.folders {
            true => Some(Focus::Tree),
            false => {
                (lay.tasks.is_some() && !self.taskpane.stops().is_empty()).then_some(Focus::Tasks)
            }
        };
        let shell = self.shell_layout(ctx).is_some();
        let pane = (shell && self.settings.nav_pane).then_some(Focus::Tree);
        let bar = match shell {
            true => Some(Focus::Commands),
            false => bar,
        };
        let search =
            (crate::window::search_field(self, ctx).is_some() || shell).then_some(Focus::Search);
        let order: Vec<Focus> = [Some(Focus::Address), search, bar, pane, Some(Focus::View)]
            .into_iter()
            .flatten()
            .collect();
        let at = order.iter().position(|f| *f == self.focus).unwrap_or(0);
        let n = order.len();
        order[if back { (at + n - 1) % n } else { (at + 1) % n }]
    }

    /// The command bar's keys while it holds the keyboard: Left and Right walk its stops, Home and
    /// End go to its ends, Enter and Space press the stop held, Down opens its drop.
    fn commands_key(&mut self, k: &KeyInput, ctx: &mut Ctx) -> Reply {
        let key = match k.sym {
            keysym::LEFT | keysym::KP_LEFT => commandbar::Key::Prev,
            keysym::RIGHT | keysym::KP_RIGHT => commandbar::Key::Next,
            keysym::HOME | keysym::KP_HOME => commandbar::Key::First,
            keysym::END | keysym::KP_END => commandbar::Key::Last,
            keysym::RETURN | keysym::KP_ENTER | SPACE => commandbar::Key::Activate,
            keysym::DOWN | keysym::KP_DOWN => commandbar::Key::Drop,
            keysym::ESCAPE => {
                self.focus = Focus::View;
                self.cmdbar.focus = None;
                return Reply::redraw();
            }
            _ => return Reply::none(),
        };
        self.commands_key_to(key, ctx)
    }

    fn commands_key_to(&mut self, key: commandbar::Key, ctx: &mut Ctx) -> Reply {
        let Some(sl) = self.shell_layout(ctx) else {
            return Reply::none();
        };
        let l = self.cmdbar_layout(sl.command, ctx);
        match self.cmdbar.key(key, &l) {
            Some(hit) => self.command_bar_press(hit, sl.command, true, ctx),
            None => Reply::redraw(),
        }
    }

    /// The task pane's keys while it holds the keyboard ([`taskpane::TaskPane::key`]). `None` for
    /// any other key.
    fn tasks_key(&mut self, k: &KeyInput, ctx: &mut Ctx) -> Option<Reply> {
        let ev = self.taskpane.key(k.sym)?;
        if ev == taskpane::Event::Redraw {
            self.reveal_task(ctx);
        }
        Some(self.taskpane_event(ev, ctx))
    }

    /// Scrolls the task pane's held stop into view.
    fn reveal_task(&mut self, ctx: &Ctx) {
        let Some(r) = self.layout(ctx).tasks else {
            return;
        };
        let px = ctx.theme.fonts.size_px;
        let tl = taskpane::layout(&self.taskpane, &ctx.text, px, r, &ctx.theme.controls());
        self.taskpane.reveal(&tl);
    }

    /// Shift+F10 and the Menu key: the context menu of whatever has the focus, opened at the focused item's lower-left corner (the tree's node, the view's entry, else the background menu).
    pub fn context_menu_key(&mut self, ctx: &mut Ctx) -> Reply {
        let lay = self.layout(ctx);
        let px = ctx.theme.fonts.size_px;
        if self.focus == Focus::Tree {
            let Some(frame) = lay.tree else {
                return Reply::none();
            };
            let tl = treeview::layout(&self.tree, &ctx.text, px, frame, &ctx.theme.controls());
            let rows = self.tree.visible();
            // The selected row's lower-left, when it is on screen.
            let at = self
                .tree
                .selected_row(&rows)
                .filter(|i| *i >= self.tree.top && *i < self.tree.top + tl.rows)
                .map(|i| {
                    let below = (i - self.tree.top) as i32 + 1;
                    (tl.body.x + 8, tl.body.y + below * tl.row_h)
                })
                .unwrap_or((tl.body.x + 8, tl.body.y + 8));
            return self.open_node_menu(at, true, ctx);
        }
        let sl = self.view_layout(lay.view, ctx);
        let cell = self
            .sv
            .selection
            .picked()
            .or_else(|| self.sv.selection.set.first().copied())
            .and_then(|i| sl.cells.get(i).map(|c| (i, *c)));
        match cell {
            Some((i, c)) => self.entry_menu_at(i, (c.x + 8, c.bottom()), ctx, true),
            None => {
                let menu = menus::background_menu(&self.menu_state());
                let at = (lay.view.x + 8, lay.view.y + 8);
                self.popup = Some(Popup::new(at, menu, ctx, true));
                Reply::redraw()
            }
        }
    }

    fn tree_key(&mut self, k: KeyInput, ctx: &mut Ctx) -> Reply {
        let Some(frame) = self.layout(ctx).tree else {
            return Reply::none();
        };
        let tl = treeview::layout(
            &self.tree,
            &ctx.text,
            ctx.theme.fonts.size_px,
            frame,
            &ctx.theme.controls(),
        );
        let rows = tl.rows as i64;
        let moved = match k.sym {
            keysym::UP | keysym::KP_UP => self.tree.step(-1, &tl),
            keysym::DOWN | keysym::KP_DOWN => self.tree.step(1, &tl),
            keysym::PAGE_UP | keysym::KP_PAGE_UP => self.tree.step(-rows, &tl),
            keysym::PAGE_DOWN | keysym::KP_PAGE_DOWN => self.tree.step(rows, &tl),
            keysym::HOME | keysym::KP_HOME => self.tree.step(i64::MIN / 2, &tl),
            keysym::END | keysym::KP_END => self.tree.step(i64::MAX / 2, &tl),
            keysym::LEFT | keysym::KP_LEFT => self.tree.collapse_selected(&tl),
            keysym::RIGHT | keysym::KP_RIGHT => {
                if let Some(p) = self.tree.expand_selected(&tl) {
                    self.fill_node(p, ctx);
                }
                return Reply::redraw();
            }
            keysym::RETURN | keysym::KP_ENTER => return self.run(Command::OpenNode, ctx),
            _ => {
                let found = typed_char(&k, &self.tree.typed).and_then(|c| self.tree.jump(c, &tl));
                let Some(moved) = found else {
                    return Reply::none();
                };
                moved
            }
        };
        if !moved {
            return Reply::none();
        }
        // An unmounted drive mounts, and a server connects, only on a click or Open, not as the
        // selection passes it.
        let waits =
            |p: &crate::place::Place| self.unmounted_at(p).is_some() || self.awaits_server(p);
        match self.tree.selected.clone().and_then(|p| self.place_of(&p)) {
            Some(p) if p != self.place && !waits(&p) => self.go(p, ctx),
            _ => Reply::redraw(),
        }
    }

    /// Whether the Folders tree's selected node stands for another place than the view's folder.
    pub(crate) fn tree_off_view(&self) -> bool {
        let selected = self.tree.selected.as_ref().and_then(|p| self.place_of(p));
        selected.is_some_and(|p| p != self.place)
    }

    fn view_key(&mut self, k: KeyInput, ctx: &mut Ctx) -> Reply {
        let frame = self.layout(ctx).view;
        let sl = self.view_layout(frame, ctx);
        let mods = Mods {
            ctrl: k.mods.ctrl,
            shift: k.mods.shift,
        };
        let dir = match k.sym {
            keysym::UP | keysym::KP_UP => Some(IconMove::Up),
            keysym::DOWN | keysym::KP_DOWN => Some(IconMove::Down),
            keysym::LEFT | keysym::KP_LEFT => Some(IconMove::Left),
            keysym::RIGHT | keysym::KP_RIGHT => Some(IconMove::Right),
            keysym::HOME | keysym::KP_HOME => Some(IconMove::Home),
            keysym::END | keysym::KP_END => Some(IconMove::End),
            keysym::PAGE_UP | keysym::KP_PAGE_UP => Some(IconMove::PageUp),
            keysym::PAGE_DOWN | keysym::KP_PAGE_DOWN => Some(IconMove::PageDown),
            _ => None,
        };
        if let Some(dir) = dir {
            let moved = shellview::step(&mut self.sv, dir, &sl, mods);
            if moved {
                self.refresh_chrome(ctx);
            }
            return Reply::redraw();
        }
        if matches!(k.sym, keysym::RETURN | keysym::KP_ENTER) {
            if self.sv.note.as_ref().is_some_and(|n| n.labels.len() == 1) {
                return self.note_pressed(0, ctx);
            }
            // Beside an entry that left, the keyboard is on one nobody picked.
            if self.departures.waits() && self.sv.selection.is_empty() && self.sv.selection.placed {
                return Reply::none();
            }
            if self.sv.selection.is_empty()
                && let Some(i) = self.sv.selection.focus
            {
                self.sv.selection.click(i, Mods::default());
                self.refresh_chrome(ctx);
            }
            let several = self.sv.selection.len() > 1;
            if several && std::mem::replace(&mut self.enter_held, true) {
                return Reply::none();
            }
            return self.open_selected(ctx);
        }
        // In the middle of a typed name a Space goes on with it when an entry has it there.
        let plain = !(k.mods.ctrl || k.mods.alt || k.mods.shift);
        if k.sym == SPACE
            && plain
            && self.sv.typed.takes(' ')
            && shellview::type_ahead(&mut self.sv, ' ')
        {
            shellview::follow(&mut self.sv, &sl);
            self.refresh_chrome(ctx);
            return Reply::redraw();
        }
        // Ctrl+Space: the focused entry joins or leaves the selection without disturbing the
        // rest. A bare Space selects a focused entry that is not selected (Shift+Space extends to
        // it from the anchor), else is the preview's.
        if k.sym == SPACE
            && !k.mods.alt
            && let Some(i) = self.sv.selection.focus
            && (k.mods.ctrl || !self.sv.selection.is(i))
        {
            self.sv.selection.click(
                i,
                Mods {
                    ctrl: k.mods.ctrl,
                    shift: k.mods.shift,
                },
            );
            self.refresh_chrome(ctx);
            return Reply::redraw();
        }
        if k.sym == SPACE && !k.mods.alt {
            return self.toggle_preview(ctx);
        }
        let ch = k
            .utf8
            .as_deref()
            .and_then(|s| s.chars().next())
            .filter(|c| reprisekit::selection::types_ahead(*c) && !k.mods.ctrl && !k.mods.alt);
        if let Some(ch) = ch
            && shellview::type_ahead(&mut self.sv, ch)
        {
            shellview::follow(&mut self.sv, &sl);
            self.refresh_chrome(ctx);
            return Reply::redraw();
        }
        Reply::none()
    }

    /// A key while a context menu or a toolbar drop is open: the menu keys go to the chain.
    fn popup_key(&mut self, k: KeyInput, ctx: &mut Ctx) -> Reply {
        let Some(key) = MenuKey::from_keysym(k.sym, k.utf8.as_deref()) else {
            return Reply::none();
        };
        let Some(p) = self.popup.as_mut() else {
            return Reply::none();
        };
        match p.key(key, ctx) {
            MenuAction::Chosen(path) => {
                let cmd = p.command(&path);
                self.popup = None;
                self.run(cmd, ctx)
            }
            MenuAction::Close => {
                self.popup = None;
                Reply::redraw()
            }
            MenuAction::Redraw => Reply::redraw(),
            MenuAction::None => Reply::none(),
        }
    }

    pub fn address_event(&mut self, ev: addressbar::Event, ctx: &mut Ctx) -> Reply {
        match ev {
            addressbar::Event::Navigate(text) => {
                // The view takes the focus before the address is read, so Backspace there is Up and
                // a relist of the place shown resets the field; a box coming up hands it back.
                self.focus = Focus::View;
                let reply = self.run(Command::Navigate(text), ctx);
                if self.dialog().is_some() {
                    self.focus = Focus::Address;
                }
                reply
            }
            addressbar::Event::Pick(i) => match self.address_places.get(i).cloned() {
                Some(p) => {
                    self.focus = Focus::View;
                    self.run(Command::GoTo(p), ctx)
                }
                None => Reply::redraw(),
            },
            addressbar::Event::Redraw => {
                if let Some(pc) = self.address.combo.complete.as_mut() {
                    self.address_job.start(pc, None, &ctx.wake);
                }
                Reply::redraw()
            }
            addressbar::Event::None => Reply::none(),
        }
    }

    /// What typing in the Address field draws: the field and the completion's list under it
    /// ([`list_rect`]); `None` without the bar.
    fn address_rects(&self, ctx: &Ctx) -> Option<Vec<Rect>> {
        let lay = self.address_layout(ctx)?;
        let open = self.address.combo.complete.as_ref().zip(lay.complete);
        let list = open.and_then(|(pc, l)| list_rect(&pc.list, l.list, ctx));
        Some([lay.field].into_iter().chain(list).collect())
    }

    /// The address completion's folder read answered: the field and its list take it.
    pub(crate) fn land_address_completion(&mut self, ctx: &Ctx) -> bool {
        let Some((pc, edit)) = self.address.combo.completion_mut() else {
            return false;
        };
        self.address_job.land(pc, edit, None, &ctx.wake)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::place::Place;
    use crate::tests::test_ctx;

    fn key(sym: u32, utf8: Option<&str>, ctrl: bool, shift: bool, alt: bool) -> KeyInput {
        KeyInput {
            sym,
            utf8: utf8.map(|s| s.to_string()),
            mods: repriseapp::Mods { ctrl, shift, alt },
            edit: reprisekit::textedit::key_for(sym, ctrl, shift, utf8),
        }
    }

    #[test]
    fn type_ahead_takes_a_prefix_with_dashes_digits_and_underscores() {
        let dir = tempfile::tempdir().expect("a temp dir");
        for n in 1..=400 {
            std::fs::write(dir.path().join(format!("note-{n:03}.txt")), "").expect("write");
        }
        for name in ["alpha-one.txt", "alpha_three.txt"] {
            std::fs::write(dir.path().join(name), "").expect("write");
        }
        let mut ctx = test_ctx();
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        let picked = |ex: &Explorer| {
            let i = ex.sv.selection.picked().expect("one entry picked");
            ex.sv.entries[i].name.clone()
        };
        let mut typed = |ex: &mut Explorer, text: &str| {
            ex.sv.typed = Default::default();
            for c in text.chars() {
                let s = c.to_string();
                ex.key_inner(key(c as u32, Some(&s), false, false, false), &mut ctx);
            }
        };
        ex.sv.selection.set_only(Some(0));
        for (text, want) in [
            ("note-250", "note-250.txt"),
            ("note-07", "note-070.txt"),
            ("NOTE-2", "note-200.txt"),
            ("note-39", "note-390.txt"),
            ("alpha_t", "alpha_three.txt"),
            ("alpha-", "alpha-one.txt"),
        ] {
            typed(&mut ex, text);
            assert_eq!(picked(&ex), want, "typing {text}");
        }
        typed(&mut ex, "aaa");
        assert_eq!(
            picked(&ex),
            "alpha_three.txt",
            "one letter typed again steps through the two alpha names"
        );
    }

    #[test]
    fn the_bar_runs_the_rows_it_opened_with_and_lets_them_go_once_closed() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("a.txt"), "x").expect("write");
        let mut ctx = test_ctx();
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        let alt = |c: &str| {
            key(
                c.chars().next().unwrap() as u32,
                Some(c),
                false,
                false,
                true,
            )
        };

        ex.key_inner(alt("f"), &mut ctx);
        assert_eq!(ex.bar.open, Some(0));
        assert!(ex.bar_state.is_none(), "nothing selected: File's own rows");
        ex.key_inner(key(keysym::ESCAPE, None, false, false, false), &mut ctx);
        ex.key_inner(key(keysym::ESCAPE, None, false, false, false), &mut ctx);

        ex.sv.selection.set_only(Some(0));
        ex.key_inner(alt("d"), &mut ctx);
        assert!(
            ex.bar_state.is_none(),
            "a key that opens no menu reads no rows"
        );
        ex.focus = Focus::View;

        ex.key_inner(alt("f"), &mut ctx);
        assert_eq!(ex.bar.open, Some(0));
        let state = ex.bar_state.clone().expect("the selection's rows");
        assert_eq!(
            state.item.as_ref().map(|i| i.kind),
            Some(crate::menus::ItemKind::File)
        );
        assert_eq!(ex.bar_command(0, &[0]), crate::commands::Command::Open);
        assert_eq!(
            ex.bar.menus[0],
            menus::menu_bar(&state).menus[0],
            "the open menu is the one its commands resolve against"
        );

        ex.key_inner(key(keysym::ESCAPE, None, false, false, false), &mut ctx);
        ex.key_inner(key(keysym::ESCAPE, None, false, false, false), &mut ctx);
        ex.key_inner(key(0x0062, Some("b"), false, false, false), &mut ctx);
        assert!(ex.bar_state.is_none(), "closed, the next key lets it go");
        assert_eq!(
            ex.bar_command(0, &[0]),
            menus::command_for(0, &[0], &ex.menu_state())
        );
    }

    #[test]
    fn down_in_the_search_box_moves_to_the_results_and_keeps_the_text() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let mut ctx = test_ctx();
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.focus = Focus::Search;
        ex.key_inner(key(0x0061, Some("a"), false, false, false), &mut ctx);
        ex.key_inner(key(keysym::DOWN, None, false, false, false), &mut ctx);
        assert_eq!(ex.focus, Focus::View);
        assert_eq!(ex.navrow.search.text(), "a");
    }

    #[test]
    fn tab_commits_an_in_place_rename_and_leaves_the_focus_in_the_view() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("a.txt"), "x").expect("write");
        let mut ctx = test_ctx();
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.sv.selection.set_only(Some(0));

        // F2, then type a new stem over the selected one.
        ex.key_inner(key(keysym::F2, None, false, false, false), &mut ctx);
        assert!(ex.sv.edit.is_some(), "the box is open");
        for ch in ["b", "b"] {
            ex.key_inner(
                key(
                    ch.bytes().next().unwrap() as u32,
                    Some(ch),
                    false,
                    false,
                    false,
                ),
                &mut ctx,
            );
        }

        ex.key_inner(key(keysym::TAB, None, false, false, false), &mut ctx);
        assert!(ex.sv.edit.is_none(), "Tab closed the box");
        assert!(dir.path().join("bb.txt").exists(), "and wrote the name");
        assert!(!dir.path().join("a.txt").exists());
        assert_eq!(ex.focus, Focus::View, "the focus stayed in the view");

        // The next key is the view's again, not the vanished box's.
        ex.key_inner(key(0x0062, Some("b"), false, false, false), &mut ctx);
        assert!(
            ex.sv.edit.is_none(),
            "a letter type-aheads, it does not edit"
        );

        // Shift+Tab commits too.
        ex.sv.selection.set_only(Some(0));
        ex.key_inner(key(keysym::F2, None, false, false, false), &mut ctx);
        ex.key_inner(key(ISO_LEFT_TAB, None, false, true, false), &mut ctx);
        assert!(ex.sv.edit.is_none());
    }

    /// With the Folders tree off, Tab goes from the address bar through the search field to the
    /// task pane's stops, then the view; Enter on a link runs it and Shift+Tab walks back.
    #[test]
    fn tab_reaches_the_task_panes_links_after_the_address_bar() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let mut ctx = test_ctx();
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.settings.folders = false;
        ex.refresh_chrome(&mut ctx);
        let tab = |ex: &mut Explorer, ctx: &mut Ctx, back: bool| {
            let sym = if back { ISO_LEFT_TAB } else { keysym::TAB };
            ex.event(
                crate::MAIN,
                repriseapp::Event::Key(key(sym, None, false, back, false)),
                ctx,
            );
        };
        ex.focus = Focus::Address;
        let search = crate::window::search_field(&ex, &ctx).is_some();
        tab(&mut ex, &mut ctx, false);
        if search {
            assert_eq!(ex.focus, Focus::Search);
            tab(&mut ex, &mut ctx, false);
        }
        assert_eq!(ex.focus, Focus::Tasks);
        let first = ex.taskpane.stops()[0];
        assert_eq!(
            ex.taskpane.focus,
            Some(first),
            "the first stop takes the keyboard"
        );
        let stops = ex.taskpane.stops().len();
        for _ in 0..stops {
            tab(&mut ex, &mut ctx, false);
        }
        assert_eq!(
            ex.focus,
            Focus::View,
            "past the last stop Tab goes on to the view"
        );
        assert_eq!(
            ex.taskpane.focus, None,
            "the pane lets go of its focus rectangle"
        );
        tab(&mut ex, &mut ctx, true);
        assert_eq!(ex.focus, Focus::Tasks);
        assert_eq!(ex.taskpane.focus, ex.taskpane.stops().last().copied());

        let link = ex.taskpane.stops().into_iter().find(|s| {
            matches!(s, taskpane::Stop::Row(i, j)
                if ex.pane_cmds[*i][*j] == crate::commands::Command::NewFolder)
        });
        ex.taskpane.focus = link;
        let ret = key(keysym::RETURN, None, false, false, false);
        ex.event(crate::MAIN, repriseapp::Event::Key(ret), &mut ctx);
        ex.finish_puts(&mut ctx);
        assert!(
            dir.path().join("New Folder").is_dir(),
            "Enter on Make a new folder made one"
        );
    }

    #[test]
    fn f6_cycles_address_tree_and_view_and_shift_f6_walks_back() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let mut ctx = test_ctx();
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.settings.folders = true;
        ex.refresh_chrome(&mut ctx);
        let f6 = |ex: &mut Explorer, ctx: &mut Ctx, back: bool| {
            let k = key(keysym::F6, None, false, back, false);
            ex.event(crate::MAIN, repriseapp::Event::Key(k), ctx);
            ex.focus
        };
        ex.focus = Focus::View;
        let ring: Vec<Focus> = (0..5).map(|_| f6(&mut ex, &mut ctx, false)).collect();
        let search = crate::window::search_field(&ex, &ctx).is_some();
        let want = match search {
            true => vec![Focus::Address, Focus::Search, Focus::Tree, Focus::View],
            false => vec![Focus::Address, Focus::Tree, Focus::View],
        };
        assert_eq!(ring[..want.len()], want[..]);
        ex.focus = Focus::View;
        let back: Vec<Focus> = (0..want.len())
            .map(|_| f6(&mut ex, &mut ctx, true))
            .collect();
        let mut rev = want.clone();
        rev.reverse();
        rev.rotate_left(1);
        assert_eq!(back, rev);
    }

    #[test]
    fn f6_leaves_the_task_pane_without_walking_its_stops() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let mut ctx = test_ctx();
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.settings.folders = false;
        ex.refresh_chrome(&mut ctx);
        ex.focus = Focus::Tasks;
        ex.taskpane.focus = ex.taskpane.stops().first().copied();
        assert!(ex.taskpane.stops().len() > 1);
        let k = key(keysym::F6, None, false, false, false);
        ex.event(crate::MAIN, repriseapp::Event::Key(k), &mut ctx);
        assert_eq!(ex.focus, Focus::View);
        assert_eq!(ex.taskpane.focus, None);
    }

    #[test]
    fn alt_enter_shows_the_selected_files_properties_and_enter_opens_it() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("a.txt"), "x").expect("write");
        let mut ctx = test_ctx();
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.app_index = crate::tests::opener_index();
        ex.sv.selection.set_only(Some(0));

        ex.key_inner(key(ALT_L, None, false, false, true), &mut ctx);
        let reply = ex.key_inner(key(keysym::RETURN, None, false, false, true), &mut ctx);
        assert!(reply.spawn.is_empty(), "Alt+Enter launches nothing");
        assert!(ex.props.is_some(), "Alt+Enter put up the sheet");

        ex.props = None;
        let reply = ex.key_inner(key(keysym::RETURN, None, false, false, false), &mut ctx);
        assert!(ex.props.is_none(), "a bare Enter puts up no sheet");
        assert_eq!(reply.spawn.len(), 1, "a bare Enter opens the file");
    }

    #[test]
    fn enter_with_nothing_selected_opens_the_focused_entry_in_every_view() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("a.txt"), "x").expect("write");
        let mut ctx = test_ctx();
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.app_index = crate::tests::opener_index();
        for mode in [
            shellview::Mode::Icons,
            shellview::Mode::Tiles,
            shellview::Mode::List,
            shellview::Mode::Details,
            shellview::Mode::Thumbnails,
            shellview::Mode::LargeThumbnails,
        ] {
            ex.sv.set_mode(mode);
            ex.sv.selection.clear();
            ex.sv.selection.enter(ex.sv.entries.len());
            let reply = ex.key_inner(key(keysym::RETURN, None, false, false, false), &mut ctx);
            assert_eq!(
                reply.spawn.len(),
                1,
                "{mode:?}: Enter opens the focused file"
            );
            assert_eq!(
                ex.sv.selection.single(),
                Some(0),
                "{mode:?}: the opened entry is selected"
            );
        }
    }

    #[test]
    fn ctrl_shift_c_copies_the_selected_paths_as_shell_words() {
        let dir = tempfile::tempdir().expect("a temp dir");
        for name in ["a b.txt", "c.txt"] {
            std::fs::write(dir.path().join(name), "x").expect("write");
        }
        let mut ctx = test_ctx();
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.sv.selection.select_all(2);

        let reply = ex.key_inner(key('C' as u32, Some("C"), true, true, false), &mut ctx);
        let d = dir.path().display();
        assert_eq!(reply.copy, Some(format!("'{d}/a b.txt' {d}/c.txt")));
        assert!(
            reply.copy_files.is_none(),
            "the files themselves are not copied"
        );

        ex.sv.selection.clear();
        let reply = ex.key_inner(key('C' as u32, Some("C"), true, true, false), &mut ctx);
        assert_eq!(reply.copy, None, "nothing selected, nothing copied");
    }

    #[test]
    fn the_context_menu_key_opens_at_the_focused_entrys_cell() {
        let dir = tempfile::tempdir().expect("a temp dir");
        for name in ["a.txt", "b.txt"] {
            std::fs::write(dir.path().join(name), "x").expect("write");
        }
        let mut ctx = test_ctx();
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.sv.selection.set_only(Some(1));

        let lay = ex.layout(&ctx);
        let sl = ex.view_layout(lay.view, &ctx);
        let cell = sl.cells[1];
        ex.key_inner(
            key(reprisekit::textedit::keysym::F10, None, false, true, false),
            &mut ctx,
        );
        let popup = ex.popup.as_ref().expect("the menu is up");
        assert_eq!(popup.origin(), (cell.x + 8, cell.bottom()));

        // With nothing selected it is the background menu, at the
        // view's own corner.
        ex.popup = None;
        ex.sv.selection.clear();
        ex.key_inner(key(keysym::MENU, None, false, false, false), &mut ctx);
        let popup = ex.popup.as_ref().expect("the background menu is up");
        assert_eq!(popup.origin(), (lay.view.x + 8, lay.view.y + 8));
    }
}
