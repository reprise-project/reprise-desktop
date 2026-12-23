//! keyboard-shortcuts-inhibit-unstable-v1 and xwayland-keyboard-grab-unstable-v1:
//! while a surface holds the seat's keyboard and has an inhibitor or an X11
//! keyboard grab, `keyroute` skips the binds and the Super tap. Power, sleep
//! and media keys, VT switching, the binds a dialog lets through (the lock,
//! the magnifier, screenshots) and open menus still work. Super+Shift+Escape
//! suspends every inhibitor and grab until the user presses or types into the
//! window with the keyboard, and it belongs to a program other than the
//! suspended one or one it started. From then on only that program's stay off,
//! until a press or key lands on its window with the keyboard. Input is weighed
//! once it has moved the keyboard, never while the desktop is locked; their new
//! windows, input to Reprise and a window the keyboard only falls to end nothing.

use smithay::{
    reexports::wayland_server::{
        DisplayHandle, Resource, Weak, backend::ClientId, protocol::wl_surface::WlSurface,
    },
    input::Seat,
    reexports::wayland_protocols::xwayland::keyboard_grab::zv1::server::zwp_xwayland_keyboard_grab_v1::ZwpXwaylandKeyboardGrabV1,
    wayland::{
        keyboard_shortcuts_inhibit::{
            KeyboardShortcutsInhibitHandler, KeyboardShortcutsInhibitState,
            KeyboardShortcutsInhibitor,
        },
        xwayland_keyboard_grab::{XWaylandKeyboardGrab, XWaylandKeyboardGrabHandler},
    },
};

use reprisekit::tr;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use std::time::{Duration, Instant};

use crate::compositor::State;

/// How long X11 grabs hold the keyboard before a balloon shows, while the holder has no menu
/// open. A break shorter than this does not start the wait over.
const X11_GRAB_TOLD_AFTER: Duration = Duration::from_secs(2);
/// How long X11 grabs hold the keyboard before a balloon shows with a menu open.
const X11_GRAB_TOLD_CAP: Duration = Duration::from_secs(30);

#[derive(Debug)]
pub struct Inhibit {
    pub state: KeyboardShortcutsInhibitState,
    tracked: Vec<KeyboardShortcutsInhibitor>,
    /// Xwayland's keyboard grabs, each on the surface of the X11 window XGrabKeyboard named
    /// ([`State::grab_holder`]), and that window's program. Seat focus still moves freely.
    grabs: Vec<(ZwpXwaylandKeyboardGrabV1, WlSurface, Option<Taker>)>,
    /// Since when X11 grabs, of any program, have held the keyboard.
    x11_holding: Option<X11Holding>,
    /// The surface with the keyboard, as of the last `refresh_inhibitors`. Weak: a client that
    /// hangs up clears the seat's focus with no focus change, so nothing would refresh it.
    focus: Option<Weak<WlSurface>>,
    suspended: Option<Suspended>,
    /// `focus`'s inhibitor and grab stay off ([`State::refresh_inhibitors`]).
    off: bool,
    /// A press went in during this turn of the loop, weighed at its end
    /// ([`State::recheck_after_press`]).
    pressed: bool,
    /// Programs told by a balloon that they took the shortcuts.
    told: Vec<Taker>,
}

/// A program that may take the shortcuts: a connection, and for Xwayland's an X11 window's
/// process by pid and pidfd inode (0 without a pidfd).
#[derive(Debug, Clone, PartialEq)]
struct Taker {
    client: ClientId,
    x11: Option<(i32, u64)>,
}

/// X11 grabs have held the keyboard `since`, with none holding it from `none_since`.
#[derive(Debug)]
struct X11Holding {
    since: Instant,
    none_since: Option<Instant>,
}

/// Super+Shift+Escape turned off the inhibitor or grab of `program`, with the user's input at
/// `at`. `judged` caches [`State::released`] per program, as it reads `/proc`.
#[derive(Debug)]
struct Suspended {
    program: Option<crate::activation::Minter>,
    at: crate::activation::Mark,
    judged: Vec<(crate::activation::Minter, bool)>,
    /// The user's input went to another program's window with the keyboard since: only
    /// `program`'s stay off.
    turned: bool,
}

impl Inhibit {
    pub fn new(dh: &DisplayHandle) -> Inhibit {
        Inhibit {
            state: KeyboardShortcutsInhibitState::new::<State>(dh),
            tracked: Vec::new(),
            grabs: Vec::new(),
            x11_holding: None,
            focus: None,
            suspended: None,
            off: false,
            pressed: false,
            told: Vec::new(),
        }
    }

    pub fn active(&self) -> bool {
        self.tracked.iter().any(|i| i.is_active()) || self.grab_holds()
    }

    fn grab_holds(&self) -> bool {
        let live = (self.grabs.iter()).filter(|(g, s, _)| g.is_alive() && s.is_alive());
        grab_holds(live.map(|(_, s, _)| s), self.focus().as_ref(), self.off)
    }

    fn focus(&self) -> Option<WlSurface> {
        self.focus.as_ref().and_then(|f| f.upgrade().ok())
    }
}

/// Whether one of the `grabbed` surfaces holds the keyboard: it has the
/// focus and Super+Shift+Escape does not hold its grab `off`.
fn grab_holds<'a, S: PartialEq + 'a>(
    mut grabbed: impl Iterator<Item = &'a S>,
    focus: Option<&S>,
    off: bool,
) -> bool {
    !off && focus.is_some_and(|f| grabbed.any(|s| s == f))
}

fn x11_taker(w: &crate::window::Window, client: ClientId) -> Taker {
    let ino = w.x11_pidfd.as_ref().map_or(0, crate::hang::pidfd_ino);
    Taker {
        client,
        x11: w.x11_pid.map(|pid| (pid, ino)),
    }
}

impl XWaylandKeyboardGrabHandler for State {
    fn keyboard_focus_for_xsurface(&self, surface: &WlSurface) -> Option<WlSurface> {
        Some(surface.clone())
    }

    /// Records the grab instead of installing a seat grab, so the focus
    /// still moves on a click or Alt+Tab once suspended.
    fn grab(&mut self, surface: WlSurface, _seat: Seat<Self>, grab: XWaylandKeyboardGrab<Self>) {
        log::debug!("xwayland keyboard grab on {surface:?}");
        let taker = self.taker_of(&surface);
        let surface = self.grab_holder(&surface).unwrap_or(surface);
        let inhibit = &mut self.key_input.inhibit;
        (inhibit.grabs).retain(|(g, s, _)| g.is_alive() && s.is_alive());
        inhibit.grabs.push((grab.grab().clone(), surface, taker));
        self.prune_told();
    }
}

impl KeyboardShortcutsInhibitHandler for State {
    fn keyboard_shortcuts_inhibit_state(&mut self) -> &mut KeyboardShortcutsInhibitState {
        &mut self.key_input.inhibit.state
    }

    fn new_inhibitor(&mut self, inhibitor: KeyboardShortcutsInhibitor) {
        self.prune_told();
        self.key_input.inhibit.tracked.push(inhibitor);
        let focus = self.seat.get_keyboard().and_then(|k| k.current_focus());
        self.refresh_inhibitors(focus.as_ref());
    }

    fn inhibitor_destroyed(&mut self, inhibitor: KeyboardShortcutsInhibitor) {
        let inhibit = &mut self.key_input.inhibit;
        inhibit.tracked.retain(|i| *i != inhibitor);
    }
}

impl State {
    /// Activate the inhibitor on `focus`, the surface with the seat's keyboard,
    /// and deactivate the rest. Takes `focus` as an argument because
    /// `SeatHandler::focus_changed` runs before the seat holds it.
    pub fn refresh_inhibitors(&mut self, focus: Option<&WlSurface>) {
        self.key_input.inhibit.focus = focus.map(Resource::downgrade);
        let mut off = false;
        if let Some(mut s) = self.key_input.inhibit.suspended.take() {
            off = !s.turned || self.released(&mut s, focus);
            self.key_input.inhibit.suspended = Some(s);
        }
        let inhibit = &mut self.key_input.inhibit;
        inhibit.off = off;
        (inhibit.grabs).retain(|(g, s, _)| g.is_alive() && s.is_alive());
        let mut taken = Vec::new();
        for i in &inhibit.tracked {
            let want = Some(i.wl_surface()) == focus && !off;
            if want && !i.is_active() {
                log::debug!("shortcuts inhibitor on {:?} active", i.wl_surface());
                i.activate();
                let taker = i.wl_surface().client().map(|c| Taker {
                    client: c.id(),
                    x11: None,
                });
                if let Some(c) = taker
                    && !inhibit.told.contains(&c)
                {
                    inhibit.told.push(c);
                    taken.push(i.wl_surface().clone());
                }
            } else if !want && i.is_active() {
                log::debug!("shortcuts inhibitor on {:?} inactive", i.wl_surface());
                i.inactivate();
            }
        }
        // Shown outside the seat's locks: this runs inside a focus change.
        for surface in taken {
            self.insert_idle_woken(move |state| state.tell_shortcuts_taken(&surface));
        }
    }

    /// Whether `focus`'s program (Reprise for None) is the released program or one it started
    /// ([`State::program_or_child`]), an X11 window's by its own process.
    fn released(&self, s: &mut Suspended, focus: Option<&WlSurface>) -> bool {
        let other = focus.and_then(|f| self.program_of_surface(f));
        let (Some(program), Some(other)) = (&s.program, &other) else {
            return s.program.is_none() && other.is_none();
        };
        if let Some(&(_, kin)) = s.judged.iter().find(|(m, _)| m == other) {
            return kin;
        }
        let kin = self.program_or_child(program, other);
        s.judged.retain(|(m, _)| m.connected(&self.dh));
        s.judged.push((other.clone(), kin));
        kin
    }

    /// Weigh a suspension after the user's key, or a press once it has moved the keyboard: input
    /// into another program's window with the keyboard turns from the released program, and
    /// input into one of its own after that ends the suspension.
    pub fn recheck_suspended_inhibitors(&mut self) {
        let Some(mut s) = self.key_input.inhibit.suspended.take() else {
            return;
        };
        let focus = self.key_input.inhibit.focus();
        let client = focus.as_ref().and_then(|f| f.client()).map(|c| c.id());
        let used = client.is_some()
            && self.turns.last_to() == Some(client.as_ref())
            && !self.desktop_locked();
        let mut ends = false;
        if used {
            let own = self.released(&mut s, focus.as_ref());
            ends = s.turned && own;
            s.turned |= !own && self.turns.mark() != s.at;
        }
        if !ends {
            self.key_input.inhibit.suspended = Some(s);
        }
        self.refresh_inhibitors(focus.as_ref());
    }

    /// The user pressed into a client or Reprise: weighed at the loop turn's end, once the press
    /// has moved the keyboard, so a later fall of the keyboard to that client weighs nothing.
    pub fn pressed_for_inhibitors(&mut self) {
        self.key_input.inhibit.pressed = true;
    }

    /// Weighs this loop turn's press ([`State::recheck_suspended_inhibitors`]).
    pub fn recheck_after_press(&mut self) {
        if std::mem::take(&mut self.key_input.inhibit.pressed) {
            self.recheck_suspended_inhibitors();
        }
    }

    /// The surface a grab on `surface` holds the keyboard by, where it is another: an
    /// override-redirect window of the program in front leaves the keyboard on the focused window.
    fn grab_holder(&self, surface: &WlSurface) -> Option<WlSurface> {
        let w = self.window_for_surface(surface)?;
        let win = (self.win(w)).filter(|x| x.override_redirect && x.wants_focus())?;
        let focused = self.focused_beside(win.id)?;
        Some(self.win(focused)?.wl_surface().clone())
    }

    fn taker_of(&self, surface: &WlSurface) -> Option<Taker> {
        let client = surface.client()?.id();
        let window = self.window_for_surface(surface).and_then(|w| self.win(w));
        Some(window.map_or(
            Taker {
                client: client.clone(),
                x11: None,
            },
            |w| x11_taker(w, client),
        ))
    }

    /// Forgets the told programs that are gone: a connection that closed, an X11 program with no
    /// window left.
    fn prune_told(&mut self) {
        let mut told = std::mem::take(&mut self.key_input.inhibit.told);
        told.retain(|t| {
            let connected = (self.dh.backend_handle())
                .get_client_data(t.client.clone())
                .is_ok();
            connected
                && (t.x11.is_none()
                    || (self.windows.iter()).any(|w| {
                        matches!(w.kind, crate::window::Kind::X11(_))
                            && x11_taker(w, t.client.clone()) == *t
                    }))
        });
        self.key_input.inhibit.told = told;
    }

    /// Run at each loop turn's end: times the X11 grabs holding the keyboard and tells the holder
    /// once due, by the rule in docs/security.md "Keyboard shortcuts".
    pub fn weigh_x11_grabs(&mut self) {
        let inhibit = &mut self.key_input.inhibit;
        (inhibit.grabs).retain(|(g, s, _)| g.is_alive() && s.is_alive());
        let inhibit = &self.key_input.inhibit;
        if inhibit.grabs.is_empty() && inhibit.x11_holding.is_none() {
            return;
        }
        let now = Instant::now();
        let focus = inhibit.focus();
        let holder = (inhibit.grabs.iter())
            .find(|(_, s, _)| grab_holds(std::iter::once(s), focus.as_ref(), inhibit.off));
        let Some((_, surface, taker)) = holder else {
            if let Some(h) = &mut self.key_input.inhibit.x11_holding
                && now - *h.none_since.get_or_insert(now) >= X11_GRAB_TOLD_AFTER
            {
                self.key_input.inhibit.x11_holding = None;
            }
            return;
        };
        let (surface, taker) = (surface.clone(), taker.clone());
        // A break seen only now, with no turn in it to end the holding, still ends it.
        let ended = |h: &X11Holding| (h.none_since).is_some_and(|t| now - t >= X11_GRAB_TOLD_AFTER);
        let since = match &mut self.key_input.inhibit.x11_holding {
            Some(h) if !ended(h) => {
                h.none_since = None;
                h.since
            }
            _ => {
                self.x11_holding_started(now);
                now
            }
        };
        let Some(taker) = taker.filter(|t| !self.key_input.inhibit.told.contains(t)) else {
            return;
        };
        let age = now - since;
        let menu = || (self.windows.iter()).any(|w| self.is_menu_of(w, &taker));
        if age < X11_GRAB_TOLD_AFTER || (age < X11_GRAB_TOLD_CAP && menu()) {
            return;
        }
        self.key_input.inhibit.told.push(taker);
        self.tell_shortcuts_taken(&surface);
    }

    /// X11 grabs started holding the keyboard at `now`: a timer wakes the loop when the wait and
    /// the cap end.
    fn x11_holding_started(&mut self, now: Instant) {
        self.key_input.inhibit.x11_holding = Some(X11Holding {
            since: now,
            none_since: None,
        });
        let cap = now + X11_GRAB_TOLD_CAP;
        let timer = Timer::from_deadline(now + X11_GRAB_TOLD_AFTER);
        let added = (self.handle).insert_source(timer, move |at, _, _| match at < cap {
            true => TimeoutAction::ToInstant(cap),
            false => TimeoutAction::Drop,
        });
        if let Err(e) = added {
            log::warn!("x11 grab timer: {}", e.error);
        }
    }

    fn is_menu_of(&self, w: &crate::window::Window, taker: &Taker) -> bool {
        crate::xwayland::menus::is_open_menu(self, w)
            && (w.wl_surface().client()).is_some_and(|c| x11_taker(w, c.id()) == *taker)
    }

    fn tell_shortcuts_taken(&mut self, surface: &WlSurface) {
        let name = (self.window_for_surface(surface).and_then(|w| self.win(w)))
            .map(|w| [w.title(), w.app_id()])
            .and_then(|names| names.into_iter().find(|n| !n.is_empty()))
            .unwrap_or_else(|| tr!("misc-shortcuts-taken-someone"));
        crate::notifyview::notice(
            self,
            crate::notifyview::Own::Shortcuts,
            &tr!("misc-shortcuts-taken-title", name = name),
            &tr!(
                "misc-shortcuts-taken-body",
                keys = reprisekit::keycap::shown_chord("Super+Shift+Escape")
            ),
        );
    }

    /// Turn off the active inhibitor or X11 grab, and every other, until the user's input goes
    /// into another program's window with the keyboard, and the program's own until input
    /// lands on it after that ([`State::recheck_suspended_inhibitors`]).
    pub fn suspend_inhibitors(&mut self) {
        let at = self.turns.mark();
        let inhibit = &mut self.key_input.inhibit;
        let mut held = None;
        if inhibit.grab_holds() {
            held = inhibit.focus();
            log::info!("xwayland keyboard grab on {held:?} suspended");
        }
        for i in &inhibit.tracked {
            if i.is_active() {
                log::info!("shortcuts inhibitor on {:?} suspended", i.wl_surface());
                held = Some(i.wl_surface().clone());
                i.inactivate();
            }
        }
        if let Some(surface) = held {
            self.suspend_on(&surface, at);
        }
    }

    /// Holds every inhibitor and grab off for `surface`'s program, from the user's input at `at`.
    fn suspend_on(&mut self, surface: &WlSurface, at: crate::activation::Mark) {
        let program = self.program_of_surface(surface);
        let inhibit = &mut self.key_input.inhibit;
        inhibit.off = true;
        inhibit.suspended = Some(Suspended {
            program,
            at,
            judged: Vec::new(),
            turned: false,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::grab_holds;
    use crate::harness::{Harness, TestClient, Toplevel};
    use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
    use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::client::zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1;

    const KEY_ESC: u32 = 1;
    const KEY_A: u32 = 30;
    const KEY_LEFTSHIFT: u32 = 42;
    const KEY_LEFTMETA: u32 = 125;
    const OTHER_PID: i32 = i32::MAX - 400;

    fn press_chord(h: &mut Harness, codes: &[u32]) {
        for &c in codes {
            h.key(c, true);
        }
        for &c in codes.iter().rev() {
            h.key(c, false);
        }
    }

    /// A click near `t`'s top-left corner (`first`), clear of the windows cascaded after it, or
    /// near its bottom-right one, clear of those before it.
    fn click_corner(h: &mut Harness, c: &mut TestClient, t: Toplevel, first: bool) {
        let w = h.state.win(t.id).expect("the window");
        let r = w.geom.client;
        let (x, y) = match first {
            true => (w.x + r.x + 8, w.y + r.y + 8),
            false => (w.x + r.x + r.width - 8, w.y + r.y + r.height - 8),
        };
        h.click(f64::from(x), f64::from(y));
        h.roundtrip(c);
        assert_eq!(h.state.focused, Some(t.id), "the click lands on {t:?}");
    }

    /// Program `a`'s `game`, whose shortcuts Super+Shift+Escape took back, after which the user
    /// typed on into it; and program `b`'s window under it.
    struct Released {
        h: Harness,
        a: TestClient,
        game: Toplevel,
        inhibitor: ZwpKeyboardShortcutsInhibitorV1,
        b: TestClient,
        other: Toplevel,
    }

    fn released() -> Released {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut b = h.connect_as(OTHER_PID);
        let other = h.map_toplevel(&mut b, "test.other", 300, 200);
        let mut a = h.connect();
        let game = h.map_toplevel(&mut a, "test.game", 300, 200);
        click_corner(&mut h, &mut a, game, false);
        let inhibitor = a.inhibit_shortcuts(game);
        h.roundtrip(&mut a);
        assert!(h.state.key_input.inhibit.active(), "the game takes them");
        press_chord(&mut h, &[KEY_LEFTMETA, KEY_LEFTSHIFT, KEY_ESC]);
        assert!(
            !h.state.key_input.inhibit.active(),
            "the chord takes them back"
        );
        press_chord(&mut h, &[KEY_A]);
        Released {
            h,
            a,
            game,
            inhibitor,
            b,
            other,
        }
    }

    #[test]
    fn a_suspended_inhibitor_stays_suspended_on_a_new_window() {
        let mut r = released();
        let second = r.h.map_toplevel(&mut r.a, "test.second", 300, 200);
        assert_eq!(r.h.state.focused, Some(second.id), "its own window");
        let _inhibitor = r.a.inhibit_shortcuts(second);
        r.h.roundtrip(&mut r.a);
        assert!(!r.h.state.key_input.inhibit.active(), "the new window's");
        r.a.destroy(second);
        r.h.roundtrip(&mut r.a);
        assert_eq!(r.h.state.focused, Some(r.game.id), "back to the game");
        assert!(!r.h.state.key_input.inhibit.active(), "the game's again");
    }

    #[test]
    fn a_suspended_inhibitor_stays_suspended_on_another_connection_of_the_program() {
        let mut r = released();
        let mut again = r.h.connect();
        let second = r.h.map_toplevel(&mut again, "test.second", 300, 200);
        assert_eq!(r.h.state.focused, Some(second.id), "its program's window");
        let _inhibitor = again.inhibit_shortcuts(second);
        r.h.roundtrip(&mut again);
        assert!(!r.h.state.key_input.inhibit.active(), "on map");
        press_chord(&mut r.h, &[KEY_A]);
        assert!(!r.h.state.key_input.inhibit.active(), "after a key into it");
        click_corner(&mut r.h, &mut again, second, false);
        assert!(
            !r.h.state.key_input.inhibit.active(),
            "after a press into it"
        );
    }

    #[test]
    fn a_suspended_inhibitor_stays_suspended_after_input_to_the_desktop() {
        let mut r = released();
        r.h.state.pressed_into(None);
        r.inhibitor.destroy();
        let _inhibitor = r.a.inhibit_shortcuts(r.game);
        r.h.roundtrip(&mut r.a);
        assert!(!r.h.state.key_input.inhibit.active(), "the game's new one");
    }

    #[test]
    fn a_suspended_inhibitor_stays_suspended_after_a_prompt_comes_and_goes() {
        let mut r = released();
        r.h.state.pressed_into(None);
        let mut agent = r.h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
        let prompt = r.h.map_toplevel(&mut agent, "reprise.polkit", 300, 150);
        assert_eq!(r.h.state.focused, Some(prompt.id), "the prompt");
        agent.destroy(prompt);
        r.h.roundtrip(&mut agent);
        r.h.roundtrip(&mut r.a);
        assert_eq!(r.h.state.focused, Some(r.game.id), "back to the game");
        assert!(!r.h.state.key_input.inhibit.active(), "the game's again");
    }

    #[test]
    fn an_inhibitor_comes_back_on_the_window_the_keyboard_fell_to_once_the_user_uses_it() {
        let mut r = released();
        let _inhibitor = r.b.inhibit_shortcuts(r.other);
        r.h.roundtrip(&mut r.b);
        r.a.destroy(r.game);
        r.h.roundtrip(&mut r.a);
        assert_eq!(
            r.h.state.focused,
            Some(r.other.id),
            "the keyboard falls back"
        );
        assert!(!r.h.state.key_input.inhibit.active(), "no input since");
        click_corner(&mut r.h, &mut r.b, r.other, true);
        assert!(r.h.state.key_input.inhibit.active());
    }

    #[test]
    fn a_suspended_inhibitor_comes_back_once_the_user_turns_away_and_back() {
        let mut r = released();
        click_corner(&mut r.h, &mut r.b, r.other, true);
        click_corner(&mut r.h, &mut r.a, r.game, false);
        assert!(r.h.state.key_input.inhibit.active());
    }

    #[test]
    fn a_suspended_inhibitor_stays_suspended_after_typing_into_a_prompt_until_the_user_uses_it() {
        let mut r = released();
        let mut agent = r.h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
        let prompt = r.h.map_toplevel(&mut agent, "reprise.polkit", 300, 150);
        assert_eq!(r.h.state.focused, Some(prompt.id), "the prompt");
        press_chord(&mut r.h, &[KEY_A]);
        agent.destroy(prompt);
        r.h.roundtrip(&mut agent);
        r.h.roundtrip(&mut r.a);
        assert_eq!(r.h.state.focused, Some(r.game.id), "back to the game");
        assert!(!r.h.state.key_input.inhibit.active(), "no input since");
        press_chord(&mut r.h, &[KEY_A]);
        assert!(r.h.state.key_input.inhibit.active(), "a key into the game");
    }

    #[test]
    fn a_suspended_inhibitor_stays_suspended_after_typing_into_an_outside_locker() {
        let mut r = released();
        let mut locker = r.h.connect_as(OTHER_PID - 1);
        let (lock, _surface) = r.h.map_lock_surface(&mut locker);
        r.h.run_for(2300);
        r.h.roundtrip(&mut locker);
        assert!(r.h.state.desktop_locked());
        press_chord(&mut r.h, &[KEY_A]);
        r.h.roundtrip(&mut locker);
        lock.unlock_and_destroy();
        r.h.roundtrip(&mut locker);
        r.h.roundtrip(&mut r.a);
        assert!(!r.h.state.desktop_locked());
        assert_eq!(r.h.state.focused, Some(r.game.id), "back to the game");
        press_chord(&mut r.h, &[KEY_A]);
        assert!(
            !r.h.state.key_input.inhibit.active(),
            "a key into the game after the lock"
        );
    }

    #[test]
    fn a_press_on_a_panel_leaves_the_suspension_to_the_window_the_keyboard_falls_to() {
        let mut r = released();
        let _inhibitor = r.b.inhibit_shortcuts(r.other);
        r.h.roundtrip(&mut r.b);
        let _panel = r.h.map_panel(&mut r.b);
        r.h.click(100.0, 15.0);
        r.h.roundtrip(&mut r.b);
        assert_eq!(
            r.h.state.focused,
            Some(r.game.id),
            "the panel takes no keys"
        );
        r.a.destroy(r.game);
        r.h.roundtrip(&mut r.a);
        assert_eq!(r.h.state.focused, Some(r.other.id), "the keyboard falls");
        assert!(
            !r.h.state.key_input.inhibit.active(),
            "no input while it had the keyboard"
        );
        click_corner(&mut r.h, &mut r.b, r.other, true);
        assert!(r.h.state.key_input.inhibit.active());
    }

    /// A process killed and reaped when the test ends, also on a panic.
    struct Started(std::process::Child);

    impl Drop for Started {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn surface(h: &Harness, w: crate::window::WindowId) -> WlSurface {
        h.state.win(w).expect("the window").wl_surface().clone()
    }

    /// Whether Super+Shift+Escape on `held` counts `focus`'s program as the released one.
    fn counts_as_released(h: &mut Harness, held: &WlSurface, focus: &WlSurface) -> bool {
        let at = h.state.turns.mark();
        h.state.suspend_on(held, at);
        let inhibit = &mut h.state.key_input.inhibit;
        let mut s = inhibit.suspended.take().expect("a suspension");
        h.state.released(&mut s, Some(focus))
    }

    #[test]
    fn a_process_an_x11_program_started_counts_as_that_program() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let game = h.map_x11(&x, "test.game", 300, 200);
        let game = surface(&h, game);
        let started = Started(
            std::process::Command::new("sleep")
                .arg("60")
                .spawn()
                .expect("sleep"),
        );
        let mut c = h.connect_as(i32::try_from(started.0.id()).expect("a pid"));
        let helper = h.map_toplevel(&mut c, "test.helper", 300, 200);
        let helper = surface(&h, helper.id);
        assert!(
            counts_as_released(&mut h, &game, &helper),
            "the helper the X11 game started"
        );
    }

    #[test]
    fn an_x11_program_the_released_program_started_counts_as_that_program() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let Some(x) = h.connect_x11() else {
            return;
        };
        // The X11 window is this test process's, a child of the program's process.
        let parent = i32::try_from(std::os::unix::process::parent_id()).expect("a pid");
        let mut a = h.connect_as(parent);
        let game = h.map_toplevel(&mut a, "test.game", 300, 200);
        let game = surface(&h, game.id);
        let helper = h.map_x11(&x, "test.helper", 300, 200);
        let helper = surface(&h, helper);
        assert!(
            counts_as_released(&mut h, &game, &helper),
            "the X11 helper the game started"
        );
    }

    /// An X11 program's window with the keyboard, and the X window it grabs the keyboard on.
    fn x11_window_with_keyboard(h: &mut Harness) -> Option<(crate::harness::x11::X11Client, u32)> {
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11()?;
        let w = h.map_x11(&x, "test.paint", 300, 200);
        let held = surface(h, w);
        h.until("the keyboard on the X11 window", |s| {
            s.key_input.inhibit.focus().as_ref() == Some(&held)
        });
        let xid = (h.state.win(w))
            .and_then(|w| w.x11())
            .map(|s| s.window_id());
        Some((x, xid.expect("an X window")))
    }

    fn grab_x11_keyboard(h: &mut Harness, x: &crate::harness::x11::X11Client, xid: u32) {
        use x11rb::protocol::xproto::{ConnectionExt, GrabMode, GrabStatus};
        let status = crate::harness::x11::x_once(h, x, |c| {
            let mode = GrabMode::ASYNC;
            let cookie = c.grab_keyboard(false, xid, x11rb::CURRENT_TIME, mode, mode);
            cookie
                .expect("grab_keyboard")
                .reply()
                .expect("the grab's answer")
                .status
        });
        assert_eq!(status, GrabStatus::SUCCESS, "the X server grants the grab");
        h.until("Xwayland passes the grab on", |s| {
            s.key_input.inhibit.grab_holds()
        });
    }

    fn ungrab_x11_keyboard(h: &mut Harness, x: &crate::harness::x11::X11Client) {
        use x11rb::{connection::Connection, protocol::xproto::ConnectionExt};
        x.conn()
            .ungrab_keyboard(x11rb::CURRENT_TIME)
            .expect("ungrab_keyboard");
        x.conn().flush().expect("X flush");
        h.until("Xwayland ends the grab", |s| {
            !s.key_input.inhibit.grab_holds()
        });
    }

    const WAIT_MS: u64 = super::X11_GRAB_TOLD_AFTER.as_millis() as u64;
    const CAP_MS: u64 = super::X11_GRAB_TOLD_CAP.as_millis() as u64;
    const POPUP_MENU: Option<&str> = Some("_NET_WM_WINDOW_TYPE_POPUP_MENU");

    fn balloon_up(h: &Harness) -> bool {
        crate::notifyview::balloon_up(&h.state)
    }

    /// A program maps a 1x1 override-redirect window of `kind`, not a menu, and grabs the keyboard
    /// on it (`grab_on_it`) or its main window.
    fn a_grab_beside_a_non_menu_shows_the_balloon(kind: Option<&str>, grab_on_it: bool) {
        let mut h = Harness::new();
        let Some((x, xid)) = x11_window_with_keyboard(&mut h) else {
            return;
        };
        let or = h.map_x11_override(&x, 1, 1, kind);
        let or_xid = (h.state.win(or))
            .and_then(|w| w.x11())
            .map(|s| s.window_id());
        let grabbed = if grab_on_it {
            or_xid.expect("an X window")
        } else {
            xid
        };
        grab_x11_keyboard(&mut h, &x, grabbed);
        h.run_for(WAIT_MS / 2);
        assert!(!balloon_up(&h), "no balloon within the wait");
        h.run_for(WAIT_MS / 2 + 100);
        assert!(balloon_up(&h), "the balloon after it");
    }

    #[test]
    fn an_x11_grab_with_a_tooltip_shown_shows_the_balloon() {
        a_grab_beside_a_non_menu_shows_the_balloon(Some("_NET_WM_WINDOW_TYPE_TOOLTIP"), false);
    }

    #[test]
    fn an_x11_grab_on_an_untyped_override_redirect_window_shows_the_balloon() {
        a_grab_beside_a_non_menu_shows_the_balloon(None, true);
    }

    #[test]
    fn an_x11_grab_renewed_every_second_shows_the_balloon_after_the_wait() {
        let mut h = Harness::new();
        let Some((x, xid)) = x11_window_with_keyboard(&mut h) else {
            return;
        };
        grab_x11_keyboard(&mut h, &x, xid);
        h.run_for(WAIT_MS / 2);
        ungrab_x11_keyboard(&mut h, &x);
        grab_x11_keyboard(&mut h, &x, xid);
        assert!(!balloon_up(&h), "no balloon within the wait");
        h.run_for(WAIT_MS / 2);
        ungrab_x11_keyboard(&mut h, &x);
        grab_x11_keyboard(&mut h, &x, xid);
        h.run_for(200);
        assert!(balloon_up(&h), "the balloon 2 s after the first grab");
    }

    #[test]
    fn x11_grabs_handed_from_program_to_program_show_the_balloon_after_the_wait() {
        let mut h = Harness::new();
        let Some((x, _)) = x11_window_with_keyboard(&mut h) else {
            return;
        };
        let mut before = None;
        for pid in [OTHER_PID, OTHER_PID + 1, OTHER_PID + 2] {
            let w = h.map_x11_override(&x, 1, 1, None);
            let win = h.state.win_mut(w).expect("the window");
            (win.x11_pid, win.x11_pidfd) = (Some(pid), None);
            let xid = win.x11().map(|s| s.window_id()).expect("an X window");
            h.state.focus_window(w);
            grab_x11_keyboard(&mut h, &x, xid);
            if let Some(gone) = before.replace(w) {
                h.hide_x11(&x, gone);
            }
            if pid != OTHER_PID + 2 {
                assert!(!balloon_up(&h), "no balloon within the wait");
                h.run_for(WAIT_MS / 2 - 100);
            }
        }
        h.run_for(400);
        assert!(balloon_up(&h), "the balloon 2 s after the first grab");
    }

    #[test]
    fn an_x11_menus_grab_ended_while_the_menu_shows_shows_no_balloon() {
        let mut h = Harness::new();
        let Some((x, xid)) = x11_window_with_keyboard(&mut h) else {
            return;
        };
        let menu = h.map_x11_override(&x, 120, 160, POPUP_MENU);
        grab_x11_keyboard(&mut h, &x, xid);
        h.run_for(2 * WAIT_MS);
        ungrab_x11_keyboard(&mut h, &x);
        h.hide_x11(&x, menu);
        h.run_for(2 * WAIT_MS);
        assert!(!balloon_up(&h));
    }

    #[test]
    fn an_x11_grab_shows_its_balloon_once_the_programs_menu_closes() {
        let mut h = Harness::new();
        let Some((x, xid)) = x11_window_with_keyboard(&mut h) else {
            return;
        };
        let menu = h.map_x11_override(&x, 120, 160, POPUP_MENU);
        grab_x11_keyboard(&mut h, &x, xid);
        h.run_for(2 * WAIT_MS);
        assert!(!balloon_up(&h), "no balloon while the menu shows");
        h.hide_x11(&x, menu);
        h.run_for(1);
        assert!(balloon_up(&h), "the balloon as it closed");
    }

    #[test]
    fn an_x11_menus_grab_after_a_break_starts_a_new_wait() {
        let mut h = Harness::new();
        let Some((x, xid)) = x11_window_with_keyboard(&mut h) else {
            return;
        };
        h.map_x11_override(&x, 120, 160, POPUP_MENU);
        grab_x11_keyboard(&mut h, &x, xid);
        let now = std::time::Instant::now();
        h.state.key_input.inhibit.x11_holding = Some(super::X11Holding {
            since: now - super::X11_GRAB_TOLD_CAP - std::time::Duration::from_secs(30),
            none_since: Some(now - super::X11_GRAB_TOLD_AFTER),
        });
        h.run_for(1);
        assert!(!balloon_up(&h), "no balloon while the menu shows");
    }

    #[test]
    fn an_x11_grab_held_past_the_cap_shows_the_balloon_with_a_menu_open() {
        let mut h = Harness::new();
        let Some((x, xid)) = x11_window_with_keyboard(&mut h) else {
            return;
        };
        h.map_x11_override(&x, 120, 160, POPUP_MENU);
        grab_x11_keyboard(&mut h, &x, xid);
        h.run_for(CAP_MS - 1000);
        assert!(!balloon_up(&h), "no balloon before the cap");
        h.run_for(1100);
        assert!(balloon_up(&h), "the balloon at it");
    }

    #[test]
    fn a_grab_holds_only_its_focused_surface_and_none_while_suspended() {
        let grabbed = [1, 2];
        let suspended = true;
        assert!(grab_holds(grabbed.iter(), Some(&1), !suspended));
        assert!(
            !grab_holds(grabbed.iter(), Some(&3), !suspended),
            "focus on another surface"
        );
        assert!(!grab_holds(grabbed.iter(), None, !suspended), "no focus");
        assert!(
            !grab_holds(grabbed.iter(), Some(&1), suspended),
            "suspended"
        );
        assert!(
            !grab_holds(grabbed.iter(), Some(&2), suspended),
            "another grabbed surface while suspended"
        );
        assert!(!grab_holds([].iter(), Some(&1), !suspended), "no grab");
    }
}
