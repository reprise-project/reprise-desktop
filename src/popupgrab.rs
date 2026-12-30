//! A client popup's pointer grab ([`PopupPointer`]): Smithay's `PopupPointerGrab`, re-keyed under
//! each press inside the popup's client. Smithay grants a drag out of a menu
//! (`wl_data_device.start_drag`) or a submenu only while the pointer's grab carries that press's
//! serial, and only the popup grab carries the serial the popup was opened with. A drag out of a
//! menu takes the grab along (`dnd`, [`Held`]); it comes back if the menu is still open.

use smithay::{
    backend::input::{ButtonState, InputTime},
    desktop::{PopupGrab, PopupKind, PopupManager, PopupPointerGrab, PopupUngrabStrategy},
    input::{
        SeatHandler,
        pointer::{
            AxisFrame, ButtonEvent, Focus, GestureHoldBeginEvent, GestureHoldEndEvent,
            GesturePinchBeginEvent, GesturePinchEndEvent, GesturePinchUpdateEvent,
            GestureSwipeBeginEvent, GestureSwipeEndEvent, GestureSwipeUpdateEvent, GrabStartData,
            MotionEvent, PointerGrab, PointerHandle, PointerInnerHandle, RelativeMotionEvent,
        },
    },
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point, SERIAL_COUNTER, Serial},
    wayland::compositor::{SurfaceAttributes, with_states},
};

use crate::compositor::State;

type Focused = Option<(<State as SeatHandler>::PointerFocus, Point<f64, Logical>)>;

pub struct PopupPointer {
    popup: PopupGrab<State>,
    inner: PopupPointerGrab<State>,
    /// The last press inside the popup's client: the start a drag out of the menu takes. The grab's
    /// own start data stays the popup grab's, whose focus is the popups' root.
    press: Option<GrabStartData<State>>,
    /// The grab hands over to its copy under a press's serial: the popup's keyboard grab stays.
    rekeying: bool,
}

impl PopupPointer {
    pub fn new(popup: &PopupGrab<State>) -> PopupPointer {
        PopupPointer {
            popup: popup.clone(),
            inner: PopupPointerGrab::new(popup),
            press: None,
            rekeying: false,
        }
    }
}

pub fn holding(pointer: &PointerHandle<State>) -> Option<PopupGrab<State>> {
    pointer.with_grab(|_, g| g.downcast_ref::<PopupPointer>().map(|p| p.popup.clone())).flatten()
}

/// The popups a grab keeps open.
pub trait Popups {
    fn has_ended(&self) -> bool;
    fn close(&mut self);
}

impl Popups for PopupGrab<State> {
    fn has_ended(&self) -> bool {
        PopupGrab::has_ended(self)
    }

    fn close(&mut self) {
        self.ungrab(PopupUngrabStrategy::All);
    }
}

/// The popup grab a running drag holds, with the serial it was asked for under.
pub struct Held<G>(Option<(G, Serial)>);

impl<G> Default for Held<G> {
    fn default() -> Self {
        Held(None)
    }
}

impl<G: Popups> Held<G> {
    pub fn hold(&mut self, grab: G, serial: Serial) {
        self.0 = Some((grab, serial));
    }

    /// While its popups are open.
    pub fn grab(&self) -> Option<&G> {
        self.0.as_ref().map(|(g, _)| g).filter(|g| !g.has_ended())
    }

    pub fn is_open(&self) -> bool {
        self.grab().is_some()
    }

    /// False when none are open.
    pub fn dismiss(&mut self) -> bool {
        match self.0.take() {
            Some((mut g, _)) if !g.has_ended() => {
                g.close();
                true
            }
            _ => false,
        }
    }

    /// The grab to set again once the drag ends.
    pub fn give_back(&mut self) -> Option<(G, Serial)> {
        self.0.take().filter(|(g, _)| !g.has_ended())
    }
}

/// Through the pointer's grab or a running drag's.
pub fn open(state: &State) -> bool {
    holding(&state.pointer()).is_some() || state.dnd.holds_popup()
}

/// As a press outside the client popups would: the keyboard goes [`home`], and a drag that holds
/// their grab drops it. False when no client popup holds the seat.
pub fn dismiss(state: &mut State) -> bool {
    let pointer = state.pointer();
    let Some(mut popup) = holding(&pointer) else {
        // The drag took the keyboard grab off the popups when it took the
        // pointer (`PopupPointer::unset`), or they asked during the drag.
        return state.dnd.dismiss_held_popup();
    };
    popup.ungrab(PopupUngrabStrategy::All);
    // Unsetting the pointer grab ends the keyboard grab with it.
    pointer.unset_grab(state, SERIAL_COUNTER.next_serial(), InputTime::now());
    true
}

/// The surface `popup` and those below it opened on.
fn root_of(popup: &PopupGrab<State>) -> Option<WlSurface> {
    popup.keyboard_grab_start_data().focus.clone()
}

/// The keyboard moves to `to`: a menu open on another surface closes, as its grab would keep the
/// keys whichever window is focused.
pub fn keyboard_moves(state: &mut State, to: Option<&WlSurface>) {
    let menu = holding(&state.pointer()).or_else(|| state.dnd.held_popup());
    if menu.is_some_and(|m| root_of(&m).as_ref() != to) {
        dismiss(state);
    }
}

/// Who has the keyboard once the menus on `root` are gone: `root`, or the focused window in place
/// of a window that is not focused or a bar that takes no keys.
fn home(state: &State, root: &WlSurface) -> WlSurface {
    let focused = state.focused.and_then(|w| state.win(w)).filter(|w| !w.shaded);
    let passes_on = !crate::layer::holds_keyboard(state)
        && (state.window_for_surface(root).is_some() || crate::layer::takes_no_keys(state, root));
    focused.filter(|_| passes_on).map_or_else(|| root.clone(), |w| w.wl_surface().clone())
}

/// Tells the client to close the xdg popups on `root` that `which` takes; an input method's stay.
pub fn close_on(root: &WlSurface, which: impl Fn(&WlSurface) -> bool) {
    let popups: Vec<_> = PopupManager::popups_for_surface(root)
        .filter_map(|(p, _)| (matches!(p, PopupKind::Xdg(_)) && which(p.wl_surface())).then_some(p))
        .collect();
    for popup in &popups {
        let _ = PopupManager::dismiss_popup(root, popup);
    }
}

/// A press no client hears closes the focused window's popups that hold no grab, as its program
/// cannot tell. One that takes no input, a tooltip, stays; a grab closes its own popups.
pub fn press_unheard(state: &State) {
    if open(state) {
        return;
    }
    if let Some(w) = state.focused.and_then(|w| state.win(w)) {
        close_on(w.wl_surface(), takes_input);
    }
}

fn takes_input(surface: &WlSurface) -> bool {
    with_states(surface, |s| {
        let mut attributes = s.cached_state.get::<SurfaceAttributes>();
        let region = &attributes.current().input_region;
        region.as_ref().is_none_or(|r| !r.rects.is_empty())
    })
}

/// The keyboard leaves destroyed popup `gone` now, not on the next key: for the popup below it or
/// [`home`], or under the desktop's lock, or the console's in lock mode, for no client.
pub fn popup_gone(state: &mut State, gone: &WlSurface, root: &WlSurface) {
    let (keyboard, pointer) = (state.keyboard(), state.pointer());
    state.popups.cleanup();
    if holding(&pointer).is_some_and(|g| g.has_ended()) {
        pointer.unset_grab(state, SERIAL_COUNTER.next_serial(), InputTime::now());
    }
    if keyboard.current_focus().as_ref() == Some(gone) {
        let to = holding(&pointer).map_or_else(|| Some(home(state, root)), |g| g.current_grab());
        let to =
            to.filter(|s| !(state.desktop_locked() || crate::layer::under_console_lock(state, s)));
        // Smithay reports no focus change to nothing.
        if to.is_none() {
            state.keyboard_turn.left();
        }
        state.vk_restore();
        keyboard.set_focus(state, to, SERIAL_COUNTER.next_serial());
        state.follow_frame_keys();
    }
}

/// Under a client popup's grab, the last press inside its client while its button is down.
pub fn press_start(pointer: &PointerHandle<State>) -> Option<GrabStartData<State>> {
    pointer
        .with_grab(|_, g| match g.downcast_ref::<PopupPointer>() {
            Some(p) => p.press.clone(),
            None => Some(g.start_data().clone()),
        })
        .flatten()
}

/// Whether the pointer's grab may pass to a popup grab asked for with `serial`, on a chain whose
/// topmost grab was asked for with `parent` (the new popup's own serial when it is the first).
/// `held` keys the pointer's grab and, when it is a client popup's, `popup` is the serial that one
/// was asked for with. It may when the grab is the press the new popup names, or the chain's own,
/// under its popup serial or a press re-keyed it to.
pub fn joins(held: Serial, popup: Option<Serial>, serial: Serial, parent: Serial) -> bool {
    held == serial || held == parent || popup == Some(parent)
}

/// True when `pointer` has no grab.
pub fn pointer_joins(pointer: &PointerHandle<State>, serial: Serial, parent: Serial) -> bool {
    pointer
        .with_grab(|held, g| {
            let popup = g.downcast_ref::<PopupPointer>().map(|p| p.popup.serial());
            joins(held, popup, serial, parent)
        })
        .unwrap_or(true)
}

impl PointerGrab<State> for PopupPointer {
    fn motion(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        focus: Focused,
        event: &MotionEvent,
    ) {
        self.inner.motion(data, handle, focus, event);
    }

    fn relative_motion(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        focus: Focused,
        event: &RelativeMotionEvent,
    ) {
        self.inner.relative_motion(data, handle, focus, event);
    }

    /// A press inside the popup's client re-keys the grab to its serial; one elsewhere dismisses
    /// the popups. A drag starts only from a press still held.
    fn button(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        event: &ButtonEvent,
    ) {
        self.inner.button(data, handle, event);
        if event.state == ButtonState::Released {
            self.press.take_if(|p| p.button == event.button);
        } else if !self.popup.has_ended() {
            self.rekeying = true;
            let mut next = PopupPointer::new(&self.popup);
            next.press = Some(GrabStartData {
                focus: handle.current_focus(),
                button: event.button,
                location: handle.current_location(),
            });
            handle.set_grab(self, data, event.serial, Focus::Keep, next);
        }
    }

    fn axis(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        details: AxisFrame,
    ) {
        self.inner.axis(data, handle, details);
    }

    fn frame(&mut self, data: &mut State, handle: &mut PointerInnerHandle<'_, State>) {
        self.inner.frame(data, handle);
    }

    fn gesture_swipe_begin(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        event: &GestureSwipeBeginEvent,
    ) {
        self.inner.gesture_swipe_begin(data, handle, event);
    }

    fn gesture_swipe_update(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        event: &GestureSwipeUpdateEvent,
    ) {
        self.inner.gesture_swipe_update(data, handle, event);
    }

    fn gesture_swipe_end(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        event: &GestureSwipeEndEvent,
    ) {
        self.inner.gesture_swipe_end(data, handle, event);
    }

    fn gesture_pinch_begin(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        event: &GesturePinchBeginEvent,
    ) {
        self.inner.gesture_pinch_begin(data, handle, event);
    }

    fn gesture_pinch_update(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        event: &GesturePinchUpdateEvent,
    ) {
        self.inner.gesture_pinch_update(data, handle, event);
    }

    fn gesture_pinch_end(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        event: &GesturePinchEndEvent,
    ) {
        self.inner.gesture_pinch_end(data, handle, event);
    }

    fn gesture_hold_begin(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        event: &GestureHoldBeginEvent,
    ) {
        self.inner.gesture_hold_begin(data, handle, event);
    }

    fn gesture_hold_end(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        event: &GestureHoldEndEvent,
    ) {
        self.inner.gesture_hold_end(data, handle, event);
    }

    fn start_data(&self) -> &GrabStartData<State> {
        self.inner.start_data()
    }

    /// The popup's keyboard grab goes too, unless the grab only passed to its own copy.
    fn unset(&mut self, data: &mut State) {
        if self.rekeying {
            return;
        }
        self.inner.unset(data);
        // Smithay gave the keyboard to the root.
        let keyboard = data.keyboard();
        let at = |root: &WlSurface| keyboard.current_focus().as_ref() == Some(root);
        // A submenu's grab takes the place of its menu's, which has not ended.
        if self.popup.has_ended()
            && let Some(root) = root_of(&self.popup).filter(at)
        {
            let to = home(data, &root);
            data.vk_restore();
            keyboard.set_focus(data, Some(to), SERIAL_COUNTER.next_serial());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::keys::*;

    fn s(n: u32) -> Serial {
        Serial::from(n)
    }

    #[derive(Default)]
    struct Menu {
        ended: bool,
        closed: bool,
    }

    impl Popups for std::rc::Rc<std::cell::RefCell<Menu>> {
        fn has_ended(&self) -> bool {
            self.borrow().ended
        }

        fn close(&mut self) {
            let mut m = self.borrow_mut();
            m.closed = true;
            m.ended = true;
        }
    }

    #[test]
    fn a_held_menu_dismissed_mid_drag_closes_and_is_not_given_back() {
        let menu = std::rc::Rc::new(std::cell::RefCell::new(Menu::default()));
        let mut held = Held::default();
        held.hold(menu.clone(), s(7));
        assert!(held.is_open());
        assert!(held.dismiss());
        assert!(menu.borrow().closed, "dismissing closes the held popups");
        assert!(!held.is_open());
        assert!(held.give_back().is_none(), "the drag's end grabs nothing");
    }

    #[test]
    fn a_held_menu_still_open_at_the_drags_end_is_given_back_once() {
        let menu = std::rc::Rc::new(std::cell::RefCell::new(Menu::default()));
        let mut held = Held::default();
        held.hold(menu.clone(), s(7));
        assert_eq!(held.give_back().map(|(_, s)| s), Some(s(7)));
        assert!(held.give_back().is_none());
        assert!(!menu.borrow().closed);
    }

    #[test]
    fn a_held_menu_the_client_closed_is_neither_open_nor_dismissed() {
        let menu = std::rc::Rc::new(std::cell::RefCell::new(Menu::default()));
        let mut held = Held::default();
        held.hold(menu.clone(), s(7));
        menu.borrow_mut().ended = true;
        assert!(!held.is_open());
        assert!(!held.dismiss());
        assert!(!menu.borrow().closed);
    }

    #[test]
    fn a_submenu_joins_its_menu_after_a_press_on_the_menu() {
        assert!(joins(s(7), None, s(7), s(7)), "a first popup, by the press that opened it");
        assert!(!joins(s(3), None, s(7), s(7)));
        // The menu was opened with 7; a press on it (12) re-keyed the grab.
        assert!(joins(s(12), Some(s(7)), s(12), s(7)));
        // A submenu opened on hover names another serial (15).
        assert!(joins(s(12), Some(s(7)), s(15), s(7)));
        assert!(joins(s(7), Some(s(7)), s(15), s(7)));
    }

    #[test]
    fn a_window_a_program_switches_to_from_its_own_menu_gets_the_keyboard() {
        let (mut h, mut c, other) =
            crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
        let menu = h.map_popup(&mut c, t, 100, 80);
        assert_eq!(c.side.keyboard_focus.as_ref(), Some(&menu.surface));
        assert!(h.state.task_window(other.id.raw(), reprisebus::tray::WindowAct::Activate, None));
        h.roundtrip(&mut c);
        assert_eq!(c.side.keyboard_focus.as_ref(), Some(&c.side.shells[other.shell].surface));
    }

    #[test]
    fn a_click_on_another_window_closes_the_menu_and_that_window_hears_the_keys() {
        // A click on the menu's own window is its program's to answer.
        let rows = [
            ("its own window", true, true),
            ("another window of its program", false, true),
            ("another program's window", false, false),
        ];
        for ((what, own, same_program), title) in
            rows.into_iter().flat_map(|r| [(r, false), (r, true)])
        {
            let mut h = crate::harness::Harness::new();
            h.output("TEST-1", 1024, 768);
            let (mut c, mut o) = (h.connect(), h.connect());
            let theirs = if same_program { &mut c } else { &mut o };
            let other = h.map_toplevel(theirs, "test.app", 300, 200);
            h.state.move_to(other.id, 500, 400);
            let t = h.map_toplevel(&mut c, "test.app", 300, 200);
            h.state.move_to(t.id, 20, 20);
            h.roundtrip(&mut c);
            let menu = h.map_popup(&mut c, t, 100, 80);
            assert_eq!(c.side.keyboard_focus.as_ref(), Some(&menu.surface));

            let on = if own { t } else { other };
            let w = h.state.win(on.id).expect("the window");
            let r = if title { w.geom.caption } else { w.geom.client };
            h.click(f64::from(w.x + r.x + r.width / 2), f64::from(w.y + r.y + r.height - 5));
            h.roundtrip(&mut c);
            h.roundtrip(&mut o);
            let what = format!("{what}, its title: {title}");
            assert_eq!(h.state.focused, Some(on.id), "{what}");
            let stays = own && !title;
            assert_eq!(c.side.popups_done.is_empty(), stays, "{what}");
            let side = if same_program { &c.side } else { &o.side };
            let window = &side.shells[on.shell].surface;
            let hears = if stays { &menu.surface } else { window };
            assert_eq!(side.keyboard_focus.as_ref(), Some(hears), "{what}");
        }
    }

    #[test]
    fn a_click_on_the_desktop_closes_the_menu_and_takes_the_keyboard_from_its_window() {
        let (mut h, mut c, t) =
            crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
        h.state.move_to(t.id, 20, 20);
        let menu = h.map_popup(&mut c, t, 100, 80);
        assert_eq!(c.side.keyboard_focus.as_ref(), Some(&menu.surface));
        h.click(800.0, 600.0);
        h.roundtrip(&mut c);
        assert_eq!(c.side.popups_done, [menu.popup]);
        assert_eq!((h.state.focused, c.side.keyboard_focus), (None, None));
    }

    #[test]
    fn a_menu_open_as_the_desktop_locks_closes() {
        let (mut h, mut c, t) =
            crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
        let menu = h.map_popup(&mut c, t, 100, 80);
        crate::lockview::lock(&mut h.state);
        h.roundtrip(&mut c);
        assert_eq!(c.side.popups_done, [menu.popup]);
    }

    #[test]
    fn a_menu_its_client_hides_on_escape_gives_the_keyboard_back_to_its_window() {
        let (mut h, mut c, t) =
            crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
        let window = c.side.shells[t.shell].surface.clone();
        assert_eq!(c.side.keyboard_focus.as_ref(), Some(&window));
        let menu = h.map_popup(&mut c, t, 100, 80);
        assert_eq!(c.side.keyboard_focus.as_ref(), Some(&menu.surface));
        h.key(KEY_ESC, true);
        h.roundtrip(&mut c);
        c.hide_popup(&menu);
        h.roundtrip(&mut c);
        assert_eq!(c.side.keyboard_focus.as_ref(), Some(&window));
        h.key(KEY_ESC, false);
        h.tap_key(KEY_A);
        h.roundtrip(&mut c);
        assert_eq!(c.side.keyboard_focus.as_ref(), Some(&window));
        assert!(c.side.keys.ends_with(&[(KEY_A, true), (KEY_A, false)]));
    }

    #[test]
    fn a_popup_grab_from_a_client_without_the_keyboard_or_the_press_gets_popup_done() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut other = h.connect_sandboxed();
        let behind = h.map_toplevel(&mut other, "other.app", 200, 150);
        let (mut c, t) = h.client("test.app", 300, 200);
        let window = c.side.shells[t.shell].surface.clone();
        h.roundtrip(&mut other);
        assert_eq!(c.side.keyboard_focus.as_ref(), Some(&window));
        assert_eq!(other.side.keyboard_focus, None);

        let menu = h.map_popup(&mut other, behind, 100, 80);
        h.roundtrip(&mut c);
        assert_eq!(other.side.popups_done, std::slice::from_ref(&menu.popup));
        assert!(!open(&h.state));
        h.tap_key(KEY_A);
        h.roundtrip(&mut c);
        h.roundtrip(&mut other);
        assert_eq!(c.side.keyboard_focus.as_ref(), Some(&window));
        assert!(c.side.keys.ends_with(&[(KEY_A, true), (KEY_A, false)]));
        assert_eq!(other.side.keyboard_focus, None);
        assert!(other.side.keys.is_empty(), "{:?}", other.side.keys);

        h.state.focus_window(behind.id);
        h.roundtrip(&mut other);
        crate::lockview::lock(&mut h.state);
        let menu = h.map_popup(&mut other, behind, 100, 80);
        assert_eq!(other.side.popups_done.last(), Some(&menu.popup), "asked for under the lock");
    }

    #[test]
    fn a_panel_without_the_keyboard_opens_its_menu_with_the_press_it_heard() {
        let (mut h, mut c, t) =
            crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
        let mut bar = h.connect();
        let panel = h.map_panel(&mut bar);
        h.click(20.0, 10.0);
        h.roundtrip(&mut bar);
        h.roundtrip(&mut c);
        assert_eq!(h.state.focused, Some(t.id), "the panel takes no focus");
        let press = bar.side.button_serial;
        let menu = h.panel_popup(&mut bar, &panel, 120, 90, true);
        assert!(bar.side.popups_done.is_empty());
        assert_eq!(bar.side.keyboard_focus.as_ref(), Some(&menu.surface));
        let root = root_of(&holding(&h.state.pointer()).expect("the menu's grab")).unwrap();

        h.roundtrip(&mut c);
        let enters = c.side.enters;
        // One that opens under the pointer names the press that opened its menu.
        let submenu = bar.popup_on(&menu.xdg);
        submenu.popup.grab(bar.side.seat.as_ref().expect("wl_seat"), press);
        submenu.surface.commit();
        h.roundtrip(&mut bar);
        h.roundtrip(&mut c);
        assert!(bar.side.popups_done.is_empty());
        assert_eq!(c.side.enters, enters, "the window gets no keyboard while a menu is open");
        bar.hide_popup(&submenu);
        bar.hide_popup(&menu);
        h.roundtrip(&mut bar);
        h.roundtrip(&mut c);
        assert_eq!(c.side.keyboard_focus.as_ref(), Some(&c.side.shells[t.shell].surface));

        let window = h.state.win(t.id).unwrap().wl_surface().clone();
        assert_eq!(home(&h.state, &root), window);
        h.state.win_mut(t.id).unwrap().shaded = true;
        assert_eq!(home(&h.state, &root), root, "a rolled up window takes no keys");
        h.state.win_mut(t.id).unwrap().shaded = false;
        let mut launcher = h.connect();
        let _flyout = h.map_flyout(&mut launcher);
        assert_eq!(home(&h.state, &root), root);
    }

    #[test]
    fn a_keymap_made_for_typed_text_reaches_no_other_programs_menu_and_does_not_leave_one() {
        for im_grab in [false, true] {
            let (mut h, mut c, _) =
                crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
            let mut bar = h.connect();
            let panel = h.map_panel(&mut bar);
            let mut v = h.connect();
            let vk = v.virtual_keyboard_on("de");
            let types = |h: &mut crate::harness::Harness, v: &mut crate::harness::TestClient| {
                v.vk_key(vk, KEY_B, true);
                v.vk_key(vk, KEY_B, false);
                h.roundtrip(v);
            };
            types(&mut h, &mut v);
            h.click(20.0, 10.0);
            h.roundtrip(&mut bar);
            bar.side.keymap = None;
            let menu = h.panel_popup(&mut bar, &panel, 120, 90, true);
            assert_eq!(bar.side.keyboard_focus.as_ref(), Some(&menu.surface));
            assert!(bar.side.keymap.is_none(), "typed into the window");

            h.roundtrip(&mut c);
            c.side.keymap = None;
            types(&mut h, &mut v);
            h.roundtrip(&mut bar);
            assert!(bar.side.keymap.is_some());
            if im_grab {
                let kb = h.state.keyboard();
                let grab = Passthrough(smithay::input::keyboard::GrabStartData { focus: None });
                kb.set_grab(&mut h.state, grab, SERIAL_COUNTER.next_serial());
            }
            bar.hide_popup(&menu);
            h.roundtrip(&mut bar);
            h.roundtrip(&mut c);
            assert!(c.side.keyboard_focus.is_some());
            assert!(c.side.keymap.is_none(), "typed into the menu, under another grab: {im_grab}");
        }
    }

    #[test]
    fn a_press_ends_its_menu_rights_once_the_user_types_into_another_window() {
        let (mut h, mut c, t) =
            crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
        let window = c.side.shells[t.shell].surface.clone();
        let mut bar = h.connect();
        let panel = h.map_panel(&mut bar);
        h.click(20.0, 10.0);
        h.roundtrip(&mut bar);
        h.tap_key(KEY_A);
        h.roundtrip(&mut c);
        assert!(c.side.keys.ends_with(&[(KEY_A, true), (KEY_A, false)]));
        let menu = h.panel_popup(&mut bar, &panel, 120, 90, true);
        assert_eq!(bar.side.popups_done, std::slice::from_ref(&menu.popup));
        h.roundtrip(&mut c);
        assert_eq!(c.side.keyboard_focus.as_ref(), Some(&window));
    }

    #[test]
    fn a_window_a_drag_was_dropped_on_opens_its_drop_menu_without_the_keyboard() {
        let (mut h, mut a, mut b, target) = crate::harness::drop_from_a_onto_b();
        let menu = h.map_popup(&mut b, target, 100, 80);
        assert!(
            b.side.popups_done.is_empty(),
            "the drop menu keeps its grab: {:?}",
            b.side.popups_done
        );
        assert_eq!(b.side.keyboard_focus.as_ref(), Some(&menu.surface));
        b.hide_popup(&menu);
        h.roundtrip(&mut b);
        h.roundtrip(&mut a);
        assert_eq!(b.side.keyboard_focus, None, "the active window has it again");
        assert!(a.side.keyboard_focus.is_some());
    }

    #[test]
    fn a_window_a_drag_was_dropped_on_but_never_took_opens_no_drop_menu() {
        let untaken = [
            crate::harness::drop_from_a_onto_b_taking(false),
            crate::harness::drop_from_a_onto_b_declined(),
        ];
        for (mut h, _a, mut b, target) in untaken {
            let menu = h.map_popup(&mut b, target, 100, 80);
            assert_eq!(b.side.popups_done, std::slice::from_ref(&menu.popup));
            assert_eq!(b.side.keyboard_focus, None);
        }
    }

    #[test]
    fn a_drop_ends_its_menu_rights_once_the_user_types_into_another_window() {
        let (mut h, mut a, mut b, target) = crate::harness::drop_from_a_onto_b();
        h.tap_key(KEY_A);
        h.roundtrip(&mut a);
        assert!(a.side.keys.ends_with(&[(KEY_A, true), (KEY_A, false)]));
        let menu = h.map_popup(&mut b, target, 100, 80);
        assert_eq!(b.side.popups_done, std::slice::from_ref(&menu.popup));
        assert_eq!(b.side.keyboard_focus, None);
    }

    /// As an input method's grab does.
    struct Passthrough(smithay::input::keyboard::GrabStartData<State>);

    impl smithay::input::keyboard::KeyboardGrab<State> for Passthrough {
        fn input(
            &mut self,
            data: &mut State,
            handle: &mut smithay::input::keyboard::KeyboardInnerHandle<'_, State>,
            keycode: smithay::input::keyboard::Keycode,
            state: smithay::backend::input::KeyState,
            modifiers: Option<smithay::input::keyboard::ModifiersState>,
            serial: Serial,
            time: InputTime,
        ) {
            handle.input(data, keycode, state, modifiers, serial, time);
        }

        fn input_repeat(
            &mut self,
            data: &mut State,
            handle: &mut smithay::input::keyboard::KeyboardInnerHandle<'_, State>,
            keycode: smithay::input::keyboard::Keycode,
            serial: Serial,
            time: InputTime,
        ) {
            handle.input_repeat(data, keycode, serial, time);
        }

        fn set_focus(
            &mut self,
            data: &mut State,
            handle: &mut smithay::input::keyboard::KeyboardInnerHandle<'_, State>,
            focus: Option<WlSurface>,
            serial: Serial,
        ) {
            handle.set_focus(data, focus, serial);
        }

        fn start_data(&self) -> &smithay::input::keyboard::GrabStartData<State> {
            &self.0
        }

        fn unset(&mut self, _: &mut State) {}
    }

    #[test]
    fn a_menu_closed_under_another_keyboard_grab_still_gives_the_keyboard_back() {
        let (mut h, mut c, t) =
            crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
        let window = c.side.shells[t.shell].surface.clone();
        let menu = h.map_popup(&mut c, t, 100, 80);
        assert_eq!(c.side.keyboard_focus.as_ref(), Some(&menu.surface));
        let kb = h.state.keyboard();
        let grab = Passthrough(smithay::input::keyboard::GrabStartData { focus: None });
        kb.set_grab(&mut h.state, grab, SERIAL_COUNTER.next_serial());
        c.hide_popup(&menu);
        h.roundtrip(&mut c);
        h.tap_key(KEY_A);
        h.roundtrip(&mut c);
        assert_eq!(c.side.keyboard_focus.as_ref(), Some(&window));
        assert!(c.side.keys.ends_with(&[(KEY_A, true), (KEY_A, false)]));
    }
}
