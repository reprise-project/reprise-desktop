use reprisebus::mutex::lock;
use reprisekit::classic::frame::FrameGeometry;
use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel;
use smithay::wayland::compositor::with_states;
use smithay::wayland::shell::xdg::{ToplevelSurface, XdgToplevelSurfaceData};

use smithay::output::Output;

use crate::compositor::State;
use crate::focus::Keys;
use crate::raster::Rect;

use super::{Kind, Window, WindowId};

impl State {
    /// An X11 window also takes or gives the X input focus and raises in X stacking.
    pub fn set_activated(&mut self, w: WindowId, on: bool) {
        if let Some(x) = self.win(w).and_then(Window::x11).cloned() {
            self.activate_x11(&x, on);
            return;
        }
        if let Some(win) = self.win(w)
            && let Some(t) = win.xdg()
        {
            let changed = t.with_pending_state(|s| {
                if on {
                    s.states.set(xdg_toplevel::State::Activated)
                } else {
                    s.states.unset(xdg_toplevel::State::Activated)
                }
            });
            if changed {
                self.send_configure(w);
            }
        }
    }

    pub fn can_shade(&self, w: WindowId) -> bool {
        self.win(w).is_some_and(|x| {
            x.mapped && x.has_frame() && !x.maximized && !x.minimized && !x.tab_hidden
        }) && self.tabs.groups.group_of(w).is_none()
    }

    /// Roll `w` up to its caption or back down. The frame keeps its width and place; the client
    /// is sent nothing, keeps its size and is neither drawn nor given input while rolled up.
    pub fn set_shaded(&mut self, w: WindowId, on: bool) {
        if self.win(w).is_none_or(|x| x.shaded == on) || (on && !self.can_shade(w)) {
            return;
        }
        self.redraw_changed(|s| s.shade(w, on));
    }

    fn shade(&mut self, w: WindowId, on: bool) {
        self.cancel_interaction_for(w);
        let Some(win) = self.win_mut(w) else {
            return;
        };
        win.shaded = on;
        // A carry back would give the frame back at the height it had when carried.
        win.carried = None;
        let content = win.content;
        self.scene.set_enabled(content, !on);
        self.relayout(w);
        if self.focused == Some(w) {
            self.claim_keyboard(w);
        }
        self.repoint_here();
    }

    /// Switch between our frame and the client's; the client area keeps its layout position.
    pub fn set_csd(&mut self, w: WindowId, csd: bool) {
        self.redraw_changed(|s| s.switch_csd(w, csd));
    }

    fn switch_csd(&mut self, w: WindowId, csd: bool) {
        if csd {
            self.set_shaded(w, false);
        }
        let Some(win) = self.win_mut(w) else {
            return;
        };
        if csd == win.csd {
            return;
        }
        win.csd = csd;
        if !csd {
            win.client_shadow = Default::default();
        }
        // `note_shadow` skipped a shadow the client set while Reprise drew the frame.
        self.note_shadow(w);
        let Some(win) = self.win(w) else {
            return;
        };
        if !win.mapped {
            // A client may set its decoration after the initial commit (GTK3's KDE decoration);
            // re-plan the size for the frame it now gets.
            if win.placement.is_some() {
                self.configure_initial(w);
            }
            return;
        }
        self.reframe(w);
        if let Some(win) = self.win_mut(w) {
            win.reframed = true;
        }
    }

    /// Lays mapped `w`'s frame out again after its chrome may have changed. When its layout moved,
    /// a maximized window fills the work area again and a grouped or zoned one its zone; any other,
    /// and a snapped one being moved or sized, keeps its client where it is.
    pub(crate) fn reframe(&mut self, w: WindowId) {
        let Some(win) = self.win(w).filter(|x| x.mapped) else {
            return;
        };
        let ((cx, cy), before) = (win.client_origin(), win.geom);
        self.lay_out(w);
        let Some(win) = self.win(w).filter(|x| x.geom != before) else {
            return;
        };
        if win.maximized && !win.fullscreen {
            return self.fit_maximized(w);
        }
        let c = win.geom.client;
        if !self.refill_zone(w) {
            self.move_to(w, cx - c.x, cy - c.y);
        }
    }

    /// False when `w` holds no zone, or is being moved or sized.
    pub(crate) fn refill_zone(&mut self, w: WindowId) -> bool {
        let Some(win) = self.win(w).filter(|x| x.snapped.is_some() && !x.fullscreen) else {
            return false;
        };
        if self.interaction.acts_on(w) {
            return false;
        }
        let zone = (win.zone.clone()).filter(|z| (win.x, win.y) == z.at);
        if self.wm.snap.group_of(w).is_some() {
            let Some(r) = self.group_member_rect(w) else {
                return false;
            };
            self.snap_place(w, r);
        } else if let Some(z) = zone {
            self.snap_place(w, z.put);
            // The zone keeps the rect and work area it was asked with; `at` is where this put it.
            if let Some(win) = self.win_mut(w) {
                win.zone = (win.zone.take()).map(|n| super::SnapZone { at: n.at, ..z });
            }
        } else {
            return false;
        }
        true
    }

    /// The rect grouped `w`'s zone takes on its group's output now.
    fn group_member_rect(&self, w: WindowId) -> Option<Rect> {
        let name = self.wm.snap.group_output(w)?;
        let out = (self.scene.outputs().iter()).find(|o| o.name() == name)?;
        let work = self.usable_area(Some(out));
        self.wm.snap.member_rect(w, work)
    }

    /// At the user's request; the outer rect stays and the client resizes to fill it.
    pub fn set_frameless(&mut self, w: WindowId, on: bool) {
        if on {
            self.set_shaded(w, false);
        }
        let m = self.config.theme.metrics.clone();
        let Some(win) = self.win_mut(w) else {
            return;
        };
        if on == win.frameless || win.csd || win.fullscreen || win.override_redirect {
            return;
        }
        let total = win.frame_rect();
        win.frameless = on;
        if !win.mapped {
            return;
        }
        let maximized = win.maximized;
        let (cw, ch) = FrameGeometry::client_size_for_total(
            &m,
            total.width,
            total.height,
            false,
            win.chrome(),
        );
        self.cancel_interaction_for(w);
        if maximized {
            self.fit_maximized(w);
            return;
        }
        // Relayout before the size request so an X11 configure carries the new position.
        self.relayout(w);
        self.request_size(w, cw, ch);
    }

    pub fn set_maximized(&mut self, w: WindowId, on: bool) {
        self.set_maximized_on(w, on, None);
    }

    /// [`State::set_maximized`] filling `output`'s work area, else the window's own output's.
    pub fn set_maximized_on(&mut self, w: WindowId, on: bool, output: Option<&Output>) {
        let w = self.tabs.groups.shown_of(w);
        let Some(win) = self.win(w) else {
            return;
        };
        if on == win.maximized {
            if on && !win.fullscreen && !self.fills_target(w) {
                self.refit(w);
            }
            return;
        }
        if on && !win.can_maximize() {
            return;
        }
        // Fullscreen owns the geometry; ignored until it ends.
        if win.fullscreen {
            return;
        }
        if on {
            self.set_shaded(w, false);
        }
        self.cancel_interaction_for(w);
        self.toplevels.dirty = true;
        let target = output.map(|o| self.layout_box(Some(o)));
        let Some(win) = self.win_mut(w) else {
            return;
        };
        let restore = win.enter(Change::Maximize(on));
        if let Some(b) = target.filter(|_| on) {
            (win.x, win.y) = (b.x, b.y);
        }
        let restore = restore.map(|r| self.restore_to(w, r));
        if on {
            self.fit_maximized(w);
        } else {
            self.relayout(w);
            match restore {
                Some(size) => self.restore_size(w, size),
                None => self.send_configure(w),
            }
        }
        self.widgets_cover_changed();
    }

    /// At its normal client size `(cw, ch)`, or a size of its own when it never had one
    /// (`own_size`).
    fn restore_size(&mut self, w: WindowId, (cw, ch): (i32, i32)) {
        if !self.win_mut(w).is_some_and(|x| std::mem::take(&mut x.own_size)) {
            let sent = self.request_size_kept(w, cw, ch);
            return self.hold_restored(w, sent);
        }
        if let Some(t) = self.win(w).and_then(Window::xdg) {
            t.with_pending_state(|s| s.size = None);
        }
        self.send_configure(w);
    }

    /// `w`, put back at its normal frame's origin and asked for client size `sent`, keeps that
    /// frame as its place. Without a way, the commit answering the ask would read the frame laid
    /// out at the old size as the user's place, and one sticking off its output is centred.
    pub(crate) fn hold_restored(&mut self, w: WindowId, sent: (i32, i32)) {
        let Some(win) = self.win(w).filter(|x| x.way.is_none()) else {
            return;
        };
        let f = win.unshaded_frame();
        let (dw, dh) = (f.width - win.client_w, f.height - win.client_h);
        let frame = Rect::new(f.x, f.y, sent.0 + dw, sent.1 + dh);
        self.way_at(w, frame, sent);
    }

    /// Sends `w`'s state if it changed.
    pub fn send_configure(&self, w: WindowId) {
        if self.win(w).and_then(Window::xdg).is_some_and(ToplevelSurface::has_pending_changes) {
            self.send_state(w);
        }
    }

    /// Sends `w`'s state, changed or not. Where it asks for no new size it names the one `w` has:
    /// kept in the pending state, that size would go out later and call the program back to it.
    pub(crate) fn send_state(&self, w: WindowId) {
        let Some(win) = self.win(w) else {
            return;
        };
        let Some(t) = win.xdg().filter(|t| t.is_initial_configure_sent()) else {
            return;
        };
        if win.took_own {
            let heard = with_states(t.wl_surface(), |s| {
                lock(s.data_map.get::<XdgToplevelSurfaceData>()?).current_server_state().size
            });
            let own = win.client_size();
            t.with_pending_state(|s| {
                if heard.is_some() && s.size == heard {
                    s.size = Some(own.into());
                }
            });
        }
        t.send_configure();
    }

    pub fn fit_maximized(&mut self, w: WindowId) {
        let out = self.fit_target(w);
        let m = self.config.theme.metrics.clone();
        let Some(win) = self.win_mut(w) else {
            return;
        };
        win.x = out.x;
        win.y = out.y;
        let filled =
            FrameGeometry::client_size_for_total(&m, out.width, out.height, true, win.chrome());
        let emulated = (win.x11_modes.iter().filter(|_| win.fullscreen))
            .find(|&&[x, y, w, h]| {
                (x, y) == (out.x, out.y)
                    && (1..=out.width).contains(&w)
                    && (1..=out.height).contains(&h)
            })
            .map(|&[_, _, w, h]| (w, h));
        let (cw, ch) = emulated.unwrap_or(filled);
        self.relayout(w);
        // Its bounds go with the size, from the output it now fills.
        self.set_bounds(w);
        self.request_size_kept(w, cw, ch);
    }

    /// [`State::fit_maximized`], asking again a size the client was asked and drew another than.
    fn refit(&mut self, w: WindowId) {
        self.fit_maximized(w);
        let Some(win) = self.win(w).filter(|x| !x.size_pending()) else {
            return;
        };
        if let Some(t) = win.xdg()
            && t.is_initial_configure_sent()
        {
            let serial = t.send_configure();
            if let Some(win) = self.win_mut(w) {
                win.size_serial = Some(serial);
            }
        }
    }

    /// At the size it has and at any it was asked and has not answered yet.
    fn fills_target(&self, w: WindowId) -> bool {
        let Some(win) = self.win(w) else {
            return true;
        };
        let to = self.fit_target(w);
        let m = &self.config.theme.metrics;
        let want = FrameGeometry::client_size_for_total(m, to.width, to.height, true, win.chrome());
        win.frame_rect() == to && win.pending_size().is_none_or(|s| s == want)
    }

    pub fn fit_target(&self, w: WindowId) -> Rect {
        if self.win(w).is_some_and(|x| x.fullscreen) {
            self.output_box_for_window(w)
        } else {
            self.usable_area_for_window(w)
        }
    }

    /// The work areas changed: normal windows are placed (`State::place_all`), maximized,
    /// fullscreen and snapped ones refit, and xdg toplevels hear their bounds, each in one
    /// configure.
    pub fn refit_maximized(&mut self) {
        let was = std::mem::replace(&mut self.placing, true);
        let asked = self.place_all();
        crate::wake::show_prompts(self);
        let ids: Vec<WindowId> = self.windows.iter().map(|w| w.id).collect();
        for &w in &ids {
            self.set_bounds(w);
        }
        self.placing = was;
        let fits: Vec<WindowId> = self
            .windows
            .iter()
            .filter(|w| w.mapped && (w.maximized || w.fullscreen))
            .map(|w| w.id)
            .collect();
        for w in fits {
            if !self.fills_target(w) {
                self.fit_maximized(w);
            }
        }
        self.refit_snapped();
        for w in ids {
            self.send_placed(w, asked.contains(&w));
        }
    }

    pub fn set_fullscreen(&mut self, w: WindowId, on: bool) {
        self.set_fullscreen_on(w, on, None);
    }

    /// On `output` when [`State::fullscreen_target`] takes it, else on the window's own output.
    /// A fullscreen window that asks for another output moves there.
    pub fn set_fullscreen_on(&mut self, w: WindowId, on: bool, output: Option<Output>) {
        let target =
            output.filter(|o| self.fullscreen_target(o)).map(|o| self.layout_box(Some(&o)));
        let Some(win) = self.win(w) else {
            return;
        };
        let moves = on
            && win.fullscreen
            && target.is_some_and(|b| b != self.layout_box(self.fit_output(w).as_ref()));
        if win.fullscreen == on && !moves {
            return;
        }
        if on {
            self.set_shaded(w, false);
        }
        self.cancel_interaction_for(w);
        self.toplevels.dirty = true;
        let from = self.fit_output(w);
        let Some(win) = self.win_mut(w) else {
            return;
        };
        let saved = if moves { None } else { win.enter(Change::Fullscreen(on)) };
        if on {
            if let Some(b) = target {
                if !moves || win.fullscreen_from.is_none() {
                    win.fullscreen_from = from.filter(|_| win.maximized);
                }
                (win.x, win.y) = (b.x, b.y);
            }
            self.fit_maximized(w);
        } else if win.maximized {
            let back = win.fullscreen_from.take();
            let back = back.filter(|o| self.fullscreen_target(o));
            if let Some(o) = back {
                let area = self.usable_area(Some(&o));
                if let Some(win) = self.win_mut(w) {
                    (win.x, win.y) = (area.x, area.y);
                }
            }
            self.fit_maximized(w);
        } else {
            let restore = saved.map(|r| self.restore_to(w, r));
            self.relayout(w);
            match restore {
                Some(size) => self.restore_size(w, size),
                None => self.send_configure(w),
            }
        }
        self.restack();
        crate::idle::inhibition_changed(self);
    }

    /// Whether a live picture or capture shows `w`, on a screen or not.
    pub(crate) fn pictured(&self, w: WindowId) -> bool {
        self.live_previews.keeps_awake(w) || self.captures.shows_window(w)
    }

    /// Suspends `w` under the desktop's lock, or while nobody can see it and nothing pictures it.
    /// Returns whether it changed; the caller sends the configure.
    pub(crate) fn mark_suspended(&self, w: WindowId) -> bool {
        let Some(win) = self.win(w) else {
            return false;
        };
        let hidden =
            self.idle.unseen || self.minimized_along_chain(w) || !self.on_current_desktop(w);
        let want = self.desktop_locked() || hidden && !self.pictured(w);
        let Some(t) = win.xdg() else {
            return false;
        };
        t.with_pending_state(|p| {
            if p.states.contains(xdg_toplevel::State::Suspended) == want {
                return false;
            }
            match want {
                true => p.states.set(xdg_toplevel::State::Suspended),
                false => p.states.unset(xdg_toplevel::State::Suspended),
            };
            true
        })
    }

    /// [`State::mark_suspended`] on every mapped window, configuring those that changed.
    pub(crate) fn mark_all_suspended(&mut self) {
        let mapped: Vec<WindowId> =
            (self.windows.iter()).filter(|w| w.mapped).map(|w| w.id).collect();
        for w in mapped {
            if self.mark_suspended(w) {
                self.send_configure(w);
            }
        }
    }

    pub fn set_minimized(&mut self, w: WindowId, on: bool) {
        self.redraw_changed(|s| s.hold_taskbars(|s| s.minimize(w, on, Some(Keys::LastHolder))));
    }

    pub(crate) fn restore_with(&mut self, w: WindowId, keys: Keys) {
        self.redraw_changed(|s| s.hold_taskbars(|s| s.minimize(w, false, Some(keys))));
    }

    /// `w`'s client restores it (X11 `WM_CHANGE_STATE`): focused as `takes_focus_on_restore`
    /// allows, else behind the focused window with its task button flagged.
    pub fn restore_on_request(&mut self, w: WindowId) {
        if !self.win(w).is_some_and(|x| x.minimized) {
            return;
        }
        let window = self
            .keyed_window()
            .filter(|&f| self.win(f).is_some_and(|f| f.mapped && !f.hidden()))
            .map(|f| crate::mapfocus::Holder { pid: self.client_pid(f), ..Default::default() });
        let reprise = self.dialogs.active || self.bar_shared.keys.is_some() || self.desktop_holds();
        let takes = crate::mapfocus::takes_focus_on_restore(
            self.desktop_locked(),
            self.on_current_desktop(w),
            self.client_pid(w),
            crate::mapfocus::holder(reprise, window),
        );
        if takes {
            self.bring_up_named(w);
            return;
        }
        log::info!("window {w:?} restores itself behind the focused one");
        self.restore_unfocused(w);
        self.ask_attention(w);
    }

    /// Restores `w` behind the focused window, or where it stood with none focused.
    pub fn restore_unfocused(&mut self, w: WindowId) {
        self.redraw_changed(|s| s.hold_taskbars(|s| s.minimize(w, false, None)));
    }

    /// `focus`: a restored `w` takes the focus so, else it goes behind the focused window.
    fn minimize(&mut self, w: WindowId, on: bool, focus: Option<Keys>) {
        let w = if on { self.tabs.groups.shown_of(w) } else { w };
        let shown = self.ripple_frame(w);
        self.toplevels.dirty = true;
        let Some(win) = self.win(w) else {
            return;
        };
        if on == win.minimized {
            return;
        }
        if on && !win.can_minimize() {
            return;
        }
        if on {
            for hides in self.with_chain_below(w) {
                self.cancel_interaction_for(hides);
            }
            self.window_minimizing(w);
        }
        let keyed = self.keyed_window();
        // Wine takes a window that X calls minimized for the active one once it is back, also
        // behind another: what Show Desktop hides hears only that nobody sees it.
        let unseen = on && self.showing_desktop;
        let Some(win) = self.win_mut(w) else {
            return;
        };
        win.enter(Change::Minimize(on));
        if let Some(x) = win.x11() {
            let told = if unseen { x.set_unseen() } else { x.set_hidden(on) };
            crate::xwayland::tell("hidden", told);
        }
        let (tree, mapped) = (win.tree, win.mapped);
        if !on {
            self.shown_desktops.forget(w);
            self.wm.shake.forget(w);
        }
        let here = self.on_current_desktop(w);
        self.scene.set_enabled(tree, !on && mapped && here);
        let ring = if on { shown } else { self.ripple_frame(w) };
        if let Some(r) = ring {
            self.water_ring(r);
        }
        self.show_children(w, !on && here);
        self.mark_suspended(w);
        self.send_configure(w);
        crate::idle::inhibition_changed(self);
        if on {
            self.set_activated(w, false);
            if keyed.is_some_and(|f| f == w || self.is_owner_of(w, f)) {
                self.unfocus();
                self.focus_top();
            }
        } else {
            match focus {
                Some(keys) => self.focus_with(w, keys),
                None => self.place_behind_focus(w),
            }
            // Once restacked: a focused fullscreen window is back in its own layer. One brought
            // from another desktop shows with the desktop switch's picture instead.
            if here {
                self.window_restoring(w);
            }
        }
        self.overview_rows_changed();
        self.redraw_taskbars();
    }

    /// The size of a normal window that took one of its own after acking every configure is the
    /// program's again (`Window::sized`).
    pub(super) fn sized_itself(&mut self, w: WindowId) {
        let Some(win) = self.win(w) else {
            return;
        };
        let held = win.maximized || win.fullscreen || win.snapped.is_some();
        if held
            || win.resize_anchor.is_some()
            || self.interaction.is_resize_of(w)
            || self.wm.snap.follows_drag(w)
        {
            return;
        }
        let Some(t) = win.xdg().filter(|t| !t.has_pending_changes()) else {
            return;
        };
        let acked = t.with_committed_state(|s| s.cloned());
        let own = Some(win.client_size().into());
        let took = t.with_pending_state(|s| acked.as_ref() == Some(&*s) && s.size != own);
        if took && let Some(win) = self.win_mut(w) {
            win.sized = false;
            win.took_own = true;
        }
    }

    /// Drop minimized/maximized/fullscreen/snapped state on unmap. An xdg toplevel takes the
    /// cleared state with its next initial configure; X11's `_NET_WM_STATE` clears at once.
    pub(super) fn reset_state(&mut self, w: WindowId) {
        self.toplevels.dirty = true;
        let Some(win) = self.win_mut(w) else {
            return;
        };
        let was_minimized = win.minimized;
        win.enter(Change::Reset);
        if std::mem::take(&mut win.shaded) {
            let content = win.content;
            self.scene.set_enabled(content, true);
        }
        if was_minimized {
            self.show_children(w, self.on_current_desktop(w));
        }
    }

    /// A drag starts at the size `w` has: the pending state may hold an older one
    /// ([`State::send_state`]), which a client gives in to once it is resizing.
    pub fn set_resizing(&mut self, w: WindowId, on: bool) {
        if let Some(win) = self.win_mut(w).filter(|_| on) {
            win.bare_restore = false;
        }
        if let Some(win) = self.win(w)
            && let Some(t) = win.xdg()
        {
            let floats = !win.maximized && !win.fullscreen;
            let from = (on && floats && !win.size_pending()).then(|| win.client_size());
            t.with_pending_state(|s| {
                if let Some(own) = from {
                    s.size = Some(own.into());
                }
                if on {
                    s.states.set(xdg_toplevel::State::Resizing);
                } else {
                    s.states.unset(xdg_toplevel::State::Resizing);
                }
            });
            self.send_configure(w);
        }
        if !on {
            self.follow_tabs(w, true);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Change {
    Maximize(bool),
    Fullscreen(bool),
    Minimize(bool),
    /// Back to no state, as the window unmaps.
    Reset,
}

impl Window {
    /// Fullscreen saves the frame only over a normal window. Returns the frame a state that ends
    /// gives back, and marks a [`Window::bare_restore`].
    pub(super) fn enter(&mut self, change: Change) -> Option<Rect> {
        let back = match change {
            Change::Maximize(on) => {
                self.resize_anchor = None;
                self.maximized = on;
                let back = self.saved.take();
                if on {
                    self.saved = Some(self.frame_rect());
                    self.restore_ways[0] = self.way.take();
                } else {
                    self.way = self.restore_ways[0].take().filter(|_| back.is_some());
                }
                back.filter(|_| !on)
            }
            Change::Fullscreen(on) => {
                self.resize_anchor = None;
                self.fullscreen = on;
                match (on, self.maximized) {
                    (true, false) => {
                        self.saved_fullscreen = Some(self.frame_rect());
                        self.restore_ways[1] = self.way.take();
                        None
                    }
                    (false, false) => {
                        self.way = self.restore_ways[1].take();
                        self.saved_fullscreen.take()
                    }
                    (_, true) => None,
                }
            }
            Change::Minimize(on) => {
                self.minimized = on;
                if on {
                    self.minimized_at = Some(std::time::Instant::now());
                }
                None
            }
            Change::Reset => {
                self.minimized = false;
                self.fullscreen = false;
                self.maximized = false;
                self.saved = None;
                self.saved_fullscreen = None;
                self.fullscreen_from = None;
                self.snapped = None;
                self.way = None;
                self.restore_ways = Default::default();
                self.last_ask = None;
                self.took_own = false;
                self.ask_open = false;
                None
            }
        };
        if !matches!(change, Change::Minimize(_)) {
            self.bare_restore = back.is_some()
                && self.csd
                && self.x11().is_some()
                && self.client_shadow == crate::raster::Insets::ZERO;
        }
        self.tell(change);
        back
    }

    fn tell(&self, change: Change) {
        match &self.kind {
            Kind::Xdg(t) => t.with_pending_state(|s| {
                let mut put = |state, on| match on {
                    true => s.states.set(state),
                    false => s.states.unset(state),
                };
                match change {
                    Change::Maximize(on) => put(xdg_toplevel::State::Maximized, on),
                    Change::Fullscreen(on) => put(xdg_toplevel::State::Fullscreen, on),
                    Change::Minimize(_) => false,
                    Change::Reset => {
                        put(xdg_toplevel::State::Maximized, false);
                        put(xdg_toplevel::State::Fullscreen, false);
                        put(xdg_toplevel::State::Suspended, false);
                        s.size = None;
                        false
                    }
                };
            }),
            Kind::X11(x) => {
                let told = match change {
                    Change::Maximize(on) => x.set_maximized(on),
                    Change::Fullscreen(on) => x.set_fullscreen(on),
                    Change::Minimize(_) => Ok(()),
                    Change::Reset => x
                        .set_maximized(false)
                        .and_then(|()| x.set_fullscreen(false))
                        .and_then(|()| x.set_hidden(false)),
                };
                crate::xwayland::tell(&format!("state {change:?}"), told);
            }
        }
    }
}
