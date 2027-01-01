//! An X11 menu closes on a press its X pointer grab sees, but Xwayland sees only input sent to its
//! surfaces: [`dismiss`] presses through Xwayland where Reprise or a Wayland client takes the input.

use smithay::{
    backend::input::{ButtonState, InputTime},
    input::pointer::{ButtonEvent, MotionEvent},
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER},
    xwayland::xwm::{WmWindowType, X11Surface, X11Window},
};

use super::helper::Req;
use crate::compositor::State;
use crate::window::Window;

/// `BTN_LEFT` from linux/input-event-codes.h.
const BTN_LEFT: u32 = 0x110;
/// `BTN_FORWARD`, which Xwayland sends as X button 10: a press programs leave unbound, though the
/// menus of GTK, Qt and Tk close on it. Wine's do not: it knows nine buttons.
const BTN_FORWARD: u32 = 0x115;

#[cfg(test)]
thread_local! {
    /// Calls of [`dismiss`] on this thread.
    pub(crate) static DISMISSES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Whether a window of type `kind` is a menu that holds the X pointer grab while open.
fn is_menu(kind: Option<WmWindowType>) -> bool {
    matches!(
        kind,
        Some(
            WmWindowType::Combo
                | WmWindowType::DropdownMenu
                | WmWindowType::Menu
                | WmWindowType::PopupMenu
        )
    )
}

/// Whether a pointer grab makes `x` a menu. Wine types its menus as dialogs.
pub fn maybe_menu(x: &X11Surface) -> bool {
    x.is_override_redirect() && matches!(x.window_type(), None | Some(WmWindowType::Dialog))
}

/// The shown windows that may be menus and are not known as such. One that fills a screen is a
/// game's, which grabs the pointer too.
fn unknown(state: &State) -> Vec<X11Window> {
    let fills = |x: &X11Surface| {
        let shown = x.last_configure();
        state.scene.outputs().iter().any(|o| shown.contains_rect(reprisescene::output_rect(o)))
    };
    (state.windows.iter().filter(|w| w.mapped))
        .filter_map(Window::x11)
        .filter(|x| maybe_menu(x) && !fills(x))
        .map(X11Surface::window_id)
        .filter(|id| !state.xwayland.grabbing.contains(id))
        .collect()
}

/// Asks the helper again about windows that may be menus: Wine grabs the pointer for a right-click
/// menu only after it shows. [`close_asked`] follows a yes.
pub fn ask_again(state: &State) {
    let asked = unknown(state);
    if !asked.is_empty() {
        state.xwayland.send(Req::Grabbed(asked, true));
    }
}

/// The helper's yes to [`ask_again`], or to the question as one of `windows` came.
pub(super) fn grabbed(state: &mut State, mut windows: Vec<X11Window>, close: bool) {
    windows.retain(|&w| state.window_for_x11_id(w).is_some());
    state.xwayland.grabbing.extend(&windows);
    if close {
        state.xwayland.closing = windows;
        close_asked(state);
    }
}

/// Closes the menus that a press asked about. While a button is held, or the menu that the press
/// opened in a Wayland program is up, they wait for the next release.
pub fn close_asked(state: &mut State) {
    if state.pointer().is_grabbed() {
        return;
    }
    let asked = std::mem::take(&mut state.xwayland.closing);
    if asked.iter().any(|w| state.xwayland.grabbing.contains(w)) {
        dismiss(state);
    }
}

/// Typed as a menu, or known by an X client's pointer grab ([`maybe_menu`]).
pub fn is_open_menu(state: &State, w: &Window) -> bool {
    w.mapped
        && w.override_redirect
        && w.x11().is_some_and(|x| {
            is_menu(x.window_type()) || state.xwayland.grabbing.contains(&x.window_id())
        })
}

/// A point of `area` that no rect of `covered` holds, bottom corners first. Every uncovered region
/// has a point on an edge of `area` or just outside a rect on each axis, so only those are tried.
fn free_point(
    area: Rectangle<i32, Logical>,
    covered: &[Rectangle<i32, Logical>],
) -> Option<Point<i32, Logical>> {
    let (l, t) = (area.loc.x, area.loc.y);
    let (r, b) = (l + area.size.w - 1, t + area.size.h - 1);
    let xs: Vec<i32> = [l, r]
        .into_iter()
        .chain(covered.iter().flat_map(|c| [c.loc.x - 1, c.loc.x + c.size.w]))
        .filter(|x| (l..=r).contains(x))
        .collect();
    let ys = [b, t]
        .into_iter()
        .chain(covered.iter().flat_map(|c| [c.loc.y + c.size.h, c.loc.y - 1]))
        .filter(|y| (t..=b).contains(y));
    ys.flat_map(|y| xs.iter().map(move |&x| Point::from((x, y))))
        .find(|&p| !covered.iter().any(|c| c.contains(p)))
}

/// Where to press and with which button. A left press outside every X window (`windows`) reaches
/// the root window, so it only closes what a grab holds open. With none free, the grab takes a
/// `BTN_FORWARD` press anywhere off the override-redirect windows (`popups`).
fn press_at(
    area: Rectangle<i32, Logical>,
    windows: &[Rectangle<i32, Logical>],
    popups: &[Rectangle<i32, Logical>],
) -> Option<(Point<i32, Logical>, u32)> {
    free_point(area, windows)
        .map(|p| (p, BTN_LEFT))
        .or_else(|| free_point(area, popups).map(|p| (p, BTN_FORWARD)))
}

/// Whether the open `menus` are owed a press: one of them has not had one (`pressed`).
fn due(menus: &[X11Window], pressed: &[X11Window]) -> bool {
    menus.iter().any(|m| !pressed.contains(m))
}

/// Whether the keyboard moving to an X11 window (`Some(true)`), another surface or none closes the
/// open X11 menus. A move between X11 windows stays under the menu's grab: a submenu takes it.
pub fn keyboard_move_closes(to_x11: Option<bool>) -> bool {
    to_x11 != Some(true)
}

/// Presses once for the open X11 menus, then gives the pointer back to what lies under it. Not
/// while the pointer is grabbed or the screen is locked. With none known, asks for them.
pub fn dismiss(state: &mut State) {
    #[cfg(test)]
    DISMISSES.set(DISMISSES.get() + 1);
    let pointer = state.pointer();
    if pointer.is_grabbed() || state.desktop_locked() {
        return;
    }
    let mut menus = Vec::new();
    let mut windows = Vec::new();
    let mut popups = Vec::new();
    let mut target = None;
    for w in &state.windows {
        let Some(x) = w.x11() else { continue };
        // `geometry()` has the size alone, at (0, 0).
        windows.push(x.last_configure());
        if w.override_redirect {
            popups.push(x.last_configure());
        }
        if is_open_menu(state, w) {
            menus.push(x.window_id());
            let (ox, oy) = w.surface_origin();
            target = Some((w.wl_surface().clone(), Point::from((ox as f64, oy as f64))));
        }
    }
    if !due(&menus, &state.xwayland.pressed) {
        state.xwayland.pressed = menus;
        ask_again(state);
        return;
    }
    let Some((surface, origin)) = target else {
        return;
    };
    let Some((at, btn)) = press_at(state.output_area(), &windows, &popups) else {
        return;
    };
    state.xwayland.pressed = menus;
    let pos = state.pointer_location();
    let time = InputTime::now();
    pointer.motion(
        state,
        Some((surface.into(), origin)),
        &MotionEvent { location: at.to_f64(), serial: SERIAL_COUNTER.next_serial(), time },
    );
    for button in [ButtonState::Pressed, ButtonState::Released] {
        pointer.button(
            state,
            &ButtonEvent { button: btn, state: button, serial: SERIAL_COUNTER.next_serial(), time },
        );
    }
    pointer.frame(state);
    state.repoint(pos, time);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::x11::{X11Client, await_x, x_once};
    use crate::harness::{Harness, LEFT, TestClient, Toplevel};
    use crate::window::WindowId;
    use x11rb::connection::Connection as _;
    use x11rb::protocol::{Event, xproto::ConnectionExt as _};

    const POPUP: Option<&str> = Some("_NET_WM_WINDOW_TYPE_POPUP_MENU");
    const DIALOG: Option<&str> = Some("_NET_WM_WINDOW_TYPE_DIALOG");

    fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Logical> {
        Rectangle::new((x, y).into(), (w, h).into())
    }

    #[test]
    fn menus_dropdowns_and_combo_lists_are_menus_tooltips_are_not() {
        for t in [
            WmWindowType::Combo,
            WmWindowType::DropdownMenu,
            WmWindowType::Menu,
            WmWindowType::PopupMenu,
        ] {
            assert!(is_menu(Some(t)), "{t:?}");
        }
        for t in [
            WmWindowType::Tooltip,
            WmWindowType::Notification,
            WmWindowType::Dnd,
            WmWindowType::Normal,
        ] {
            assert!(!is_menu(Some(t)), "{t:?}");
        }
        assert!(!is_menu(None));
    }

    #[test]
    fn the_press_goes_to_the_first_corner_no_x_window_covers() {
        let area = rect(0, 0, 1920, 1080);
        assert_eq!(free_point(area, &[]), Some((0, 1079).into()));
        let maximized = rect(0, 0, 1920, 1050);
        let menu = rect(0, 1000, 200, 80);
        assert_eq!(free_point(area, &[maximized, menu]), Some((1919, 1079).into()));
        assert_eq!(free_point(area, &[area]), None, "an X window fills the screen");
    }

    #[test]
    fn a_gap_between_windows_that_cover_every_corner_is_free() {
        let area = rect(0, 0, 1920, 1080);
        let left = rect(0, 0, 900, 1080);
        let right = rect(1000, 0, 920, 1080);
        assert_eq!(free_point(area, &[left, right]), Some((900, 1079).into()));
        let top = rect(0, 0, 1920, 500);
        let bottom = rect(0, 600, 1920, 480);
        assert_eq!(free_point(area, &[top, bottom]), Some((0, 500).into()));
    }

    #[test]
    fn a_fullscreen_window_takes_a_forward_press_off_the_menus() {
        let area = rect(0, 0, 1920, 1080);
        let (window, menu) = (rect(100, 100, 800, 600), rect(150, 130, 200, 300));
        let free = press_at(area, &[window, menu], &[menu]);
        assert_eq!(free, Some(((0, 1079).into(), BTN_LEFT)), "a free corner takes a left press");
        let fullscreen = rect(0, 0, 1920, 1080);
        let menu = rect(0, 900, 300, 180);
        assert_eq!(
            press_at(area, &[fullscreen, menu], &[menu]),
            Some(((1919, 1079).into(), BTN_FORWARD))
        );
        let everywhere = rect(0, 0, 1920, 1080);
        assert_eq!(press_at(area, &[fullscreen, everywhere], &[everywhere]), None);
    }

    #[test]
    fn an_open_x11_menu_hears_the_press_and_no_window_is_under_it() {
        // X's button, and where on the screens: the last window fills the last of them.
        for (kind, screens, button, at) in [
            (POPUP, 2, 1, (0, 479)),
            (None, 2, 1, (0, 479)),
            (DIALOG, 2, 1, (0, 479)),
            (POPUP, 1, 10, (0, 479)),
        ] {
            let mut h = Harness::new();
            let outputs: Vec<_> =
                (1..=screens).map(|n| h.output(&format!("TEST-{n}"), 640, 480)).collect();
            let x = h.connect_x11();
            let program = h.map_x11(&x, "test.program", 200, 100);
            let full = h.map_x11(&x, "test.full", 300, 200);
            h.state.set_fullscreen_on(full, true, outputs.last().cloned());
            h.x11_settle(full);
            // A menu typed as none is known by the pointer grab it opens under.
            h.x_grab(&x, h.x11_id(program), false);
            h.map_x11_override(&x, 80, 40, kind);
            if kind != POPUP {
                h.until("the grab is known", |s| !s.xwayland.grabbing.is_empty());
            }
            dismiss(&mut h.state);
            let heard = x_once(&mut h, &x, |c| {
                await_x(c, |e| match e {
                    Event::ButtonPress(e) => Some((e.detail, (e.root_x, e.root_y))),
                    _ => None,
                })
            });
            assert_eq!(heard, (button, at), "{kind:?}, {screens} screens");
            // The next server gives the same window ids again.
            let wm = x.wm_window();
            x.conn().kill_client(wm).unwrap();
            x.conn().flush().unwrap();
            h.until("the server is gone", |s| s.xwayland.wm_id().is_none());
            let left = (&h.state.xwayland.grabbing, &h.state.xwayland.pressed);
            assert_eq!(left, (&vec![], &vec![]), "{kind:?}");
        }
    }

    /// A menu on the screen whose program grabs the pointer only then, and a Wayland window.
    fn late_menu() -> (Harness, X11Client, WindowId, TestClient, Toplevel) {
        let mut h = Harness::new();
        h.output("TEST-1", 640, 480);
        h.add_touchscreen();
        let x = h.connect_x11();
        let program = h.map_x11(&x, "test.program", 200, 100);
        let (mut c, t) = h.client("test.wayland", 200, 100);
        c.bind_touch();
        h.roundtrip(&mut c);
        h.state.move_to(t.id, 400, 300);
        let menu = h.map_x11_override(&x, 80, 40, DIALOG);
        // The helper's answer to this comes after the one about the menu, which finds no grab.
        h.set_x11_property(&x, menu, "_NET_WM_ICON", &[1, 1, u32::MAX]);
        h.until("the icon", |s| s.win(menu).is_some_and(|w| w.icon.is_some()));
        h.x_grab(&x, h.x11_id(program), false);
        (h, x, menu, c, t)
    }

    fn grab_known(h: &mut Harness) {
        h.until("the grab is known", |s| !s.xwayland.grabbing.is_empty());
    }

    #[test]
    fn a_press_elsewhere_closes_a_menu_that_grabbed_after_it_showed() {
        type Act = fn(&mut Harness, &mut TestClient, Toplevel);
        // And how many button events the Wayland window hears.
        let rows: [(&str, Act, usize); 8] = [
            ("the desktop", |h, _, _| h.click(620.0, 200.0), 0),
            (
                "a button held in a window",
                |h, _, t| {
                    let (x, y) = h.centre(t.id);
                    h.pointer_to(x, y);
                    h.button(LEFT, true);
                    grab_known(h);
                    assert!(h.state.xwayland.pressed.is_empty(), "the click stays the window's");
                    h.button(LEFT, false);
                },
                2,
            ),
            (
                "a menu that the press opens, and a click that closes it",
                |h, c, t| {
                    let (x, y) = h.centre(t.id);
                    h.pointer_to(x, y);
                    h.button(LEFT, true);
                    grab_known(h);
                    h.roundtrip(c);
                    h.map_popup(c, t, 80, 40);
                    h.button(LEFT, false);
                    h.click(620.0, 200.0);
                },
                2,
            ),
            (
                "a double click",
                |h, _, t| {
                    let (x, y) = h.centre(t.id);
                    h.click(x, y);
                    h.click(x, y);
                },
                4,
            ),
            (
                "a window moved",
                |h, _, t| {
                    let at = h.state.win(t.id).unwrap().frame_rect();
                    let (x, y) = (f64::from(at.x + at.width / 2), f64::from(at.y + 8));
                    h.pointer_to(x, y);
                    h.button(LEFT, true);
                    h.pointer_to(x - 50.0, y);
                    grab_known(h);
                    h.button(LEFT, false);
                    let now = h.state.win(t.id).unwrap().frame_rect();
                    assert_eq!((now.x, now.y), (at.x - 50, at.y));
                },
                0,
            ),
            (
                "another program's panel",
                |h, c, _| {
                    h.map_panel(c);
                    h.click(100.0, 15.0);
                },
                2,
            ),
            (
                "a finger",
                |h, _, t| {
                    let (x, y) = h.centre(t.id);
                    h.tap(x, y);
                },
                0,
            ),
            ("the Start menu by key", |h, _, _| h.state.toggle_start_from_keys(), 0),
        ];
        for (what, act, clicks) in rows {
            let (mut h, x, _, mut c, t) = late_menu();
            act(&mut h, &mut c, t);
            let press = |e: &Event| match e {
                Event::ButtonPress(e) => Some((e.detail, (e.root_x, e.root_y))),
                _ => None,
            };
            let heard = x_once(&mut h, &x, |c| await_x(c, press));
            assert_eq!(heard, (1, (0, 479)), "{what}");
            let more = x_once(&mut h, &x, |c| {
                c.get_input_focus().unwrap().reply().unwrap();
                std::iter::from_fn(|| c.poll_for_event().unwrap()).find_map(|e| press(&e))
            });
            assert_eq!(more, None, "{what}");
            h.roundtrip(&mut c);
            assert_eq!(c.side.buttons.len(), clicks, "{what}");
        }
    }

    #[test]
    fn a_press_that_asked_about_a_menu_closes_nothing_else() {
        for reopens in [false, true] {
            let (mut h, x, menu, ..) = late_menu();
            h.pointer_to(620.0, 200.0);
            h.button(LEFT, true);
            grab_known(&mut h);
            h.hide_x11(&x, menu);
            if reopens {
                h.map_x11_override(&x, 80, 40, DIALOG);
                grab_known(&mut h);
            }
            h.button(LEFT, false);
            let left = (&h.state.xwayland.closing, &h.state.xwayland.pressed);
            assert_eq!(left, (&vec![], &vec![]), "{reopens}");
        }
        let (mut h, _x, ..) = late_menu();
        h.pointer_to(620.0, 200.0);
        h.button(LEFT, true);
        grab_known(&mut h);
        crate::lockview::lock(&mut h.state);
        assert!(h.state.xwayland.closing.is_empty(), "the lock let the button go");
    }

    #[test]
    fn a_window_that_fills_a_screen_may_be_no_menu() {
        for (size, menu) in [((80, 40), true), ((640, 480), false)] {
            let mut h = Harness::new();
            h.output("TEST-1", 640, 480);
            h.output("TEST-2", 640, 480);
            let x = h.connect_x11();
            let xid = Harness::create_x11_override(&x, (640, 0), size, None);
            h.show_x11(&x, xid);
            assert_eq!(unknown(&h.state) == [xid], menu, "{size:?}");
        }
    }

    #[test]
    fn a_menu_open_at_the_lock_hears_a_press_before_the_first_key_after_it() {
        use x11rb::protocol::xproto::GrabMode;
        for kind in [POPUP, DIALOG] {
            let mut h = Harness::new();
            h.output("TEST-1", 640, 480);
            let x = h.connect_x11();
            let program = h.map_x11(&x, "test.program", 200, 100);
            let xid = h.x11_id(program);
            x_once(&mut h, &x, |c| {
                let mode = GrabMode::ASYNC;
                let asked = c.grab_keyboard(false, xid, x11rb::CURRENT_TIME, mode, mode);
                asked.unwrap().reply().unwrap()
            });
            h.map_x11_override(&x, 80, 40, kind);
            // Wine's right-click menu shows before its grab too.
            h.x_grab(&x, xid, false);
            crate::lockview::lock(&mut h.state);
            if kind != POPUP {
                h.until("the grab is known", |s| !s.xwayland.grabbing.is_empty());
            }
            h.run_for(1);
            crate::lockview::unlock(&mut h.state);
            h.tap_key(crate::harness::keys::KEY_A);
            let first = x_once(&mut h, &x, |c| {
                await_x(c, |e| match e {
                    Event::ButtonPress(_) => Some("a press"),
                    Event::KeyPress(_) => Some("a key"),
                    _ => None,
                })
            });
            assert_eq!(first, "a press", "{kind:?}");
        }
    }

    #[test]
    fn only_a_keyboard_move_off_the_x11_windows_closes_the_menus() {
        assert!(!keyboard_move_closes(Some(true)), "an untyped submenu mapping");
        assert!(keyboard_move_closes(Some(false)), "a Wayland window");
        assert!(keyboard_move_closes(None), "no surface");
    }

    #[test]
    fn each_menu_is_pressed_for_once() {
        assert!(!due(&[], &[]));
        assert!(due(&[7], &[]));
        assert!(!due(&[7], &[7]));
        assert!(due(&[7, 9], &[7]), "a submenu opened since");
        assert!(due(&[9], &[7]), "a menu opened again");
    }
}
