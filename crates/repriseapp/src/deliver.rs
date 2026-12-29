//! Handing an event to the program and carrying out its `Reply`; a modal child gates input and
//! close requests.

use crate::clipboard::{CLIPBOARD, Clipboard, image_mime, offered_here, paste_source, text_mime};
use crate::sizing::{bounded, sane_size, wants_size};
use crate::windows::send_tag;
use crate::{
    DropForm, Event, Host, MAIN, Reply, WinId, editmenu, fielddrop, filedlg, formscroll, keys,
};
use reprisekit::anim::CaretBlink;
use smithay_client_toolkit::reexports::protocols::xdg::shell::client::xdg_toplevel;
use std::time::Duration;

thread_local! {
    /// Set on the event loop's thread before each `App::event`.
    static FOCUS_CUES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// For the event being handled: its window opened from the keyboard, or a key came since
/// ([`reprisekit::cues`]).
pub fn focus_cues() -> bool {
    FOCUS_CUES.get()
}

/// For a program's tests, on the calling thread.
#[doc(hidden)]
pub fn fake_focus_cues(on: bool) {
    FOCUS_CUES.set(on);
}

pub const TICK_MS: u64 = 50;

impl Host {
    /// The newest over `win`'s own window.
    fn modal(&self, win: WinId) -> Option<WinId> {
        let beside = (self.slots.iter())
            .any(|s| s.id == win && stands_beside(s.caption, s.modal, s.password));
        let slots = self.slots.iter().map(|s| (s.id, s.modal));
        modal_over(win, beside, slots, |w| self.parent_of(w))
    }

    /// Each window with its [`Host::gate`]: none for a flyout or the modal itself.
    pub(crate) fn gates(&self) -> Vec<(WinId, Option<WinId>)> {
        self.slots.iter().map(|s| (s.id, self.gate(s.id))).collect()
    }

    /// The modal child gating `win`'s input, as [`Host::gates`].
    pub(crate) fn gate(&self, win: WinId) -> Option<WinId> {
        let flyout = (self.slots.iter()).any(|s| s.id == win && s.window.toplevel().is_none());
        self.modal(win).filter(|&m| m != win && !flyout)
    }

    /// A modal child mapped over `win`: the host's menu on it and the program's popup close, and
    /// it lets go of the pointer, since the gate drops the release.
    pub(crate) fn cover(&mut self, win: WinId) {
        self.drop_menus(|w| w != win);
        let Some(s) = self.slots.iter().find(|s| s.id == win) else {
            return;
        };
        self.ctx.aim(s);
        crate::cover(&mut *self.app, win, &self.ctx);
        self.mark_dirty(win);
        // The gate drops the leave too, by which a program's own bars let go.
        self.deliver(win, Event::Pointer(crate::PointerInput::Leave));
    }

    pub(crate) fn gated(&self, win: WinId, ev: &Event) -> bool {
        let flyout = self.slots.iter().any(|s| s.id == win && s.window.toplevel().is_none());
        let modal =
            self.modal(win).filter(|_| !(edits_text(ev) && self.over_typing(win).is_some()));
        input_blocked(ev, modal, win, flyout)
    }

    /// The box over `win` that came up by itself and left the keyboard with the field typed into
    /// ([`reprisebus::tagmark::UNASKED`]).
    fn over_typing(&self, win: WinId) -> Option<WinId> {
        let typed_into =
            self.focus == Some(win) && self.slot(win).is_some_and(|s| s.spot.is_some());
        self.gate(win).filter(|&m| typed_into && self.app.unasked(m))
    }

    pub(crate) fn send(&mut self, win: WinId, ev: Event) {
        if !self.gated(win, &ev) {
            self.deliver(win, ev);
        } else if let (Event::Key(_), Some(question)) = (&ev, self.over_typing(win)) {
            self.raise(question);
        }
    }

    /// The program hears something, so any window may differ from its last frame; `quiet` as
    /// [`SlotChanged::heard`](crate::changed::SlotChanged::heard) has it.
    pub(crate) fn heard(&mut self, quiet: bool) {
        for s in &mut self.slots {
            s.blink.heard();
            s.changed.heard(quiet);
        }
    }

    /// `ev` to `win` past the modal gate, for an event the host raises itself.
    pub(crate) fn deliver(&mut self, win: WinId, ev: Event) {
        self.heard(quiet(&ev));
        let motion = matches!(ev, Event::Pointer(crate::PointerInput::Motion { .. }));
        self.shape.motion_for = motion.then_some(win);
        match self.slots.iter().find(|s| s.id == win) {
            Some(s) => self.ctx.aim(s),
            // A hidden main window still takes events without a surface (a `Wake`, a blink); a
            // child with no surface is gone, and a drop that landed on it is let go.
            None if win == MAIN => self.ctx.flyout = None,
            None => {
                if let Event::DragLeave { landed: Some(drop) } = ev {
                    self.field_landed.remove(&drop);
                }
                return;
            }
        }
        if let Event::Pointer(p) = &ev
            && let Some((x, y)) = p.position()
        {
            let fine = self.fine_pointer.take();
            let at = fine.filter(|f| (f.0 as i32, f.1 as i32) == (x, y));
            self.app.pointer_at(win, at.unwrap_or((f64::from(x), f64::from(y))));
        }
        if matches!(ev, Event::Focus(_) | Event::Resized) {
            for s in &mut self.slots {
                s.access.state.dirty = true;
            }
        }
        if crate::filebox::owns(win) && win != crate::filebox::LOGIN_BOX {
            return self.file_box_event(win, ev);
        }
        let login = crate::filebox::login(&mut *self.app, &self.file_box, win);
        let held = match login.and_then(|host| host.login_form()) {
            Some(form) => keys::form_holds_back(form, &ev),
            None => self.app.holds_back(win, &ev),
        };
        if held {
            return;
        }
        let blink = ev == Event::Blink;
        let left = matches!(ev, Event::Pointer(crate::PointerInput::Leave));
        if self.edit_menu_event(win, &ev) {
            return;
        }
        if self.file_dialog_clipboard(win, &ev) {
            return;
        }
        if let Some((reply, changed)) = self.field_drop(win, &ev) {
            self.reread(win, &reply);
            self.apply(win, reply);
            if changed != reprisekit::controls::form::Event::None {
                self.send(win, Event::FieldDropped(changed));
            }
            return;
        }
        filedlg::thumbs_on(&mut *self.app, win, &self.ctx.wake);
        if ev == Event::Tick && filedlg::tick(&mut *self.app, win, &self.ctx) {
            let tick = filedlg::ticking(&mut *self.app, win);
            let reply = Reply { redraw: true, tick, ..Reply::default() };
            return self.apply(win, reply);
        }
        // Read off the live offer: sctk calls `selection` for a new offer but not for a cleared one.
        let offer = self.selection_offer();
        CLIPBOARD.set(offer.map_or_else(Clipboard::default, |o| Clipboard {
            text: o.with_mime_types(text_mime).is_some(),
            files: o.with_mime_types(paste_source).is_some(),
            own_files: offered_here(&o),
            image: o.with_mime_types(image_mime).is_some(),
        }));
        FOCUS_CUES.set(self.slots.iter().any(|s| s.id == win && s.cues.focus));
        let reply = match crate::filebox::login(&mut *self.app, &self.file_box, win) {
            Some(host) => host.login_event(&ev, &self.ctx),
            None => formscroll::event(&mut *self.app, win, ev, &mut self.ctx),
        };
        let mut reply = reply.with_clipboard(keys::take_clipboard());
        let bar = formscroll::bar_room(&mut *self.app, win, &self.ctx);
        if let Some(s) = self.slot_mut(win) {
            s.bar_room = bar;
        }
        reply.tick |= self.ctx.want_tick.take() || filedlg::ticking(&mut *self.app, win);
        if self.ctx.want_export.take() {
            self.export_main();
        }
        let tip = keys::take_tip_waits();
        if let Some(s) = self.slot_mut(win) {
            // A program answers a blink by ticking its forms itself, past this note.
            s.tip_waits = tip || (blink && s.tip_waits);
            if blink && let Some(o) = s.offered.as_mut().filter(|o| o.waiting()) {
                reply.redraw |= o.tick();
            }
            if left && let Some(o) = s.offered.take() {
                reply.redraw |= o.shown().is_some();
            }
        }
        self.arm_blink();
        if !blink {
            self.reread(win, &reply);
        }
        self.apply(win, reply);
    }

    fn reread(&mut self, win: WinId, reply: &Reply) {
        for s in &mut self.slots {
            s.access.state.dirty |= redraws(reply, win, s.id);
        }
    }

    /// `true` when the program does not get `ev`. The menu shows on popups
    /// ([`menupopup`](crate::menupopup)), so only a pending right press draws the window again.
    fn edit_menu_event(&mut self, win: WinId, ev: &Event) -> bool {
        let Some(i) = self.slots.iter().position(|s| s.id == win) else {
            return false;
        };
        if self.app.keeps_canvas(win) {
            return false;
        }
        let cx = self.ctx.menu_ctx();
        let paste = self.clipboard_text();
        let out = self.edit_menu.event(win, ev, self.slots[i].spot.as_ref(), paste, &cx);
        self.slots[i].dirty |= self.edit_menu.is_pending(win);
        self.slots[i].access.state.dirty |=
            matches!(out, editmenu::Outcome::Redraw | editmenu::Outcome::Run(_));
        match out {
            editmenu::Outcome::Pass => false,
            editmenu::Outcome::Taken => true,
            editmenu::Outcome::Redraw => {
                self.menu_changed(win);
                true
            }
            editmenu::Outcome::Run(k) => {
                self.send(win, Event::Key(k));
                true
            }
        }
    }

    /// None unless `ev` is a drag over the window's drop form or a tick while one rests on it.
    fn field_drop(
        &mut self,
        win: WinId,
        ev: &Event,
    ) -> Option<(Reply, reprisekit::controls::form::Event)> {
        let drag = matches!(
            ev,
            Event::DragEnter { .. }
                | Event::DragMotion { .. }
                | Event::DragFiles { .. }
                | Event::DragLeave { .. }
                | Event::DragLanded { .. }
                | Event::DragDrop { .. }
        );
        let was = self.field_drag.filter(|(w, _)| *w == win).map(|(_, h)| h);
        let mut hover = was;
        if !drag && !(hover.is_some() && *ev == Event::Tick) {
            return None;
        }
        let base = self.ctx.base_px();
        let landed = &mut self.field_landed;
        let out = if let Some(DropForm { form, px }) = self.app.drop_form(win) {
            let px = px.unwrap_or_else(|| form.units().px(base));
            fielddrop::event(form, &mut hover, landed, ev, &self.ctx.text, px)
        } else if let Some(mut file) = self.app.drop_file_dialog(win) {
            let px = self.ctx.form_units().px(base);
            fielddrop::event(&mut file, &mut hover, landed, ev, &self.ctx.text, px)
        } else {
            return fielddrop::orphan(landed, ev);
        };
        // A drop's data can come while another drag hovers another window.
        if hover != was {
            self.field_drag = hover.map(|h| (win, h));
        }
        out
    }

    fn arm_tick(&mut self, win: WinId) {
        if self.ticking.contains(&win) {
            return;
        }
        self.ticking.push(win);
        crate::timers::once(&self.loop_handle, Duration::from_millis(TICK_MS), move |host| {
            host.ticking.retain(|w| *w != win);
            if host.slots.iter().any(|s| s.id == win) {
                host.send(win, Event::Tick);
            }
        });
    }

    pub(crate) fn apply(&mut self, win: WinId, mut reply: Reply) {
        // First: a resize below hears its own reply, which takes the box down.
        if let Some(w) = reply.withdrawn.and_then(|w| self.toplevel(w)) {
            send_tag(self.tag_manager.as_ref(), w, reprisebus::tagmark::WITHDRAWN);
        }
        let named = reply.names();
        for s in &mut self.slots {
            let named = named && s.id == win;
            s.blink.answered(named && reply.unchanged);
            if named {
                s.changed.named();
            }
        }
        if let Some(s) = self.slot_mut(win) {
            if let Some(by) = reply.scrolled.take() {
                s.changed.scroll(by);
            }
            s.changed.add(std::mem::take(&mut reply.changed));
        }
        let shape = reply.pointer.or(keys::take_pointer());
        if self.shape.motion_for.take() == Some(win)
            && self.shape.on_window
            && self.pointer_in == Some(win)
        {
            self.shape.ask(shape);
        }
        if reply.redraw
            && let Some(s) = self.slot_mut(win)
        {
            s.dirty = true;
        }
        if reply.redraw_all {
            for s in self.slots.iter_mut() {
                s.dirty = true;
            }
        }
        for s in self.slots.iter_mut() {
            s.dirty |= reply.redraw_wins.contains(&s.id);
        }
        if reply.quit {
            self.exit = true;
        }
        // A resizable program's minimum can change with its text (a list widened for it).
        if !self.app.fixed()
            && self
                .slots
                .iter()
                .any(|s| s.id == MAIN && s.configured && s.declared != self.limits(MAIN))
        {
            self.refit(MAIN);
        }
        // Diffed after every event, not just `win`'s: a dialog's event
        // (Open, Save As) often retitles the main window.
        let title = self.app.title();
        let caption = self.app.caption(MAIN);
        let tag = match self.slots.iter().any(|s| s.id == MAIN && s.caption != caption) {
            true => self.tag_of(MAIN, caption),
            false => "",
        };
        let tags = self.tag_manager.clone();
        if let Some(s) = self.slot_mut(MAIN) {
            if s.title != title {
                s.access.state.dirty = true;
                s.title = title.clone();
                if let Some(w) = s.window.toplevel() {
                    w.set_title(crate::wire::text(&title));
                }
            }
            if s.caption != caption
                && let Some(w) = s.window.toplevel()
            {
                s.caption = caption;
                send_tag(tags.as_ref(), w, tag);
            }
        }
        let icon = self.app.window_icon(MAIN);
        let (icons, qh) = (self.icon_manager.clone(), self.qh.clone());
        if let Some(s) = self.slot_mut(MAIN)
            && s.icon != icon
            && let Some(w) = s.window.toplevel()
        {
            s.icon = icon;
            crate::windows::send_icon(icons.as_ref(), &qh, w, icon);
        }
        if let Some(text) = reply.copy {
            self.copy(text);
        }
        for done in reply.cut_moved {
            self.cut_moved(done);
        }
        if let Some(copy) = reply.copy_later {
            self.copy_later(copy);
        }
        if let Some(clip) = reply.copy_files {
            self.copy_files(clip);
        }
        // Before this reply's own pastes.
        if reply.drop_pastes {
            self.paste_wait.forget();
        }
        if reply.paste {
            self.paste(win);
        }
        if let Some(text) = reply.copy_primary {
            self.copy_primary(text);
        }
        if reply.paste_primary {
            self.paste_primary(win);
        }
        if reply.paste_files {
            self.paste_files(win);
        }
        if let Some(png) = reply.copy_image {
            self.copy_image(png);
        }
        if reply.paste_image {
            self.paste_image(win);
        }
        for argv in reply.spawn {
            self.start(win, argv, reply.spawn_dir.clone(), reply.spawn_app.clone());
        }
        for (argv, dir, app) in reply.spawn_each {
            self.start(win, argv, dir, app);
        }
        for _ in 0..reply.handoffs {
            self.hand(win);
        }
        if let Some(accept) = reply.drag_accept {
            self.drag_accept(win, accept);
        }
        if let Some(action) = reply.answer_drop {
            self.answer_drop(action);
        }
        if let Some(out) = reply.start_drag {
            self.start_drag(win, *out);
        }
        if reply.redraw_drag
            && let Some(scale) =
                self.drag_out.as_ref().and_then(|o| o.icon.as_ref()).map(|i| i.scale)
        {
            self.draw_drag_icon(scale);
        }
        if reply.resize {
            self.begin_resize(win, xdg_toplevel::ResizeEdge::BottomRight);
        }
        let fixed = self.app.fixed();
        let mut resized = false;
        let bar = self.bar_room(MAIN);
        if let Some(size) = wants_size(&*self.app, &self.ctx, bar, &mut self.wanted) {
            reply.size = reply.size.or(Some(size));
            self.mark_dirty(MAIN);
        }
        if let Some(size) = reply.size
            && let Some(s) = self.slot_mut(MAIN)
        {
            s.fit.picked = sane_size(size);
            let size = bounded(s.fit.picked, s.fit.bounds);
            if s.fit.size != size {
                resized = true;
                s.fit.size = size;
                s.sized();
                if fixed && let Some(w) = s.window.toplevel() {
                    let (w_, h_) = (size.0 as u32, size.1 as u32);
                    w.set_min_size(Some((w_, h_)));
                    w.set_max_size(Some((w_, h_)));
                }
            }
            s.fit.own = true;
            s.fit.given = None;
            s.fit.held = (true, true);
        }
        if resized {
            self.send(MAIN, Event::Resized);
        }
        if reply.tick {
            self.arm_tick(win);
        }
        if crate::tip::take_came_up() {
            crate::timers::once(&self.loop_handle, crate::tip::STAY, move |host| {
                if host.slots.iter().any(|s| s.id == win) {
                    host.send(win, Event::Tick);
                }
            });
        }
        for w in reply.tick_wins {
            self.arm_tick(w);
        }
        self.sync_main();
        self.follow_file_box(win);
        // A closed box's slot goes here, before the next event: End Task asks the window it
        // covered to close right after it.
        self.sync_children();
        self.sync_flyout();
        self.sync_inhibitor();
        self.sync_awake();
        self.sync_on_top();
        self.sync_reopen();
        self.sync_bare_captions();
        // An `Ask` drop cannot outlive the window answering it.
        if let Some(a) = &self.asked_drop
            && !self.slot_of_id(a.win)
            && let Some(a) = self.asked_drop.take()
        {
            a.offer.destroy();
        }
        if let Some((id, handoff)) = reply.activate
            && let Some(s) = self.slots.iter_mut().find(|s| s.id == id)
        {
            s.dirty |= s.cues.reopen(handoff.by_key);
            match (crate::wire::token(handoff.token), &self.activation) {
                (Some(token), Some(activation)) => {
                    activation.activate::<Host>(s.window.wl_surface(), token);
                }
                // A token of our own, minted while another client holds the keyboard, only
                // flags the window's task button.
                (None, Some(_)) => self.raise(id),
                (_, None) => {}
            }
        }
        if let Some(id) = reply.raise {
            self.raise(id);
        }
        if let (Some(id), Some(bell)) = (reply.bell, &self.system_bell)
            && let Some(s) = self.slot(id)
        {
            bell.ring(Some(s.window.wl_surface()));
        }
        if let Some(on) = reply.fullscreen
            && let Some(w) = self.slot_mut(MAIN).and_then(|s| s.window.toplevel())
        {
            match on {
                true => w.set_fullscreen(None),
                false => w.unset_fullscreen(),
            }
        }
        self.drain_head_requests();
        self.give_hands();
    }
}

/// The toplevel `win` belongs to: the window up its chain of [`Extended::parent`](crate::Extended::parent)s
/// that has none, or `MAIN`.
pub(crate) fn root_of(win: WinId, parent: impl Fn(WinId) -> Option<WinId>) -> WinId {
    let mut w = win;
    // A chain is a dialog over a dialog at most; the bound stops a loop a program made.
    for _ in 0..8 {
        if w == MAIN {
            break;
        }
        match parent(w) {
            Some(p) if p != w => w = p,
            _ => break,
        }
    }
    w
}

/// Whether an answer to `ev` that asks for nothing is believed to have changed nothing.
pub(crate) fn quiet(ev: &Event) -> bool {
    use crate::PointerInput::{Motion, Wheel};
    matches!(ev, Event::Tick | Event::Pointer(Motion { .. } | Wheel { .. }))
}

pub(crate) fn redraws(reply: &Reply, win: WinId, id: WinId) -> bool {
    (reply.draws() && id == win) || reply.redraw_all || reply.redraw_wins.contains(&id)
}

/// The newest with the same toplevel, or for a window that stands `beside` its family's boxes
/// ([`stands_beside`]), the newest over it.
pub(crate) fn modal_over(
    win: WinId,
    beside: bool,
    slots: impl Iterator<Item = (WinId, bool)>,
    parent: impl Fn(WinId) -> Option<WinId>,
) -> Option<WinId> {
    let root = root_of(win, &parent);
    top_modal(slots.filter(|&(id, _)| match beside {
        true => over(id, win, &parent),
        false => root_of(id, &parent) == root,
    }))
}

/// Whether `win` is up `id`'s chain of parents.
fn over(id: WinId, win: WinId, parent: impl Fn(WinId) -> Option<WinId>) -> bool {
    let mut w = id;
    for _ in 0..8 {
        match parent(w) {
            Some(p) if p == win => return true,
            Some(p) if p != w => w = p,
            _ => return false,
        }
    }
    false
}

/// Whether a window takes input beside a box over another window of its family. The compositor
/// gives it the keyboard by the same facts.
pub(crate) fn stands_beside(caption: crate::Caption, modal: bool, password: bool) -> bool {
    use crate::Caption::{Device, Prompt};
    password || caption == Device || caption == Prompt && !modal
}

/// The newest, since each child maps over the ones before it.
pub(crate) fn top_modal(slots: impl Iterator<Item = (WinId, bool)>) -> Option<WinId> {
    slots.filter(|&(_, modal)| modal).map(|(id, _)| id).last()
}

/// Ungated in `before`, gated in `after`.
pub(crate) fn newly_covered(
    before: &[(WinId, Option<WinId>)],
    after: &[(WinId, Option<WinId>)],
) -> Vec<WinId> {
    let was_free = |id: WinId| before.iter().any(|&(b, m)| b == id && m.is_none());
    after.iter().filter(|&&(id, m)| m.is_some() && was_free(id)).map(|&(id, _)| id).collect()
}

/// The windows whose parent was open in `before` and is not now. The main window going hidden
/// orphans nothing: its children then stand as plain toplevels.
pub(crate) fn orphaned(
    before: &[WinId],
    after: &[WinId],
    parent: impl Fn(WinId) -> Option<WinId>,
) -> Vec<WinId> {
    (after.iter().copied())
        .filter(|&w| {
            parent(w).is_some_and(|p| p != MAIN && before.contains(&p) && !after.contains(&p))
        })
        .collect()
}

/// Input goes to the modal child alone. A flyout is exempt: it covers the whole output, the modal
/// child included, so gating it would leave nothing that takes input.
pub(crate) fn input_blocked(ev: &Event, modal: Option<WinId>, win: WinId, flyout: bool) -> bool {
    let gated = matches!(
        ev,
        Event::Key(_)
            | Event::SuperKey(_)
            | Event::KeyUp(_)
            | Event::Pointer(_)
            | Event::DragEnter { .. }
            | Event::DragMotion { .. }
            | Event::DragFiles { .. }
            | Event::DragLanded { .. }
            | Event::DragDrop { .. }
            | Event::CloseRequest
    );
    gated && !flyout && modal.is_some_and(|m| m != win)
}

/// Whether `ev` only edits the text of a field. Enter, Tab and the like, which leave the field, go
/// to the box over it instead, and so do access keys.
pub(crate) fn edits_text(ev: &Event) -> bool {
    match ev {
        Event::KeyUp(_) => true,
        Event::Key(k) if keys::is_modifier(k.sym) => true,
        Event::Key(k) => {
            let composes = !k.mods.ctrl && reprisekit::compose::makes_text(k.sym);
            !k.mods.alt && (k.edit.is_some() || composes)
        }
        _ => false,
    }
}

/// For a program's tests: whether the host hands `win` this `ev` over the windows `app` shows now.
#[doc(hidden)]
pub fn reaches(app: &impl crate::App, win: WinId, ev: &Event, ctx: &crate::Ctx) -> bool {
    let kids = app.children(ctx);
    let (caption, password) = (app.caption(win), app.takes_password(win));
    let beside = (kids.iter()).any(|c| c.id == win && stands_beside(caption, c.modal, password));
    let slots = kids.iter().map(|c| (c.id, c.modal));
    !input_blocked(ev, modal_over(win, beside, slots, |w| app.parent(w)), win, false)
}

/// The pointer's window counts because a hover tip ticks on the blink.
pub(crate) fn blink_target(
    focus: Option<WinId>,
    pointer_in: Option<WinId>,
    blinks: impl Fn(WinId) -> bool,
) -> Option<WinId> {
    [focus, pointer_in].into_iter().flatten().find(|&w| blinks(w))
}

/// `caret` is what the caret of a focused field in its last frame has turned; a label tip may wait
/// on the blinks too. The host's blink timer runs only while one window takes them.
pub(crate) fn takes_blinks(
    id: WinId,
    caret: Option<CaretBlink>,
    tip_waits: bool,
    focus: Option<WinId>,
) -> bool {
    (caret.is_some_and(|c| !c.rests()) && focus == Some(id)) || tip_waits
}
