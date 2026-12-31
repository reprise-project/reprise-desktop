//! Opening, raising, focusing, minimising and closing dialogs on the stack.

use std::sync::atomic::Ordering;

use reprisekit::cues::Cues;
use reprisekit::pointer::DoubleClick;

use crate::caret::Editor;
use crate::compositor::{SceneOwner, State};
use crate::console::Side;
use crate::dialog::{self, Dialog, DialogLayout, Kind as FormKind, Placement, Style};
use crate::glass::Backdrop;
use crate::input::Interaction;
use crate::keyroute::KeyRoute;

use super::*;

/// Why a box left the stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gone {
    /// Its own answer, or its owner, closed it.
    Closed,
    /// The stack was cleared under it: a Welcome panel, a session end, the last output unplugged.
    TornDown,
}

/// How far the outputs `was` moved to be `now`; None once one changed or moved by itself.
fn moved_as_one(was: &[(Rect, f64)], now: &[(Rect, f64)]) -> Option<(i32, i32)> {
    let (a, b) = (was.first()?.0, now.first()?.0);
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let moved = was.iter().map(|&(r, scale)| (Rect { x: r.x + dx, y: r.y + dy, ..r }, scale));
    moved.eq(now.iter().copied()).then_some((dx, dy))
}

impl State {
    pub(crate) fn dialog_index(&self, id: u64) -> Option<usize> {
        self.dialogs.views.iter().position(|v| v.id == id)
    }

    /// Show `d`, placed per `d.placement` on the output under the pointer. A dialog with the same
    /// `identity` is raised instead of reopened, its cues out when a key asked ([`Cues::reopen`]).
    /// A Welcome panel takes the screen alone and closes the switchers; any other dialog waits in
    /// `held` while one is up, as the location prompt does behind a prompt with the keyboard
    /// ([`crate::promptqueue`]), and otherwise opened under the 3D switcher joins its stack
    /// (`flip_join`) and stays hidden until its cards land (`flip_hide_dialog`).
    pub fn open_dialog(&mut self, d: Dialog) {
        self.open_dialog_id(d);
    }

    /// [`State::open_dialog`], returning the id of the dialog shown or raised; None while it is
    /// held.
    pub(crate) fn open_dialog_id(&mut self, d: Dialog) -> Option<u64> {
        if matches!(d.style, Style::Welcome(_)) {
            self.switcher_cancel();
            self.close_all_dialogs();
            return self.open_view(d, None);
        }
        let locates = crate::location::asker(&d);
        if locates.is_some() && self.front_prompt().is_some() || self.dialog_is_modal() {
            let held = &mut self.dialogs.held;
            match held.iter().position(|h| h.identity() == d.identity()) {
                Some(i) => held[i] = d,
                None => held.push(d),
            }
            return None;
        }
        // It comes by itself, so a prompt keeps the keyboard.
        if self.turns.answers_job() && self.front_prompt().is_some() {
            return self.open_dialog_behind(d);
        }
        let same = self.dialogs.views.iter().position(|v| v.dialog.identity() == d.identity());
        match same {
            Some(i) => {
                let v = &mut self.dialogs.views[i];
                let id = v.id;
                let shown = v.cues.reopen(self.key_input.last_key_input);
                self.raise_dialog(i);
                if shown && let Some(j) = self.dialog_index(id) {
                    self.redraw_dialog(j);
                }
                Some(id)
            }
            None => {
                let elsewhere = locates.is_some_and(|app| self.locates_elsewhere(app));
                self.open_view_as(d, None, !elsewhere)
            }
        }
    }

    /// [`State::open_dialog_id`] for a box the user did not wait for: it opens without the keyboard,
    /// under the dialogs when one of them has it.
    pub(crate) fn open_dialog_behind(&mut self, d: Dialog) -> Option<u64> {
        if self.dialog_is_modal() {
            return self.open_dialog_id(d);
        }
        let up = (self.dialogs.views.iter()).find(|v| v.dialog.identity() == d.identity());
        match up.map(|v| v.id) {
            Some(id) => Some(id),
            None => self.open_view_as(d, None, false),
        }
    }

    /// Show `d` over the top dialog as its child, which takes the keyboard and the parent's pointer input.
    pub(super) fn open_dialog_over(&mut self, d: Dialog) {
        let parent = self.dialogs.views.last().map(|v| v.id);
        self.open_view(d, parent);
    }

    /// Show `d` as the child of `parent`, raised first; on its own when `parent` is closed or None.
    pub(crate) fn open_dialog_over_id(&mut self, d: Dialog, parent: Option<u64>) {
        match parent.and_then(|id| self.dialog_index(id)) {
            Some(i) => {
                self.raise_dialog(i);
                self.open_view(d, parent);
            }
            None => self.open_dialog(d),
        }
    }

    /// [`State::open_dialog_over_id`] for an answer that can come late: once the user went on
    /// elsewhere than in `parent`, it opens without the keyboard.
    pub(crate) fn open_answer_over(&mut self, d: Dialog, parent: u64) {
        if self.active_dialog_id() == Some(parent) {
            self.open_dialog_over_id(d, Some(parent));
        } else {
            self.open_view_as(d, Some(parent), false);
        }
    }

    /// The output a dialog with no parent opens on: [`State::input_output`], else the first.
    pub(crate) fn new_dialog_output(&self) -> Option<Output> {
        (self.input_output()).or_else(|| self.scene.outputs().first().cloned())
    }

    /// Show `d` on top, as `parent`'s child when given; returns its view, None with no output to
    /// show it on.
    pub(crate) fn open_view(&mut self, d: Dialog, parent: Option<u64>) -> Option<u64> {
        self.open_view_as(d, parent, true)
    }

    /// [`State::open_view`], taking the keyboard only when `keyboard` is set.
    fn open_view_as(&mut self, mut d: Dialog, parent: Option<u64>, keyboard: bool) -> Option<u64> {
        let owner = (parent.and_then(|id| self.dialog_index(id)))
            .map(|i| &self.dialogs.views[i])
            .filter(|v| self.scene.outputs().contains(&v.output))
            .map(|v| {
                let (w, h) = v.layout.size;
                (Rect::new(v.x, v.y, w, h), v.output.clone())
            });
        let out = match (&owner, d.placement) {
            (Some((_, out)), _) => out.clone(),
            (None, Placement::Over(r) | Placement::ClearOf(r)) => {
                let (x, y) = (r.x + r.width / 2, r.y + r.height / 2);
                (self.output_at(f64::from(x), f64::from(y))).or_else(|| self.new_dialog_output())?
            }
            (None, _) => self.new_dialog_output()?,
        };
        let area = self.usable_area(Some(&out));
        if area.width <= 0 {
            return None;
        }
        let scale = self.draw_scale_at(Some(&out));
        let theme = &self.config.theme;
        d.fit_in(theme, &self.text, (area.width, area.height), scale);
        let layout = DialogLayout::compute_at(theme, &d, scale);
        let (x, y) = match d.placement {
            Placement::ByStart => {
                dialog::by_start(area, self.bar_placement(&out).edge, layout.size)
            }
            Placement::Over(frame) => dialog::over_owner(frame, area, layout.size),
            Placement::ClearOf(other) => dialog::clear_of(other, area, layout.size),
            Placement::Center => match owner {
                Some((frame, _)) => dialog::over_owner(frame, area, layout.size),
                None => crate::window::keep_inside(
                    (
                        area.x + (area.width - layout.size.0) / 2,
                        area.y + (area.height - layout.size.1) / 2,
                    ),
                    layout.size,
                    area,
                ),
            },
            Placement::CenterAs(h) => crate::window::keep_inside(
                (area.x + (area.width - layout.size.0) / 2, area.y + (area.height - h) / 2),
                layout.size,
                area,
            ),
            Placement::UpperThird => self.upper_third(&out, layout.size),
        };
        let side = crate::console::side_of(&out);
        let welcome = matches!(d.style, Style::Welcome(_));
        let sound = (d.icon.as_deref()).and_then(repriseaudio::sounds::Event::of_box_icon);
        let tree = self.scene.tree_create(self.layers.menu);
        self.scene.set_data(tree, Some(SceneOwner::Dialog(self.dialogs.views.len())));
        // Only `content` shows in the backdrop.
        let content = self.scene.buffer_create(tree);
        let glass_tree = self.scene.tree_create(tree);
        let backdrop = Backdrop::new();
        let buffer = self.scene.buffer_create(tree);
        crate::glass::leave_out(&mut self.scene, buffer);
        let list = self.scene.buffer_create(tree);
        crate::glass::leave_out(&mut self.scene, list);
        self.scene.set_position(tree, x, y);
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let view = DialogView {
            dialog: d,
            id,
            seq: crate::taskbar::next_seq(),
            anchor: usize::MAX,
            parent,
            layout,
            tree,
            content,
            content_shown: None,
            glass_tree,
            backdrop,
            buffer,
            list,
            x,
            y,
            output: out,
            field_press: DoubleClick::default(),
            wheel: Default::default(),
            icons: None,
            drawn_for: None,
            keyed: false,
            cues: Cues::opened(self.key_input.last_key_input),
            fade: None,
            pulse: None,
            rests: false,
            screens: (side, if welcome { self.screen_layout(side) } else { Vec::new() }),
        };
        let holder = self.active_dialog_id().filter(|_| !keyboard);
        self.dialogs.views.push(view);
        if let Some(sound) = sound {
            self.event_sound(sound);
        }
        if keyboard {
            self.activate_dialogs();
        } else if let Some(i) = holder.and_then(|id| self.dialog_index(id)) {
            self.raise_family(i);
        }
        self.blur_dialogs_without_keyboard();
        self.restart_caret();
        self.redraw_dialogs();
        self.sync_dialog_tasks(false);
        if welcome {
            self.grey_the_screens_under(id, State::show_grey_still);
        }
        self.flip_hide_dialog(tree);
        self.flip_join();
        // A still pointer gets no motion, so what lay under it (a desktop icon's tip) keeps the hover.
        if self.pointer_free() {
            self.owe_repoint(smithay::backend::input::InputTime::now(), std::time::Duration::ZERO);
        }
        Some(id)
    }

    /// Every output's box and scale on `side`, which a Welcome panel's stills were taken at.
    fn screen_layout(&self, side: Side) -> Vec<(Rect, f64)> {
        (self.scene.outputs().iter())
            .filter(|o| crate::console::side_of(o) == side)
            .map(|o| (self.layout_box(Some(o)), o.current_scale().fractional_scale()))
            .collect()
    }

    /// Freeze every output behind Welcome panel `id` and fade each to grey, as the panel's choice
    /// ends the whole session. Popups fading out (the menu that opened the panel) go first.
    /// `still` shows an output in grey on a new buffer, false for none; it runs once the panel
    /// has the keyboard, so windows and task buttons show inactive, with the panel's tree off.
    pub(crate) fn grey_the_screens_under(
        &mut self,
        id: u64,
        mut still: impl FnMut(&mut State, &Output, reprisescene::BufferId) -> bool,
    ) {
        let Some(v) = self.dialogs.views.iter().find(|v| v.id == id) else {
            return;
        };
        let (tree, x, y) = (v.tree, v.x, v.y);
        crate::popupfade::end_leaving(self);
        let outputs = self.scene.outputs().to_vec();
        self.scene.set_enabled(tree, false);
        let nodes: Vec<_> = self.without_debug_panels(false, |s| {
            (outputs.iter())
                .filter_map(|o| {
                    let node = s.scene.buffer_create(tree);
                    if !still(s, o, node) {
                        s.scene.destroy(node);
                        return None;
                    }
                    let b = s.layout_box(Some(o));
                    s.scene.lower_to_bottom(node);
                    crate::glass::leave_out(&mut s.scene, node);
                    s.scene.set_position(node, b.x - x, b.y - y);
                    s.scene.buffer_set_dest_size(node, Some((b.width, b.height).into()));
                    Some(node)
                })
                .collect()
        });
        self.scene.set_enabled(tree, true);
        self.fade_in_stills(id, nodes);
    }

    /// Fade dialog `id`'s still `nodes` in over [`FADE`], or show them at once under reduce motion.
    pub(super) fn fade_in_stills(&mut self, id: u64, nodes: Vec<reprisescene::BufferId>) {
        if self.config.effects.reduce_motion || nodes.is_empty() {
            return;
        }
        if let Some(v) = self.dialogs.views.iter_mut().find(|v| v.id == id) {
            for &node in &nodes {
                self.scene.set_opacity(node, 0.0);
            }
            let shown: Vec<_> = nodes.iter().map(|&n| n.into()).collect();
            v.fade = Some((nodes, std::time::Instant::now()));
            self.animate(crate::animclock::Anim::DialogFade);
            self.redraw_nodes(Vec::new(), &shown);
        }
    }

    pub(crate) fn dialog_covers(&self, index: usize, r: Rect) -> bool {
        self.dialogs.views.get(index).is_some_and(|v| {
            let (width, height) = v.layout.size;
            Rect::new(v.x, v.y, width, height).intersects(r)
        })
    }

    /// Move dialog `index` off `other`, the frame of `w` or a part of it that came up under it, and
    /// `w` itself where only that shows both whole; whether it had to.
    pub(crate) fn clear_dialog_of(
        &mut self,
        index: usize,
        w: crate::window::WindowId,
        other: Rect,
    ) -> bool {
        if !self.dialog_covers(index, other) {
            return false;
        }
        let whole = self.win(w).is_some_and(|w| w.frame_rect() == other);
        let v = &self.dialogs.views[index];
        let area = self.usable_area(Some(&v.output));
        let size = v.layout.size;
        let (x, y) = dialog::clear_of(other, area, size);
        let clear = !Rect::new(x, y, size.0, size.1).intersects(other);
        match dialog::share(other, area, size).filter(|_| whole && !clear) {
            Some((at, to)) => {
                self.move_dialog(index, at.0, at.1);
                self.move_to(w, to.0, to.1);
            }
            None => self.move_dialog(index, x, y),
        }
        true
    }

    /// Raise dialog `index` with its family (`raise_order`) and give the keyboard to the top one,
    /// or to the window standing over it (`window_over_dialog`).
    pub(crate) fn raise_dialog(&mut self, index: usize) {
        if index >= self.dialogs.views.len() {
            return;
        }
        let moved = self.raise_family(index);
        let activated = self.activate_dialogs();
        let blurred = self.blur_dialogs_without_keyboard();
        if activated || blurred || moved {
            self.restart_caret();
            self.redraw_dialogs();
            self.sync_dialog_tasks(false);
        }
        self.raise_windows_over_dialogs();
        if let Some(id) = self.dialogs.views.last().map(|v| v.id)
            && let Some(w) = self.window_over_dialog(id)
        {
            self.focus_family(w);
        }
    }

    /// Puts dialog `index` with its family (`raise_order`) on top; whether that moved any.
    fn raise_family(&mut self, index: usize) -> bool {
        let links: Vec<(u64, Option<u64>)> =
            self.dialogs.views.iter().map(|v| (v.id, v.parent)).collect();
        let order = raise_order(&links, index);
        let first_moved = order.iter().enumerate().position(|(k, &i)| k != i);
        if let Some(first) = first_moved {
            let mut old: Vec<Option<DialogView>> =
                std::mem::take(&mut self.dialogs.views).into_iter().map(Some).collect();
            self.dialogs.views = order.iter().filter_map(|&i| old[i].take()).collect();
            self.renumber_dialogs();
            for i in first..self.dialogs.views.len() {
                self.scene.raise_to_top(self.dialogs.views[i].tree);
            }
        }
        first_moved.is_some()
    }

    /// Keeps the windows standing over dialogs (`Window::over_dialog`) above every dialog, the
    /// last focused on top.
    fn raise_windows_over_dialogs(&mut self) {
        let over: Vec<_> = (self.focus_order.iter())
            .filter_map(|&w| self.win(w).filter(|x| x.over_dialog.is_some()))
            .map(|x| x.tree)
            .collect();
        for tree in over {
            self.scene.raise_to_top(tree);
        }
    }

    /// Whether the top dialog has the keyboard; a Welcome panel always does.
    pub fn dialog_has_keyboard(&self) -> bool {
        (self.dialogs.views.last())
            .is_some_and(|v| self.dialogs.active || matches!(v.dialog.style, Style::Welcome(_)))
    }

    /// Whether typing reaches the top dialog, which lights its field's caret and selection: it
    /// has the keyboard and nothing that takes presses ahead of it (the switchers, a menu, a
    /// popup with keys) is up.
    pub fn dialog_takes_typing(&self) -> bool {
        self.dialog_has_keyboard() && self.field_letter_route() == KeyRoute::Field(Editor::Dialog)
    }

    /// The active dialog: the top one while it has the keyboard. Its task button draws pushed in.
    pub fn active_dialog_id(&self) -> Option<u64> {
        self.dialogs.views.last().filter(|_| self.dialog_has_keyboard()).map(|v| v.id)
    }

    /// Whether the top dialog is a Welcome panel, which keeps the keyboard even from Alt+Tab.
    pub fn dialog_is_modal(&self) -> bool {
        self.dialogs.views.last().is_some_and(|v| matches!(v.dialog.style, Style::Welcome(_)))
    }

    /// After the stack or keyboard changed: a dialog that took the keyboard closes the clock's
    /// popup (which owns every press), the consent gate follows the keyboard, and the taskbars
    /// redraw when some dialog has a button or `closed_one` had one.
    fn sync_dialog_tasks(&mut self, closed_one: bool) {
        let holder = self.active_dialog_id();
        if holder.is_some() && holder != self.dialogs.keyboard_holder {
            crate::calendarview::close(self);
        }
        self.raise_front_prompt();
        self.follow_consent_keyboard();
        if closed_one || self.dialogs.views.iter().any(|v| v.dialog.on_taskbar()) {
            self.redraw_taskbars();
        }
    }

    /// Raise dialog `id` and give it the keyboard, as its task button click does; no-op when closed.
    pub fn focus_dialog(&mut self, id: u64) {
        if let Some(i) = self.dialog_index(id) {
            self.raise_dialog(i);
        }
    }

    /// Give the keyboard to the top dialog; the focused window goes inactive (`focus_top` returns it
    /// when the last dialog closes). Returns whether the dialogs lacked it before.
    fn activate_dialogs(&mut self) -> bool {
        if self.dialogs.active || self.keys_nowhere {
            return false;
        }
        self.dialogs.active = true;
        self.end_bar_keys();
        self.drop_window_focus();
        true
    }

    /// A window took the focus: dialogs go inactive. No-op when they lacked the keyboard.
    pub fn deactivate_dialogs(&mut self) {
        if !self.dialogs.active {
            return;
        }
        self.dialogs.active = false;
        self.blur_dialogs_without_keyboard();
        self.redraw_dialogs();
        self.sync_dialog_tasks(false);
    }

    /// Keep the underlines on the dialog with the keyboard only; whether any others hid.
    fn blur_dialogs_without_keyboard(&mut self) -> bool {
        let keyboard = self.dialog_has_keyboard().then(|| self.dialogs.views.len() - 1);
        blur_cues_without_keyboard(self.dialogs.views.iter_mut().map(|v| &mut v.cues), keyboard)
    }

    /// The close bind on the top dialog: it answers as its close box does ([`Dialog::dismiss`]).
    pub fn dismiss_dialog(&mut self) {
        if let Some(out) = self.dialogs.views.last().map(|v| v.dialog.dismiss()) {
            self.apply_dialog(out);
        }
    }

    pub(super) fn close_dialog(&mut self) {
        if let Some(i) = self.dialogs.views.len().checked_sub(1) {
            self.close_dialog_at(i);
        }
    }

    /// Close dialog `index` for its own answer or for its owner ([`Gone::Closed`]).
    pub fn close_dialog_at(&mut self, index: usize) {
        self.remove_dialog(index, Gone::Closed);
    }

    fn remove_dialog(&mut self, index: usize, gone: Gone) {
        let v = self.dialogs.views.remove(index);
        let consent = v.dialog.form().is_some_and(|f| f.open_page().is_consent());
        let on_taskbar = v.dialog.on_taskbar();
        self.destroy_dialog(v, gone);
        self.settle_dialogs();
        self.sync_dialog_tasks(on_taskbar);
        if gone == Gone::Closed {
            if consent {
                self.next_prompt(false);
            }
            self.raise_held(true);
        }
    }

    /// Once no Welcome panel is up, open the boxes that waited for it, those still wanted, and
    /// offer the End Programs a panel cleared away. Without `keyboard` the boxes open without it,
    /// and no End Program is offered. A location prompt behind a prompt with the keyboard is held
    /// again.
    pub(crate) fn raise_held(&mut self, keyboard: bool) {
        if self.dialog_is_modal() {
            return;
        }
        let held = std::mem::take(&mut self.dialogs.held);
        let opens = !held.is_empty();
        for d in held {
            if self.still_wanted(&d) {
                match keyboard {
                    true => self.open_dialog_id(d),
                    false => self.open_dialog_behind(d),
                };
            }
        }
        if opens {
            crate::location::icons_landed(self);
            crate::sessionend::icons_landed(self);
        }
        if keyboard {
            self.offer_due_ends();
        }
    }

    /// Whether a box that waited under a Welcome panel still has someone asking.
    fn still_wanted(&self, d: &Dialog) -> bool {
        match &d.style {
            Style::Form(f) => match &f.kind {
                FormKind::EndSession => crate::sessionend::prompting(self),
                FormKind::Location(desktop_id) => crate::location::waiting(self, desktop_id),
                FormKind::Message(_) => d.end_program_proc().is_none_or(|p| self.hangs(p)),
                FormKind::Run
                | FormKind::Rename(_)
                | FormKind::EaseOfAccess
                | FormKind::Power(_) => true,
            },
            Style::Welcome(_) | Style::TrayCustomize(_) => true,
        }
    }

    /// After dialogs left the stack: redraw the new top, or return the keyboard to the windows
    /// when no dialog is left.
    fn settle_dialogs(&mut self) {
        self.renumber_dialogs();
        if self.dialogs.views.is_empty() {
            self.stop_caret();
            if self.dialogs.active {
                self.dialogs.active = false;
                self.focus_top();
            }
        } else {
            self.restart_caret();
            self.redraw_top_dialog();
        }
    }

    /// Clear the stack for a Welcome panel or a session end ([`Gone::TornDown`]).
    pub fn close_all_dialogs(&mut self) {
        while let Some(i) = self.dialogs.views.len().checked_sub(1) {
            self.remove_dialog(i, Gone::TornDown);
        }
    }

    /// One frame of every still fading in; whether one still fades.
    pub(crate) fn dialog_fade_step(&mut self, now: std::time::Instant) -> bool {
        let mut fading = false;
        let mut shown = Vec::new();
        for v in &mut self.dialogs.views {
            let Some((nodes, at)) = &v.fade else {
                continue;
            };
            let t =
                (now.saturating_duration_since(*at).as_secs_f32() / FADE.as_secs_f32()).min(1.0);
            for &node in nodes {
                self.scene.set_opacity(node, t);
                shown.push(node.into());
            }
            if t < 1.0 {
                fading = true;
            } else {
                v.fade = None;
            }
        }
        // A still faded to nothing yet shows on no output, so every output is asked.
        let on = match shown.is_empty() {
            true => Vec::new(),
            false => self.scene.outputs().to_vec(),
        };
        self.redraw_nodes(on, &shown);
        fading
    }

    /// The one way off the stack: the scene goes, then [`State::dialog_gone`] tells the asker.
    fn destroy_dialog(&mut self, mut v: DialogView, gone: Gone) {
        self.switcher_forget(crate::switcherview::Entry::Dialog(v.id));
        if matches!(
            self.interaction,
            Interaction::DialogMove { .. }
                | Interaction::DialogPress
                | Interaction::FieldDrag { .. }
        ) {
            self.interaction = Interaction::Idle;
        }
        v.backdrop.set(&mut self.scene, &self.glass, v.glass_tree, None);
        let was = self.scene.outputs_of(v.tree);
        self.scene.destroy(v.tree);
        self.redraw_nodes(was, &[]);
        crate::access::touch(self);
        self.dialog_gone(v.id, &v.dialog, gone);
    }

    /// What a box leaving the stack means to whoever waits on it. Every kind says, so a new kind
    /// does not build until it does.
    fn dialog_gone(&mut self, id: u64, d: &Dialog, gone: Gone) {
        self.browse_over_gone(id);
        match &d.style {
            Style::Form(f) => match &f.kind {
                // While the session end still waits, `sessionend::tick` raises the prompt again.
                FormKind::EndSession => {}
                FormKind::Location(desktop_id) => crate::location::dismissed(self, desktop_id),
                FormKind::Message(_) => {
                    if let (Gone::TornDown, Some(p)) = (gone, d.end_program_proc()) {
                        self.end_program_due(p);
                    }
                }
                FormKind::Run
                | FormKind::Rename(_)
                | FormKind::EaseOfAccess
                | FormKind::Power(_) => {}
            },
            Style::Welcome(_) | Style::TrayCustomize(_) => {}
        }
    }

    /// Along with the outputs that `moved`, by how much, before [`State::keep_dialogs_inside`].
    pub(crate) fn carry_dialogs(&mut self, moved: &[(Output, (i32, i32))]) {
        for i in 0..self.dialogs.views.len() {
            let v = &self.dialogs.views[i];
            // `place_welcome` has a Welcome panel's place, and its stills go by their own outputs.
            if matches!(v.dialog.style, Style::Welcome(_)) {
                continue;
            }
            if let Some((_, (dx, dy))) = moved.iter().find(|(o, _)| *o == v.output) {
                let (x, y) = (v.x + dx, v.y + dy);
                self.move_dialog(i, x, y);
            }
        }
    }

    /// After a layout change (`update_layout`), every dialog goes back inside its output's usable
    /// area. The tray's Customize page and one whose scale or room changed are laid out again.
    pub fn keep_dialogs_inside(&mut self) {
        for i in 0..self.dialogs.views.len() {
            let v = &self.dialogs.views[i];
            let target = self.target_at(Some(&v.output));
            let area = self.usable_area(Some(&v.output));
            let fits = area.width <= 0 || v.dialog.fitted_in(&self.config.theme, area);
            if v.dialog.tray().is_some() || v.layout.scale != target.scale() || !fits {
                self.refit_dialog(i);
                self.redraw_dialog(i);
            } else if v.drawn_for != Some(target) {
                self.redraw_dialog(i);
            }
            let v = &self.dialogs.views[i];
            if matches!(v.dialog.style, Style::Welcome(_)) {
                self.place_welcome(i);
                continue;
            }
            if let Some((x, y)) = refit_origin(&v.dialog, (v.x, v.y), v.layout.size, area) {
                self.move_dialog(i, x, y);
            }
        }
    }

    fn upper_third(&self, output: &Output, size: (i32, i32)) -> (i32, i32) {
        let b = self.layout_box(Some(output));
        (b.x + (b.width - size.0) / 2, b.y + (b.height - size.1) / 3)
    }

    /// Its stills stay on the outputs that they picture.
    fn place_welcome(&mut self, index: usize) {
        let v = &self.dialogs.views[index];
        let was = (v.x, v.y);
        let (x, y) = self.upper_third(&v.output, v.layout.size);
        self.move_stills(index, (was.0 - x, was.1 - y));
        self.move_dialog(index, x, y);
    }

    fn move_stills(&mut self, index: usize, (dx, dy): (i32, i32)) {
        let v = &self.dialogs.views[index];
        let (tree, content) = (v.tree, v.content);
        let nodes = self.scene.children(tree).to_vec();
        for still in nodes.into_iter().take_while(|n| *n != content.into()) {
            if let Some(p) = self.scene.position(still) {
                self.scene.set_position(still, p.x + dx, p.y + dy);
            }
        }
    }

    /// Move dialog `index` to the middle of output `to`'s usable area.
    pub(crate) fn move_dialog_to_output(&mut self, index: usize, to: Output) {
        let Some(v) = self.dialogs.views.get_mut(index) else {
            return;
        };
        v.output = to;
        self.refit_dialog(index);
        let v = &self.dialogs.views[index];
        let area = self.usable_area(Some(&v.output));
        let (w, h) = v.layout.size;
        self.move_dialog(index, area.x + (area.width - w) / 2, area.y + (area.height - h) / 2);
        self.redraw_dialog(index);
    }

    /// Moves each dialog off the desk onto it; one with no output left closes. So does a Welcome
    /// panel, frozen over its [`Side`]'s outputs, once those changed other than by moving together.
    pub fn move_dialogs_off_scene(&mut self) {
        let onto = (self.new_dialog_output())
            .filter(|o| crate::console::on_desk(self, o))
            .or_else(|| crate::console::desk_outputs(self).next().cloned());
        let (mut i, mut removed, mut on_taskbar) = (0, false, false);
        while i < self.dialogs.views.len() {
            let v = &self.dialogs.views[i];
            let mut stale = false;
            if matches!(v.dialog.style, Style::Welcome(_)) {
                let now = self.screen_layout(v.screens.0);
                match moved_as_one(&v.screens.1, &now) {
                    Some(by) => {
                        self.move_stills(i, by);
                        self.dialogs.views[i].screens.1 = now;
                    }
                    None => stale = true,
                }
            }
            let v = &self.dialogs.views[i];
            let shown = self.scene.outputs().contains(&v.output)
                && crate::console::on_desk(self, &v.output);
            if shown && !stale {
                i += 1;
                continue;
            }
            match onto.clone().filter(|_| !stale) {
                Some(o) => {
                    self.offer_for_side(i);
                    self.dialogs.views[i].output = o;
                    self.refit_dialog(i);
                    let v = &self.dialogs.views[i];
                    let area = self.usable_area(Some(&v.output));
                    if let Some((x, y)) = refit_origin(&v.dialog, (v.x, v.y), v.layout.size, area) {
                        self.move_dialog(i, x, y);
                    }
                    self.redraw_dialog(i);
                    i += 1;
                }
                None => {
                    let v = self.dialogs.views.remove(i);
                    on_taskbar |= v.dialog.on_taskbar();
                    removed = true;
                    self.destroy_dialog(v, Gone::TornDown);
                }
            }
        }
        if removed {
            self.settle_dialogs();
            self.sync_dialog_tasks(on_taskbar);
            self.raise_held(true);
        }
    }

    fn renumber_dialogs(&mut self) {
        for (i, v) in self.dialogs.views.iter().enumerate() {
            self.scene.set_data(v.tree, Some(SceneOwner::Dialog(i)));
        }
    }
}
