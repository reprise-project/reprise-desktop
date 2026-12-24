//! Handing an event to the program and carrying out its `Reply`; a modal child gates input and
//! close requests.

use crate::clipboard::{
    CLIPBOARD_FILES, CLIPBOARD_IMAGE, CLIPBOARD_OWN_FILES, CLIPBOARD_TEXT, image_mime,
    offered_here, text_mime,
};
use crate::sizing::{bounded, sane_size};
use crate::windows::send_tag;
use crate::{DropForm, Event, Host, MAIN, Reply, WinId, editmenu, fielddrop, filedlg, keys};
use reprisekit::controls::menu::MenuCtx;
use reprisekit::raster::Rect;
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::protocols::xdg::shell::client::xdg_toplevel;
use std::time::Duration;

thread_local! {
    /// Set on the event loop's thread before each `App::event`.
    static FOCUS_CUES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the window of the event being handled shows its focus rectangles: it opened from the
/// keyboard, or a key came since ([`reprisekit::cues`]).
pub fn focus_cues() -> bool {
    FOCUS_CUES.get()
}

/// Stands in for the window's cues in a program's tests, on the calling thread.
#[doc(hidden)]
pub fn fake_focus_cues(on: bool) {
    FOCUS_CUES.set(on);
}

pub const TICK_MS: u64 = 50;

impl Host {
    /// The modal child gating `win`: the newest over `win`'s own window.
    fn modal(&self, win: WinId) -> Option<WinId> {
        let beside = (self.slots.iter()).any(|s| s.id == win && stands_beside(s.caption, s.modal));
        let slots = self.slots.iter().map(|s| (s.id, s.modal));
        modal_over(win, beside, slots, |w| self.parent_of(w))
    }

    /// Each window and the modal child gating its input, if any: none for a flyout or the modal
    /// itself.
    pub(crate) fn gates(&self) -> Vec<(WinId, Option<WinId>)> {
        self.slots.iter().map(|s| (s.id, self.gate(s.id))).collect()
    }

    /// The modal child gating `win`'s input, as [`Host::gates`].
    pub(crate) fn gate(&self, win: WinId) -> Option<WinId> {
        let flyout = (self.slots.iter()).any(|s| s.id == win && s.window.toplevel().is_none());
        self.modal(win).filter(|&m| m != win && !flyout)
    }

    /// The modal children open.
    pub(crate) fn boxes(&self) -> Vec<WinId> {
        (self.slots.iter())
            .filter(|s| s.modal)
            .map(|s| s.id)
            .collect()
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
        if let Some(s) = self.slot_mut(win) {
            s.access.state.dirty = true;
            s.dirty = true;
        }
    }

    pub(crate) fn gated(&self, win: WinId, ev: &Event) -> bool {
        let flyout = self
            .slots
            .iter()
            .any(|s| s.id == win && s.window.toplevel().is_none());
        input_blocked(ev, self.modal(win), win, flyout)
    }

    pub(crate) fn send(&mut self, win: WinId, ev: Event) {
        if !self.gated(win, &ev) {
            self.deliver(win, ev);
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
            // A hidden main window still takes events the host has no
            // surface for (a `Wake`, a blink); a child with no surface
            // does not exist at all, and a drop that landed on it is let go.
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
            self.app
                .pointer_at(win, at.unwrap_or((f64::from(x), f64::from(y))));
        }
        if matches!(ev, Event::Focus(_)) {
            for s in &mut self.slots {
                s.access.state.dirty = true;
            }
        }
        if crate::filebox::owns(win) {
            return self.file_box_event(win, ev);
        }
        if self.app.holds_back(win, &ev) {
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
        if ev == Event::Tick && filedlg::marquee_tick(&mut *self.app, win, &self.ctx) {
            let tick = filedlg::marquee_scrolls(&mut *self.app, win);
            let reply = Reply {
                redraw: true,
                tick,
                ..Reply::default()
            };
            return self.apply(win, reply);
        }
        // Read off the live offer: sctk calls `selection` for a new offer but not for a cleared one.
        let offer = self.selection_offer();
        CLIPBOARD_TEXT.set(
            offer
                .as_ref()
                .is_some_and(|o| o.with_mime_types(text_mime).is_some()),
        );
        CLIPBOARD_FILES.set(
            offer
                .as_ref()
                .is_some_and(|o| o.with_mime_types(reprisefs::fileclip::source).is_some()),
        );
        CLIPBOARD_OWN_FILES.set(offer.as_ref().is_some_and(offered_here));
        CLIPBOARD_IMAGE.set(offer.is_some_and(|o| o.with_mime_types(image_mime).is_some()));
        FOCUS_CUES.set(self.slots.iter().any(|s| s.id == win && s.cues.focus));
        let mut reply = self
            .app
            .event(win, ev, &mut self.ctx)
            .with_clipboard(keys::take_clipboard());
        reply.tick |= self.ctx.want_tick.take() || filedlg::marquee_scrolls(&mut *self.app, win);
        if self.ctx.want_export.take() {
            self.export_main();
        }
        let sheet = keys::take_sheet_size();
        if let Some(size) = sheet
            && win == MAIN
        {
            reply.size = reply.size.or(Some(size));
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
        if let Some(size) = sheet
            && win != MAIN
            && let Some(s) = self.slot_mut(win)
        {
            s.sheet = Some(size);
            self.refit(win);
        }
    }

    /// Mark the reader trees of the windows `reply` to `win` draws again for a rebuild.
    fn reread(&mut self, win: WinId, reply: &Reply) {
        for s in &mut self.slots {
            s.access.state.dirty |= redraws(reply, win, s.id);
        }
    }

    /// The edit menu's share of `ev` ([`editmenu`]); `true` when the program does not get it. The
    /// menu shows on popups ([`menupopup`](crate::menupopup)), so only a pending right press draws
    /// the window again. A window keeping its canvas has none.
    fn edit_menu_event(&mut self, win: WinId, ev: &Event) -> bool {
        let Some(i) = self.slots.iter().position(|s| s.id == win) else {
            return false;
        };
        if self.app.keeps_canvas(win) {
            return false;
        }
        let within = self.menu_within(self.slots[i].size);
        let cx = MenuCtx {
            text: &self.ctx.text,
            theme: &self.ctx.theme,
            px: self.ctx.theme.fonts.size_px,
            within,
        };
        let paste = self.clipboard_text();
        let out = self
            .edit_menu
            .event(win, ev, self.slots[i].spot.as_ref(), paste, &cx);
        self.slots[i].dirty |= self.edit_menu.is_pending(win);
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

    /// [`Ctx::menu_within`](crate::Ctx::menu_within) for a window `size` big.
    pub(crate) fn menu_within(&self, size: (i32, i32)) -> Rect {
        let (w, h) = self.ctx.output_size.unwrap_or(size);
        Rect::new(0, 0, w, h)
    }

    /// `ev` for window `win`'s drop form, when it has one and `ev` is a drag over it or a tick
    /// while one rests on it.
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
        let _ = self.loop_handle.insert_source(
            Timer::from_duration(Duration::from_millis(TICK_MS)),
            move |_, _, host: &mut Host| {
                host.ticking.retain(|w| *w != win);
                if host.slots.iter().any(|s| s.id == win) {
                    host.send(win, Event::Tick);
                }
                TimeoutAction::Drop
            },
        );
    }

    pub(crate) fn apply(&mut self, win: WinId, mut reply: Reply) {
        let named = reply.names();
        for s in &mut self.slots {
            let named = named && s.id == win;
            s.blink.answered(named && reply.unchanged);
            if named {
                s.changed.named();
            }
        }
        if let Some(s) = self.slot_mut(win) {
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
        // A resizable program's minimum can change with its text (a list widened for it): the
        // main window tells the compositor and grows to it.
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
        let tag = match self
            .slots
            .iter()
            .any(|s| s.id == MAIN && s.caption != caption)
        {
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
            && let Some(scale) = self
                .drag_out
                .as_ref()
                .and_then(|o| o.icon.as_ref())
                .map(|i| i.scale)
        {
            self.draw_drag_icon(scale);
        }
        if reply.resize {
            self.begin_resize(win, xdg_toplevel::ResizeEdge::BottomRight);
        }
        if reply.refit && !self.refit(win) {
            self.send(win, Event::Resized);
        }
        let fixed = self.app.fixed();
        let mut resized = false;
        if let Some(size) = reply.size
            && let Some(s) = self.slot_mut(MAIN)
        {
            s.picked = sane_size(size);
            let size = bounded(s.picked, s.bounds);
            if s.size != size {
                resized = true;
                s.left = Some(s.size);
                s.size = size;
                s.buffers = [None, None];
                s.pool = None;
                s.dirty = true;
                if fixed && let Some(w) = s.window.toplevel() {
                    let (w_, h_) = (size.0 as u32, size.1 as u32);
                    w.set_min_size(Some((w_, h_)));
                    w.set_max_size(Some((w_, h_)));
                }
            }
            s.own = true;
            s.given = None;
            s.held = (true, true);
        }
        if resized {
            self.send(MAIN, Event::Resized);
        }
        if reply.tick {
            self.arm_tick(win);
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
            && let Some(s) = self.slots.iter().find(|s| s.id == id)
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
    matches!(
        ev,
        Event::Tick | Event::Pointer(crate::PointerInput::Motion { .. })
    )
}

/// Whether `reply` to window `win` draws window `id` again.
pub(crate) fn redraws(reply: &Reply, win: WinId, id: WinId) -> bool {
    (reply.draws() && id == win) || reply.redraw_all || reply.redraw_wins.contains(&id)
}

/// The modal child among `slots` that gates `win`: the newest with the same toplevel, or for a
/// window that stands `beside` its family's boxes ([`stands_beside`]), the newest over it.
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

/// Whether a window takes input beside a box over another window of its family: a prompt that
/// does not block, such as a job's progress box. The compositor's focus reads the same two facts:
/// the `prompt` tag and no `set_modal`.
pub(crate) fn stands_beside(caption: crate::Caption, modal: bool) -> bool {
    caption == crate::Caption::Prompt && !modal
}

/// The newest, since each child maps over the ones before it.
pub(crate) fn top_modal(slots: impl Iterator<Item = (WinId, bool)>) -> Option<WinId> {
    slots.filter(|&(_, modal)| modal).map(|(id, _)| id).last()
}

/// The windows ungated in `before` that a modal child gates in `after`.
pub(crate) fn newly_covered(
    before: &[(WinId, Option<WinId>)],
    after: &[(WinId, Option<WinId>)],
) -> Vec<WinId> {
    let was_free = |id: WinId| before.iter().any(|&(b, m)| b == id && m.is_none());
    after
        .iter()
        .filter(|&&(id, m)| m.is_some() && was_free(id))
        .map(|&(id, _)| id)
        .collect()
}

/// The windows open in `after` whose parent window was open in `before` and is not now: each
/// gets one close request. The main window going hidden orphans nothing, since its children
/// then stand as plain toplevels.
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

/// Whether `ev` on `win` is dropped because modal child `modal` is up:
/// keys, pointer and close requests go to that child alone, so a window
/// stays until the box over it is answered. A flyout is exempt: it sits
/// over the whole output, the modal child included, so gating it would
/// leave nothing on screen that takes input.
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

/// The keyboard's window if it `blinks` ([`takes_blinks`]), else the pointer's (a hover tip
/// ticks on the blink), else none.
pub(crate) fn blink_target(
    focus: Option<WinId>,
    pointer_in: Option<WinId>,
    blinks: impl Fn(WinId) -> bool,
) -> Option<WinId> {
    [focus, pointer_in]
        .into_iter()
        .flatten()
        .find(|&w| blinks(w))
}

/// Whether window `id` takes caret blinks: it holds the keyboard and its last frame drew a
/// focused field's `caret`, or a label tip waits on it. The host's blink timer runs only while
/// one window does.
pub(crate) fn takes_blinks(id: WinId, caret: bool, tip_waits: bool, focus: Option<WinId>) -> bool {
    (caret && focus == Some(id)) || tip_waits
}
