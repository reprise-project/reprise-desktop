use std::time::{Duration, Instant};

use smithay::{
    backend::input::InputTime,
    input::pointer::{ClickGrab, CursorImageStatus, MotionEvent},
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER},
};

use reprisekit::classic::frame::{Edges, FrameHit};
use reprisekit::controls::form::CONSENT_ARM;
use reprisekit::fluid::Source;

use crate::{
    compositor::{Host, SceneOwner, State},
    pointers::Under,
    popups::Popup,
    promptnotice::At,
    taskbar::TaskbarHit,
    window::WindowId,
};

use super::{Hit, Interaction};

/// Minimum spacing of the hover work for a moving pointer; clients still get every motion.
const HOVER_EVERY: Duration = Duration::from_millis(8);

#[cfg(test)]
thread_local! {
    /// Lookups on this thread.
    pub static SCENE_HITS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

impl State {
    /// A 1x1 box at 0,0 without outputs.
    pub(crate) fn output_area(&self) -> Rectangle<i32, Logical> {
        self.scene
            .outputs()
            .iter()
            .filter_map(reprisescene::output_rect)
            .reduce(|a, b| a.merge(b))
            .unwrap_or_else(|| Rectangle::from_size((1, 1).into()))
    }

    /// Every output's, or in lock mode the Console outputs' for the computer's own devices.
    pub(crate) fn absolute_area(&self) -> Rectangle<i32, Logical> {
        if !crate::console::physical(self) {
            return self.output_area();
        }
        (self.scene.outputs().iter())
            .filter(|o| crate::console::side_of(o) == crate::console::Side::Console)
            .filter_map(reprisescene::output_rect)
            .reduce(|a, b| a.merge(b))
            .unwrap_or_else(|| self.output_area())
    }

    /// [`State::pointer_to`] a place that a program picked.
    pub fn pointer_led_to(&mut self, pos: Point<f64, Logical>, time: InputTime) {
        self.note_led(None);
        self.pointer_to(pos, time);
    }

    /// In lock mode the computer's own moves the console's pointer.
    pub fn pointer_to(&mut self, pos: Point<f64, Logical>, time: InputTime) {
        if crate::console::physical(self) {
            crate::console::pointer::to(self, pos);
            return;
        }
        self.note_app_led();
        self.look_under_pointer();
        let changes = self.scene.changes();
        let from = self.pointer_location();
        let pos = self.clamp_to_layout(pos);
        let hit = match self.motion_only(pos, time) {
            Some(hit) => Some(hit),
            None => self.repoint_hit(pos, time),
        };
        if let Some(hit) = &hit
            && self.buttons_down == 0
        {
            self.note_under(hit, false);
            self.pointers.looked_at = Some(changes);
            self.pointers.unheard = false;
        }
        self.water_pointer(from, pos, hit.as_ref());
        crate::capture::pointer_moved(self);
        self.hot_corner_motion(pos.x, pos.y);
        self.redraw_pointer();
    }

    /// Moves the pointer for the client under it and leaves the hover work owed, at most one
    /// `HOVER_EVERY` long. None when `repoint` must run now.
    fn motion_only(&mut self, pos: Point<f64, Logical>, time: InputTime) -> Option<Hit> {
        let left = (self.pointers.hovered_at).and_then(|t| HOVER_EVERY.checked_sub(t.elapsed()))?;
        if !self.pointer_free() {
            return None;
        }
        let hit = self.scene_hit(pos);
        let focus = hit.client();
        if !self.focus_holds(focus.as_ref().map(|f| &f.0)) {
            return None;
        }
        self.pointer_motion(focus, pos, time);
        self.owe_repoint(time, left);
        Some(hit)
    }

    /// The seat's own focus, not `pointers.focus`: a tablet tool or a drag moves the pointer
    /// without `pointer_motion`.
    fn focus_holds(&self, surface: Option<&WlSurface>) -> bool {
        let seat = self.seat.get_pointer().and_then(|p| p.current_focus());
        seat.as_ref().and_then(|f| f.surface()) == surface
    }

    /// No interaction, grab, drag, lock, region overlay or popup (`Popup::owns_pointer`) holds it.
    pub(crate) fn pointer_free(&self) -> bool {
        self.shell_leaves_pointer() && self.seat.get_pointer().is_some_and(|p| !p.is_grabbed())
    }

    /// Kept by a held button.
    fn click_grab_surface(&self) -> Option<WlSurface> {
        let pointer = self.seat.get_pointer()?;
        pointer
            .with_grab(|_, g| g.is::<ClickGrab<State>>())
            .unwrap_or(false)
            .then(|| pointer.current_focus()?.surface().cloned())
            .flatten()
    }

    pub(crate) fn shell_leaves_pointer(&self) -> bool {
        matches!(self.interaction, Interaction::Idle)
            && !self.desktop_locked()
            && !self.drag_running()
            && !self.panels.takes_pointer()
            && !Popup::open(self).any(Popup::owns_pointer)
    }

    pub(crate) fn owe_repoint(&mut self, time: InputTime, left: Duration) {
        self.pointers.owed = Some(time);
        if self.pointers.settle_timer.is_some() {
            return;
        }
        let timer = Timer::from_duration(left);
        match self.handle.insert_source(timer, |_, _, state| {
            state.pointers.settle_timer = None;
            state.settle_pointer();
            TimeoutAction::Drop
        }) {
            Ok(t) => self.pointers.settle_timer = Some(t),
            Err(e) => {
                log::warn!("pointer settle timer: {}", e.error);
                self.settle_pointer();
            }
        }
    }

    /// Runs the hover work `motion_only` left owed: from its timer, and before any other input acts
    /// on what is hovered.
    pub fn settle_pointer(&mut self) {
        if let Some(t) = self.pointers.settle_timer.take() {
            self.handle.remove(t);
        }
        if let Some(time) = self.pointers.owed.take() {
            self.repoint(self.pointer_location(), time);
        }
    }

    /// Nothing but the scene decides what the pointer is over. A client menu's grab lets it into
    /// that client's surfaces.
    fn pointer_rests(&self) -> bool {
        let grabbed = (self.seat.get_pointer())
            .is_none_or(|p| p.is_grabbed() && crate::popupgrab::holding(&p).is_none());
        !grabbed
            && self.shell_leaves_pointer()
            && self.host != Host::Greeter
            && self.pointers.constrained.is_none()
            && !self.inputproto.captured()
            && self.cursor != CursorImageStatus::Hidden
            && !self.devices.touch.any_down()
            && !self.devices.tablet.holds_pointer()
    }

    /// Once a turn, and before input acts: what a changed scene brought under a resting pointer
    /// hears it come. No motion of the person's, so nothing opens, no tip shows and `slid` is set.
    pub(crate) fn look_under_pointer(&mut self) {
        let changes = self.scene.changes();
        let looked = self.pointers.looked_at == Some(changes);
        // What a held button drags changes the scene all the time: the look waits for its release.
        if self.buttons_down > 0 || looked && !self.pointers.unheard {
            return;
        }
        let rests = self.pointer_rests();
        if looked && !rests {
            return;
        }
        self.pointers.looked_at = Some(changes);
        let pos = self.pointer_location();
        let hit = self.scene_hit(pos);
        let unheard = std::mem::replace(&mut self.pointers.unheard, !rests);
        let other = self.note_under(&hit, true) || unheard;
        if !rests {
            return;
        }
        if other {
            crate::tooltip::hide(self);
            self.light(&hit);
        }
        let focus = hit.client();
        if other || focus != self.pointers.focus || !self.focus_holds(focus.as_ref().map(|f| &f.0))
        {
            self.point_at(&hit, pos, InputTime::now());
        }
    }

    pub(super) fn window_lies(&self, w: WindowId) -> Option<Under> {
        self.win(w).map(|x| Under {
            what: At::Window(w),
            frame: x.frame_rect(),
        })
    }

    pub(super) fn dialog_lies(&self, index: usize) -> Option<Under> {
        self.dialogs.views.get(index).map(|v| Under {
            what: At::Dialog(v.id),
            frame: v.rect(),
        })
    }

    /// Whether another window or box than before is under the pointer, or it lies elsewhere.
    fn note_under(&mut self, hit: &Hit, slid: bool) -> bool {
        let under = match *hit {
            Hit::Surface {
                window: Some(w), ..
            }
            | Hit::Frame { window: w, .. } => self.window_lies(w),
            Hit::Dialog { index, .. } => self.dialog_lies(index),
            _ => None,
        };
        if self.pointers.under == under {
            return false;
        }
        let before = std::mem::replace(&mut self.pointers.under, under);
        // The frame takes the size the person dragged only after they let go, and can grow under a
        // pointer that was past its edge.
        let carried = |u: Under| {
            (self.pointers.let_go).is_some_and(|(was, at)| {
                was.what == u.what
                    && at.elapsed() < CONSENT_ARM
                    && (was.frame != u.frame || before.is_some_and(|b| b.what == u.what))
            })
        };
        if let Some(u) = under
            && slid
            && !carried(u)
        {
            self.pointers.slid = Some((u.what, Instant::now()));
        }
        true
    }

    /// Lights the frame or box part under a resting pointer and puts out what was lit before.
    fn light(&mut self, hit: &Hit) {
        let (window, part) = match *hit {
            Hit::Frame { window, hit } => (Some(window), hit),
            _ => (None, FrameHit::Outside),
        };
        self.frame_hover(window, part);
        if !matches!(hit, Hit::Desktop { .. }) {
            self.desktop_point(None);
        }
        let over = match *hit {
            Hit::Dialog { index, button } => Some((index, button)),
            _ => None,
        };
        self.dialog_hover_caption(over.map(|(i, b)| (i, crate::dialog::caption_button(b))));
        self.dialog_light(over);
    }

    /// The client `hit` lies on hears the pointer, any other loses it, and the cursor takes the
    /// shape of what Reprise draws there.
    fn point_at(&mut self, hit: &Hit, pos: Point<f64, Logical>, time: InputTime) {
        let focus = hit.client();
        let shape = match *hit {
            // A client that has the pointer already set its own.
            Hit::Surface { .. } if self.focus_holds(focus.as_ref().map(|f| &f.0)) => None,
            Hit::Frame {
                hit: FrameHit::Resize(e),
                ..
            } => Some(e.cursor_name()),
            Hit::Taskbar {
                hit: TaskbarHit::Resize,
                ..
            } => Some(crate::taskbar::size_cursor(self.config.taskbar.position)),
            Hit::MiniView { part, .. } => Some(crate::miniview::cursor(part)),
            Hit::Overview { .. } if self.overview_dragging() => Some("move"),
            Hit::Dialog { index, button } => {
                let shape = (self.dialogs.views.get(index)).map(|v| v.dialog.shape(button));
                Some(shape.unwrap_or_default().name())
            }
            _ => Some("default"),
        };
        self.pointer_motion(focus, pos, time);
        // After it: Smithay sets the arrow as a client loses the pointer.
        if let Some(shape) = shape {
            self.set_cursor(shape);
        }
    }

    pub fn scene_hit(&self, pos: Point<f64, Logical>) -> Hit {
        #[cfg(test)]
        SCENE_HITS.set(SCENE_HITS.get() + 1);
        let Some(mut h) = self.scene.node_at(self.scene.root(), pos) else {
            return Hit::Desktop { index: None };
        };
        if let Some(SceneOwner::Window(w)) = self.scene.find_data(h.node).map(|(_, o)| *o)
            && self.is_sheet(w)
        {
            // The peek's target and its menus draw above every sheet.
            let target =
                (self.peek.hoisted().iter().rev()).find_map(|&n| self.scene.node_at(n, pos));
            match target {
                Some(t) => h = t,
                None => return Hit::Nothing,
            }
        }
        let pos = h.at;
        let window = match self.scene.find_data(h.node).map(|(_, owner)| *owner) {
            Some(SceneOwner::Window(w)) => Some(w),
            Some(SceneOwner::Desktop) => {
                return Hit::Desktop {
                    index: self.desktop_hit(pos.x, pos.y),
                };
            }
            Some(SceneOwner::DeskWidget(kind)) => return Hit::DeskWidget { kind },
            // A node of no one's: the wallpaper, part of the empty desktop.
            None if h.surface.is_none() => return Hit::Desktop { index: None },
            Some(SceneOwner::Taskbar(bar)) => return self.taskbar_scene_hit(bar, pos.x, pos.y),
            Some(SceneOwner::Menu(depth)) => {
                let row = self.menu_row_at(depth, pos.x, pos.y);
                return Hit::Menu { depth, row };
            }
            Some(SceneOwner::Layer) => None,
            // Its buffer lets the pointer through; never reached.
            Some(SceneOwner::Debug | SceneOwner::KeySheet) => None,
            Some(SceneOwner::Dialog(index)) => {
                return Hit::Dialog {
                    index,
                    button: self.dialog_hit(index, pos.x, pos.y),
                };
            }
            Some(SceneOwner::Launcher) => {
                return Hit::Launcher {
                    hit: self.launcher_hit(pos.x, pos.y),
                };
            }
            Some(SceneOwner::StartPanel) => {
                return Hit::StartPanel {
                    spot: self.start_panel_hit(pos.x, pos.y),
                };
            }
            Some(SceneOwner::Osd) => return Hit::Osd,
            Some(SceneOwner::Switcher) => {
                return Hit::Switcher {
                    cell: self.switcher_hit(pos.x, pos.y),
                };
            }
            Some(SceneOwner::Overview) => {
                return Hit::Overview {
                    spot: self.overview_hit(pos.x, pos.y),
                };
            }
            Some(SceneOwner::TrayFlyout) => {
                let cell = crate::trayflyout::hit(self, pos.x, pos.y);
                return Hit::TrayFlyout { cell };
            }
            Some(SceneOwner::TaskPreview) => {
                let cell = crate::taskpreview::hit(self, pos.x, pos.y);
                return Hit::TaskPreview { cell };
            }
            Some(SceneOwner::SnapPicker) => {
                let zone = crate::snappickerview::hit(self, pos.x, pos.y);
                return Hit::SnapPicker { zone };
            }
            Some(SceneOwner::Projector) => {
                let tile = crate::projectorview::hit(self, pos.x, pos.y);
                return Hit::Projector { tile };
            }
            Some(SceneOwner::Security) => {
                let part = crate::securityview::hit(self, pos.x, pos.y);
                return Hit::Security { part };
            }
            Some(SceneOwner::Notification) => return Hit::Notification,
            Some(SceneOwner::NotifyCenter) => return Hit::NotifyCenter,
            Some(SceneOwner::ClipView) => {
                return Hit::ClipView {
                    hit: self.clipview_hit(pos.x, pos.y),
                };
            }
            Some(SceneOwner::EmojiView) => {
                return Hit::EmojiView {
                    hit: self.emoji_hit(pos.x, pos.y),
                };
            }
            Some(SceneOwner::Calendar) => {
                let hit = crate::calendarview::hit(self, pos.x, pos.y);
                return Hit::Calendar { hit };
            }
            Some(SceneOwner::Displays) => {
                let hit = crate::displaysview::hit(self, pos.x, pos.y);
                return Hit::Displays { hit };
            }
            Some(SceneOwner::MiniView(id)) => {
                let part = crate::miniview::hit(self, id, pos.x, pos.y);
                return Hit::MiniView { id, part };
            }
            None => None,
        };
        if let Some(surface) = h.surface {
            return Hit::Surface {
                surface,
                origin: h.origin,
                window,
            };
        }
        match window.and_then(|w| self.win(w)) {
            Some(w) => {
                let mut hit = w.hit_at(pos.x, pos.y, &self.config.theme.metrics);
                if hit == FrameHit::Icon && self.tabs.groups.group_of(w.id).is_some() {
                    hit = FrameHit::Title;
                }
                Hit::Frame { window: w.id, hit }
            }
            None => Hit::Nothing,
        }
    }

    pub(crate) fn pointer_motion(
        &mut self,
        focus: Option<(WlSurface, Point<f64, Logical>)>,
        pos: Point<f64, Logical>,
        time: InputTime,
    ) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        // The same surface, origin and spot, as `settle_pointer` finds after `motion_only` sent it.
        if focus == self.pointers.focus
            && pos == pointer.current_location()
            && !pointer.is_grabbed()
            && self.focus_holds(focus.as_ref().map(|f| &f.0))
        {
            return;
        }
        self.pointers.focus.clone_from(&focus);
        // Reprise's own drawing is a target for the grab an X11 program's drag runs in (`xdnd`);
        // every other grab keeps its own focus.
        let focus = match focus {
            Some((s, o)) => Some((s.into(), o)),
            None if pointer.is_grabbed() => Some((crate::xdnd::PointerFocus::Reprise, pos)),
            None => None,
        };
        pointer.motion(
            self,
            focus,
            &MotionEvent {
                location: pos,
                serial: SERIAL_COUNTER.next_serial(),
                time,
            },
        );
        pointer.frame(self);
    }

    pub(crate) fn clear_pointer_focus(&mut self) {
        let pos = self.pointer_location();
        self.pointer_motion(None, pos, InputTime::now());
    }

    /// By name: `default`, `move`, an edge's resize arrow.
    pub fn set_cursor(&mut self, name: &str) {
        let icon = name.parse().unwrap_or_default();
        let named = CursorImageStatus::Named(icon);
        // A capture keeps the pointer hidden.
        if self.cursor != named && !self.inputproto.captured() {
            self.cursor = named;
            self.redraw_cursor();
        }
    }

    pub fn repoint(&mut self, pos: Point<f64, Logical>, time: InputTime) {
        self.repoint_hit(pos, time);
    }

    /// What lies under `pos`; None when an interaction or a view holding the pointer took the
    /// motion first.
    fn repoint_hit(&mut self, pos: Point<f64, Logical>, time: InputTime) -> Option<Hit> {
        self.pointers.hovered_at = Some(Instant::now());
        self.pointers.owed = None;
        if self.host == Host::Greeter && self.dialogs.views.is_empty() && self.menus.is_empty() {
            crate::greeterview::motion(self, pos, time);
            return None;
        }
        if self.desktop_locked() {
            crate::lockview::motion(self, pos, time);
            return None;
        }
        crate::autohideview::poke(self);
        if self.drag_running() {
            self.drag_motion(pos, time);
            return None;
        }
        // The region overlay takes the pointer from everything.
        if self.panels.region.is_some() {
            self.pointer_motion(None, pos, time);
            self.region_motion(pos.x, pos.y);
            return None;
        }
        if self.panels.colorpick.is_some() {
            self.pointer_motion(None, pos, time);
            self.color_pick_motion(pos.x, pos.y);
            return None;
        }
        match self.interaction {
            Interaction::Move {
                window,
                mut dx,
                mut dy,
                press,
                ..
            } => {
                self.pointer_motion(None, pos, time);
                let (cx, cy) = (pos.x, pos.y);
                let slop = f64::from(crate::desktop::DRAG_PX);
                let held = (cx - press.0).abs() < slop && (cy - press.1).abs() < slop;
                let grouped = self.wm.snap.group_of(window).is_some();
                if held && (self.fitted(window) || grouped) {
                    return None;
                }
                // Moved off its zone for real, not jittered.
                if !held {
                    self.wm.snap.leave_group(window);
                }
                if let Some((ndx, ndy)) = self.unfit_for_move(window, (cx, cy), press) {
                    dx = ndx;
                    dy = ndy;
                    if let Interaction::Move {
                        dx: idx, dy: idy, ..
                    } = &mut self.interaction
                    {
                        *idx = ndx;
                        *idy = ndy;
                    }
                }
                let mut y = (cy - dy) as i32;
                if let Some(o) = self.output_at(cx, cy) {
                    y = crate::window::below_top_bar(y, &self.bar_placement(&o));
                }
                if let Some(old) = self.win(window).map(|w| w.frame_rect()) {
                    self.water_edge_moved(old);
                }
                self.drag_to(window, (cx - dx) as i32, y);
                crate::shakeview::motion(self, window, pos);
                return None;
            }
            Interaction::Resize {
                window,
                edges,
                start,
                cx,
                cy,
                keyboard,
                ..
            } => {
                self.pointer_motion(None, pos, time);
                if keyboard.is_some() && edges == Edges::NONE {
                    // A keyboard size with no side yet takes the side the pointer heads for.
                    let e = crate::keyboard::edge_for_motion(pos.x - cx, pos.y - cy)?;
                    self.set_resize_edges(e);
                    self.drag_resize(window, e, start, (cx, cy), (pos.x, pos.y));
                    return None;
                }
                self.owe_resize(pos);
                return None;
            }
            Interaction::PressButton { window, button } => {
                self.pointer_motion(None, pos, time);
                // Off it the held button pops up, and no other caption button lights up until the
                // release.
                let hit = self
                    .win(window)
                    .map(|w| w.hit_at(pos.x, pos.y, &self.config.theme.metrics))?;
                let held = reprisekit::frame::held_button(hit, button);
                self.frame_hover(
                    Some(window),
                    held.map_or(FrameHit::Outside, FrameHit::Button),
                );
                if self.win(window).is_some_and(|w| w.pressed != held) {
                    if let Some(w) = self.win_mut(window) {
                        w.pressed = held;
                    }
                    self.redraw_frame(window);
                    self.redraw_window(window);
                }
                return None;
            }
            Interaction::TabPress { .. } => {
                self.pointer_motion(None, pos, time);
                self.tab_press_moved(pos.x, pos.y);
                return None;
            }
            // The list a group's press opened lights its rows under the held pointer.
            Interaction::TaskPress { .. } if !self.menus.is_empty() => {
                self.pointer_motion(None, pos, time);
                self.taskbar_press_moved();
                if self.menus.is_empty() {
                    return None;
                }
            }
            Interaction::TaskPress { .. }
            | Interaction::QuickPress { .. }
            | Interaction::ArrowPress { .. }
            | Interaction::TrayPress { .. }
            | Interaction::Band { .. } => {
                self.pointer_motion(None, pos, time);
                self.taskbar_press_moved();
                return None;
            }
            Interaction::BarMove { .. } | Interaction::BarSize { .. } => {
                self.pointer_motion(None, pos, time);
                self.bar_drag_moved();
                return None;
            }
            Interaction::Drag { .. } => {
                self.pointer_motion(None, pos, time);
                self.drag_view_motion(pos);
                return None;
            }
            Interaction::StartRowDrag { .. } => {
                self.pointer_motion(None, pos, time);
                self.start_row_drag_motion(pos);
                return None;
            }
            Interaction::Marquee => {
                self.pointer_motion(None, pos, time);
                self.drag_marquee(pos.x, pos.y);
                return None;
            }
            Interaction::WidgetDrag(_) => {
                self.pointer_motion(None, pos, time);
                self.widget_drag((pos.x, pos.y));
                return None;
            }
            Interaction::Stir => {
                self.pointer_motion(None, pos, time);
                self.stir_move(Source::Pointer, pos);
                return None;
            }
            Interaction::FieldDrag { editor } => {
                self.pointer_motion(None, pos, time);
                match editor {
                    crate::caret::Editor::Rename => self.drag_rename(pos.x, pos.y),
                    crate::caret::Editor::Dialog => self.dialog_drag_field(pos.x, pos.y),
                    crate::caret::Editor::StartRename => self.start_rename_drag(pos),
                    // The launcher's and the panels' fields take no drag.
                    crate::caret::Editor::Launcher
                    | crate::caret::Editor::StartPanel
                    | crate::caret::Editor::ClipView
                    | crate::caret::Editor::EmojiView
                    | crate::caret::Editor::NotifyReply => {}
                }
                return None;
            }
            Interaction::MiniMove { .. } => {
                self.pointer_motion(None, pos, time);
                crate::miniview::drag_to(self, pos.x, pos.y);
                return None;
            }
            Interaction::MiniResize { id, start, cx, cy } => {
                self.pointer_motion(None, pos, time);
                crate::miniview::size_to(self, id, start, (pos.x - cx, pos.y - cy));
                return None;
            }
            Interaction::DialogMove { index, dx, dy } => {
                self.pointer_motion(None, pos, time);
                self.move_dialog(index, (pos.x - dx) as i32, (pos.y - dy) as i32);
                return None;
            }
            Interaction::DialogPress => {
                self.pointer_motion(None, pos, time);
                self.dialog_drag_button();
                return None;
            }
            Interaction::NotifyPress => {
                self.pointer_motion(None, pos, time);
                crate::notifyview::drag(self, pos.x, pos.y);
                crate::notifycenter::drag(self, pos.x, pos.y);
                return None;
            }
            Interaction::PreviewPress => {
                self.pointer_motion(None, pos, time);
                crate::taskpreview::media_drag(self);
                return None;
            }
            Interaction::DisplaysSlide => {
                self.pointer_motion(None, pos, time);
                crate::displaysview::drag(self, pos.x);
                return None;
            }
            Interaction::PanelBar => {
                self.pointer_motion(None, pos, time);
                self.clipview_drag(pos.x, pos.y);
                self.emoji_drag(pos.x, pos.y);
                self.launcher_drag(pos.x, pos.y);
                return None;
            }
            Interaction::Idle => {}
        }
        let hit = self.scene_hit(pos);
        let seen = hit.clone();
        // Anything else takes the tip down, and none is owed.
        if !matches!(
            hit,
            Hit::Taskbar { .. }
                | Hit::Dialog { .. }
                | Hit::Desktop { index: Some(_) }
                | Hit::Frame {
                    hit: FrameHit::Button(_),
                    ..
                }
                | Hit::StartPanel { spot: Some(_) }
        ) {
            crate::tooltip::hide(self);
        }
        if !matches!(hit, Hit::Frame { .. }) {
            self.frame_hover(None, FrameHit::Outside);
        }
        if !matches!(hit, Hit::Desktop { .. }) {
            self.desktop_point(None);
        }
        let over_caption = match hit {
            Hit::Frame {
                window,
                hit: FrameHit::Title,
            } => Some(window),
            _ => None,
        };
        self.tab_hover(over_caption, pos.x, pos.y);
        if !matches!(hit, Hit::Taskbar { .. }) {
            self.taskbar_hover(None, TaskbarHit::Nothing);
        }
        if !matches!(hit, Hit::Dialog { .. }) {
            self.dialog_hover_caption(None);
            self.dialog_hover(None);
        }
        for p in Popup::ALL {
            if !p.hit_is(&hit) && !p.hover_keeps_on(&hit) {
                p.unhover(self);
            }
        }
        match hit {
            Hit::TrayFlyout { cell } => crate::trayflyout::hover(self, cell),
            Hit::Calendar { hit } => crate::calendarview::hover(self, Some(hit)),
            Hit::Displays { hit } => crate::displaysview::hover(self, Some(hit)),
            Hit::NotifyCenter => crate::notifycenter::hover(self, Some((pos.x, pos.y))),
            _ => {}
        }
        crate::notifyview::hover(self, pos.x, pos.y, matches!(hit, Hit::Notification));
        let mini = match hit {
            Hit::MiniView { id, .. } => Some(id),
            _ => None,
        };
        crate::miniview::hover(self, mini);
        // What lies around the Alt+Tab panel gets neither focus nor hover.
        let owned = (self.switcher.is_open() && !matches!(hit, Hit::Switcher { .. }))
            || (self.overview.view.is_some() && !matches!(hit, Hit::Overview { .. }));
        if owned {
            self.pointer_motion(None, pos, time);
            self.set_cursor("default");
            return None;
        }
        // The seat's click grab: a held button keeps its client the pointer's focus, and so its
        // cursor.
        if let Some(held) = self.click_grab_surface() {
            let focus = match &hit {
                Hit::Surface {
                    surface, origin, ..
                } if *surface == held => Some((held, *origin)),
                _ => None,
            };
            self.pointer_motion(focus, pos, time);
            return Some(seen);
        }
        self.point_at(&hit, pos, time);
        match hit {
            Hit::Surface { window, .. } => {
                if let Some(w) = window {
                    self.input_reached(w);
                }
            }
            Hit::Frame { window, hit } => {
                // On the way to its close button, say.
                self.input_reached(window);
                self.frame_hover(Some(window), hit);
                crate::snappickerview::hover_frame(self, window, hit);
                crate::tooltip::hover_caption(self, window, hit);
            }
            Hit::SnapPicker { zone } => {
                crate::snappickerview::hover_panel(self, zone);
            }
            Hit::Projector { tile } => {
                crate::projectorview::hover(self, tile);
            }
            Hit::Security { part } => {
                crate::securityview::hover(self, part);
            }
            Hit::Taskbar { bar, hit } => {
                crate::tooltip::hover(self, bar, hit);
                crate::taskpreview::hover(self, bar, hit);
                self.taskbar_hover(Some(bar), hit);
            }
            Hit::TaskPreview { cell } => {
                crate::taskpreview::hover_panel(self, cell);
            }
            Hit::Menu { depth, row } => {
                self.menu_hover(depth, row);
                self.menu_arrow_hover(depth, pos.x, pos.y);
            }
            Hit::Dialog { index, button } => {
                let b = match button {
                    Some(crate::dialog::DialogHit::Button(i)) => Some(i),
                    _ => None,
                };
                crate::tooltip::hover_dialog(self, index, b);
                let caption = crate::dialog::caption_button(button);
                self.dialog_hover_caption(Some((index, caption)));
                self.dialog_hover(Some((index, button)));
            }
            Hit::Switcher { cell } => {
                self.switcher_hover(cell);
            }
            Hit::Overview { spot } => {
                self.overview_hover(spot);
                if self.overview_dragging() {
                    self.set_cursor("move");
                }
            }
            Hit::StartPanel { spot } => {
                self.start_panel_pointer(spot);
            }
            Hit::Desktop { index } => {
                crate::tooltip::hover_desktop(self, index);
                self.desktop_point(index);
            }
            Hit::DeskWidget { .. } => {
                crate::tooltip::hover_desktop(self, None);
            }
            Hit::Nothing
            | Hit::MiniView { .. }
            | Hit::Launcher { .. }
            | Hit::ClipView { .. }
            | Hit::EmojiView { .. }
            | Hit::Osd
            | Hit::TrayFlyout { .. }
            | Hit::Notification
            | Hit::NotifyCenter
            | Hit::Calendar { .. }
            | Hit::Displays { .. } => {}
        }
        Some(seen)
    }
}
