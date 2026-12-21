//! ext-session-lock-v1: an external locker (swaylock, hyprlock, gtklock)
//! draws the lock screen in place of the built-in screen.
//!
//! The lock stays Reprise's: a locker's lock engages the same `lockview`
//! lock as the screen, with its covers and refused focus, and the locker's
//! surfaces go on top of the covers with the keyboard and pointer. A
//! locker that crashes leaves the session locked, as the protocol asks, and
//! the screen comes back; so does one that destroys its lock before
//! `locked`. A lock the compositor ends itself
//! (`loginctl unlock-session`, a password typed into the screen) sends the
//! locker `finished`.
//!
//! `locked` goes out once every output showing the layout has presented a
//! frame with the cover, or after `LOCKED_WAIT_MS`.
//!
//! A second locker is refused while one holds the lock. A locker may take
//! over a lock that has none (the screen's or a crashed locker's) and
//! unlock it; any client that can bind the global can already run
//! `loginctl unlock-session`.
//!
//! `[power] locker` names a locker for Reprise's own lock to start: the lock
//! engages at once with a bare cover, and the screen shows only if no locker
//! has taken over within `LOCKER_WAIT_MS`.

use std::time::Duration;

use smithay::{
    backend::{input::InputTime, renderer::utils::with_renderer_surface_state},
    output::Output,
    reexports::{
        calloop::{
            RegistrationToken,
            timer::{TimeoutAction, Timer},
        },
        wayland_protocols::ext::session_lock::v1::server::ext_session_lock_v1::ExtSessionLockV1,
        wayland_server::{
            DisplayHandle, Resource,
            protocol::{wl_output::WlOutput, wl_surface::WlSurface},
        },
    },
    utils::{Logical, Point, SERIAL_COUNTER},
    wayland::{
        compositor::add_destruction_hook,
        session_lock::{LockSurface, SessionLockHandler, SessionLockManagerState, SessionLocker},
    },
};

use reprisescene::{SurfaceId, TreeId};

use crate::compositor::State;

/// How long a locker waits for `locked` when an output never presents the
/// cover (a hung display, say). The same bound a sleep waits for it.
const LOCKED_WAIT_MS: u64 = 2000;

/// How long the lock waits for the configured locker before the screen shows.
const LOCKER_WAIT_MS: u64 = 5000;

/// The global and the two timers, kept in `State::lock`.
pub struct SessionLock {
    pub manager: SessionLockManagerState,
    /// Sends `locked` when an output is slow to present the cover.
    locked_timer: Option<RegistrationToken>,
    /// Shows the screen when the configured locker is slow to lock.
    locker_timer: Option<RegistrationToken>,
}

impl SessionLock {
    pub fn new(dh: &DisplayHandle) -> SessionLock {
        SessionLock {
            manager: SessionLockManagerState::new::<State, _>(
                dh,
                crate::sandbox::filter("ext_session_lock_manager_v1"),
            ),
            locked_timer: None,
            locker_timer: None,
        }
    }
}

pub struct ClientLock {
    lock: ExtSessionLockV1,
    /// The confirmation `locked` goes out through; None once it went.
    locker: Option<SessionLocker>,
    /// Holds every lock surface's node, above the covers.
    tree: TreeId,
    surfaces: Vec<LockSurfaceNode>,
    /// The outputs yet to present the cover; `None` once `locked` is sent.
    wait: Option<CoverWait<Output>>,
}

/// One of the locker's surfaces, one per output.
struct LockSurfaceNode {
    surface: LockSurface,
    output: Output,
    node: SurfaceId,
    /// The size last configured, (0, 0) before the first.
    sent: (u32, u32),
    mapped: bool,
}

/// The outputs that have yet to show the lock cover (for `locked`, and for
/// a sleep in `power`). A frame queued after the cover went up marks its
/// output; that frame's vblank, or a frame with nothing new to draw, ends
/// its wait.
pub(crate) struct CoverWait<K> {
    waiting: Vec<(K, bool)>,
}

impl<K: PartialEq> CoverWait<K> {
    pub(crate) fn new(outputs: Vec<K>) -> Self {
        CoverWait {
            waiting: outputs.into_iter().map(|o| (o, false)).collect(),
        }
    }

    /// Wait for `output` too, unless already waiting for it.
    pub(crate) fn add(&mut self, output: K) {
        if !self.waiting.iter().any(|(o, _)| *o == output) {
            self.waiting.push((output, false));
        }
    }

    pub(crate) fn queued(&mut self, output: &K) {
        for (o, q) in &mut self.waiting {
            if o == output {
                *q = true;
            }
        }
    }

    /// `output` presented a frame: the cover is on screen if one with it was queued.
    pub(crate) fn presented(&mut self, output: &K) {
        self.waiting.retain(|(o, q)| !(o == output && *q));
    }

    /// `output` rendered nothing new (or went away): it already shows the cover.
    pub(crate) fn forget(&mut self, output: &K) {
        self.waiting.retain(|(o, _)| o != output);
    }

    pub(crate) fn retain(&mut self, keep: impl Fn(&K) -> bool) {
        self.waiting.retain(|(o, _)| keep(o));
    }

    pub(crate) fn done(&self) -> bool {
        self.waiting.is_empty()
    }
}

/// Start `[power] locker`, if set, for a lock that just engaged, holding
/// the screen back while it starts. Returns whether it started.
pub fn start_locker(state: &mut State) -> bool {
    let cmd = state.config.power.locker.trim().to_string();
    if cmd.is_empty() || !state.console_locked() {
        return false;
    }
    let bare = crate::spawn::Launch::bare(state.turns.at_act());
    if !crate::spawn::spawn(&cmd, &state.env, Some(&bare)) {
        return false;
    }
    if let Some(l) = state.lock.console.as_mut() {
        l.awaiting = true;
    }
    stop_timer(state, Which::Locker);
    let token = state.handle.insert_source(
        Timer::from_duration(Duration::from_millis(LOCKER_WAIT_MS)),
        |_, _, state| {
            state.lock.session.locker_timer = None;
            locker_timed_out(state);
            TimeoutAction::Drop
        },
    );
    state.lock.session.locker_timer = token.ok();
    crate::lockview::redraw(state);
    true
}

#[derive(Clone, Copy)]
enum Which {
    Locked,
    Locker,
}

fn stop_timer(state: &mut State, which: Which) {
    let s = &mut state.lock.session;
    let t = match which {
        Which::Locked => s.locked_timer.take(),
        Which::Locker => s.locker_timer.take(),
    };
    if let Some(t) = t {
        state.handle.remove(t);
    }
}

pub fn stop_timers(state: &mut State) {
    stop_timer(state, Which::Locked);
    stop_timer(state, Which::Locker);
}

fn locker_timed_out(state: &mut State) {
    let Some(l) = state.lock.console.as_mut() else {
        return;
    };
    if !l.awaiting {
        return;
    }
    l.awaiting = false;
    let cmd = &state.config.power.locker;
    log::warn!("session lock: {cmd:?} did not lock in time; showing the lock screen");
    crate::lockview::start_screen_finger(state);
    crate::lockview::redraw(state);
}

fn client(state: &mut State) -> Option<&mut ClientLock> {
    state.lock.console.as_mut()?.client.as_mut()
}

/// Whether a locker's lock was confirmed with `locked`.
#[cfg(test)]
pub fn confirmed(state: &mut State) -> bool {
    client(state).is_some_and(|c| c.wait.is_none())
}

pub fn holds_input(state: &State) -> bool {
    state
        .lock
        .console
        .as_ref()
        .is_some_and(|l| l.client.is_some())
}

pub fn is_lock_surface(state: &State, surface: &WlSurface) -> bool {
    state
        .lock
        .console
        .as_ref()
        .and_then(|l| l.client.as_ref())
        .is_some_and(|c| c.surfaces.iter().any(|s| s.surface.wl_surface() == surface))
}

/// The outputs a locker's `locked` waits on: the Console ones in the layout whose frames are not
/// held back.
pub(crate) fn cover_outputs(state: &State) -> Vec<Output> {
    (state.scene.outputs().iter())
        .filter(|o| crate::console::side_of(o) == crate::console::Side::Console)
        .filter(|o| state.layout_box(Some(o)).width > 0 && !crate::backend::stalled(state, o))
        .cloned()
        .collect()
}

impl SessionLockHandler for State {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.lock.session.manager
    }

    fn lock(&mut self, confirmation: SessionLocker) {
        // A locker whose lock went away without unlocking leaves the
        // session locked; this lock may take over.
        check_alive(self);
        if holds_input(self) {
            log::warn!("session lock: refused a second locker while one holds the lock");
            // Dropped unconfirmed: the locker hears `finished`.
            return;
        }
        crate::lockview::engage(self);
        if !self.console_locked() {
            return;
        }
        crate::console::stop(
            self,
            crate::inputproto::proto::reprise_lock_screen_v1::Reason::Replaced,
        );
        let tree = self.scene.tree_create(self.layers.lock);
        let outputs = cover_outputs(self);
        let c = ClientLock {
            lock: confirmation.ext_session_lock().clone(),
            locker: Some(confirmation),
            tree,
            surfaces: Vec::new(),
            wait: Some(CoverWait::new(outputs)),
        };
        if let Some(l) = self.lock.console.as_mut() {
            // Whatever was typed into the screen goes, a check in flight
            // ends with its child, and the reader is the locker's.
            l.pending = None;
            l.finger = None;
            crate::lockview::reset(l);
            l.awaiting = false;
            l.client = Some(c);
        }
        stop_timer(self, Which::Locker);
        crate::lockview::redraw(self);
        log::info!("session lock: a locker holds the lock");
        if client(self).is_some_and(|c| c.wait.as_ref().is_some_and(CoverWait::done)) {
            send_locked(self);
        } else {
            let token = self.handle.insert_source(
                Timer::from_duration(Duration::from_millis(LOCKED_WAIT_MS)),
                |_, _, state| {
                    state.lock.session.locked_timer = None;
                    if client(state).is_some_and(|c| c.wait.is_some()) {
                        log::warn!("session lock: an output did not present the cover in time");
                        send_locked(state);
                    }
                    TimeoutAction::Drop
                },
            );
            self.lock.session.locked_timer = token.ok();
            self.redraw_all();
        }
    }

    fn unlock(&mut self) {
        // Smithay stays locked by the last locker it confirmed, even once finished, so only a
        // confirmed lock is the caller's.
        let Some(c) =
            (self.lock.console.as_mut()).and_then(|l| l.client.take_if(|c| c.locker.is_none()))
        else {
            log::warn!("session lock: ignored an unlock from a locker that holds no lock");
            return;
        };
        release(self, c, false);
        log::info!("session lock: the locker unlocked");
        crate::lockview::unlock(self);
    }

    // Smithay's docs suggest unlocking here; the session stays locked, as for a locker that died.
    fn lock_destroyed(&mut self, lock: &ExtSessionLockV1) {
        if client(self).is_some_and(|c| c.lock == *lock) {
            screen_back(self, "the locker gave up its lock before it was locked");
        }
    }

    fn new_surface(&mut self, surface: LockSurface, output: WlOutput) {
        let Some(output) = Output::from_resource(&output) else {
            return;
        };
        let Some(c) = client(self) else {
            return;
        };
        if surface.ext_session_lock() != &c.lock {
            return;
        }
        let tree = c.tree;
        let wl = surface.wl_surface().clone();
        let node = self.scene.surface_create(tree, wl.clone());
        add_destruction_hook::<State, _>(&wl, |state, _| {
            // After this dispatch, by when a crashed locker's lock is gone
            // too and `check_alive` sees it.
            state.handle.insert_idle(|state| {
                forget_dead_surfaces(state);
                check_alive(state);
            });
        });
        if let Some(c) = client(self) {
            c.surfaces.push(LockSurfaceNode {
                surface,
                output,
                node,
                sent: (0, 0),
                mapped: false,
            });
        }
        fit_all(self, false);
    }
}

fn send_locked(state: &mut State) {
    let Some(c) = client(state) else {
        return;
    };
    if c.wait.take().is_none() {
        return;
    }
    if let Some(locker) = c.locker.take() {
        locker.lock();
    }
    stop_timer(state, Which::Locked);
    log::info!("session lock: locked");
}

/// `output` rendered: a queued frame (`drawn`) counts toward `locked` once
/// presented; an `empty` frame shows the cover already.
pub fn rendered(state: &mut State, output: &Output, drawn: bool, empty: bool) {
    let Some(wait) = client(state).and_then(|c| c.wait.as_mut()) else {
        return;
    };
    if drawn {
        wait.queued(output);
    } else if empty {
        wait.forget(output);
    }
    if wait.done() {
        send_locked(state);
    }
}

pub fn presented(state: &mut State, output: &Output) {
    let Some(wait) = client(state).and_then(|c| c.wait.as_mut()) else {
        return;
    };
    wait.presented(output);
    if wait.done() {
        send_locked(state);
    }
}

/// `output`'s commit stalled (`backend::stalled`): `locked` stops waiting for its cover.
pub fn stalled(state: &mut State, output: &Output) {
    let Some(wait) = client(state).and_then(|c| c.wait.as_mut()) else {
        return;
    };
    wait.forget(output);
    if wait.done() {
        send_locked(state);
    }
}

/// Place each lock surface on its output and configure it to the output's
/// size (sent at once with `send`). An output outside the layout still gets
/// a size, or the locker waits for it forever, but shows nothing.
fn fit_all(state: &mut State, send: bool) {
    let outputs: Vec<(Output, crate::raster::Rect)> = state
        .scene
        .outputs()
        .iter()
        .map(|o| (o.clone(), state.layout_box(Some(o))))
        .collect();
    let State { lock, scene, .. } = state;
    let Some(c) = lock.console.as_mut().and_then(|l| l.client.as_mut()) else {
        return;
    };
    for s in &mut c.surfaces {
        let b = outputs
            .iter()
            .find(|(o, _)| *o == s.output)
            .map(|(_, b)| *b)
            .unwrap_or_default();
        let (w, h) = if b.width > 0 {
            (b.width, b.height)
        } else {
            s.output
                .current_mode()
                .map_or((1, 1), |m| (m.size.w, m.size.h))
        };
        scene.set_position(s.node, b.x, b.y);
        scene.set_enabled(s.node, b.width > 0);
        let size = (w.max(1) as u32, h.max(1) as u32);
        if s.sent != size {
            s.sent = size;
            s.surface.with_pending_state(|p| p.size = Some(size.into()));
            if send {
                s.surface.send_configure();
            }
        }
    }
}

/// Refit every lock surface after a layout change, keep them above the
/// covers, and stop waiting on outputs that left.
pub fn refit(state: &mut State) {
    let outputs: Vec<Output> = state.scene.outputs().to_vec();
    if let Some(wait) = client(state).and_then(|c| c.wait.as_mut()) {
        let gone: Vec<Output> = wait
            .waiting
            .iter()
            .map(|(o, _)| o.clone())
            .filter(|o| !outputs.contains(o))
            .collect();
        for o in &gone {
            wait.forget(o);
        }
        if wait.done() {
            send_locked(state);
        }
    }
    fit_all(state, true);
    raise(state);
}

pub fn raise(state: &mut State) {
    if let Some(tree) = client(state).map(|c| c.tree) {
        state.scene.raise_to_top(tree);
    }
}

/// A commit on any surface: a lock surface's first buffer maps it and
/// takes the keyboard unless another lock surface has it.
pub fn commit(state: &mut State, surface: &WlSurface) {
    let has_buffer =
        with_renderer_surface_state(surface, |s| s.buffer().is_some()).unwrap_or(false);
    let Some(s) = client(state).and_then(|c| {
        c.surfaces
            .iter_mut()
            .find(|s| s.surface.wl_surface() == surface)
    }) else {
        return;
    };
    let newly = has_buffer && !s.mapped;
    s.mapped = has_buffer;
    if !newly {
        return;
    }
    let focused = state.seat.get_keyboard().and_then(|k| k.current_focus());
    if !focused.is_some_and(|f| is_lock_surface(state, &f)) {
        state.enter_keyboard(Some(surface.clone()));
    }
    let p = state.pointer_location();
    motion(state, p, InputTime::now());
}

fn forget_dead_surfaces(state: &mut State) {
    let State { lock, scene, .. } = state;
    let Some(c) = lock.console.as_mut().and_then(|l| l.client.as_mut()) else {
        return;
    };
    let mut uncovered = Vec::new();
    c.surfaces.retain(|s| {
        let alive = s.surface.alive();
        if !alive {
            uncovered.push(s.output.clone());
            scene.destroy(s.node);
        }
        alive
    });
    crate::backend::schedule_on(state, &uncovered, crate::backend::Ask::Scene);
    ensure_keyboard(state);
}

/// A locker whose lock went away without unlocking died: the session stays
/// locked and the screen comes back.
pub fn check_alive(state: &mut State) {
    let dead = state
        .lock
        .console
        .as_ref()
        .and_then(|l| l.client.as_ref())
        .is_some_and(|c| !c.lock.is_alive());
    if dead {
        screen_back(state, "the locker went away without unlocking");
    }
}

/// Drop the locker's hold and show the lock screen; the session stays locked.
fn screen_back(state: &mut State, why: &str) {
    if let Some(c) = state.lock.console.as_mut().and_then(|l| l.client.take()) {
        release(state, c, false);
    }
    state.enter_keyboard(None);
    // A button still down is let go here, while no window can hear it: its own release may come
    // after an unlock, over a window that never saw the press.
    state.release_all_buttons(InputTime::now());
    // A held button's click grab would keep the pointer on the surface the locker left behind.
    // Ending it puts the pointer back on that surface, so the focus is cleared after.
    if let Some(p) = state.seat.get_pointer() {
        p.unset_grab(state, SERIAL_COUNTER.next_serial(), InputTime::now());
    }
    let p = state.pointer_location();
    state.pointer_motion(None, p, InputTime::now());
    state.set_cursor("default");
    log::warn!("session lock: {why}; showing the lock screen");
    crate::lockview::start_screen_finger(state);
    crate::lockview::redraw(state);
}

/// Let go of a locker: take its surfaces off the screen. `finish` sends it
/// `finished`, for a lock the compositor ends.
pub fn release(state: &mut State, mut c: ClientLock, finish: bool) {
    state.scene.destroy(c.tree);
    if finish {
        match c.locker.take() {
            Some(locker) => drop(locker),
            None if c.lock.is_alive() => c.lock.finished(),
            None => {}
        }
    }
    stop_timer(state, Which::Locked);
}

fn ensure_keyboard(state: &mut State) {
    let focused = state.seat.get_keyboard().and_then(|k| k.current_focus());
    if focused.is_some_and(|f| is_lock_surface(state, &f)) {
        return;
    }
    let p = state.pointer_location();
    let here = state.output_at(p.x, p.y);
    let Some(c) = client(state) else {
        return;
    };
    let mapped = || c.surfaces.iter().filter(|s| s.mapped);
    let target = mapped()
        .find(|s| Some(&s.output) == here.as_ref())
        .or_else(|| mapped().next())
        .map(|s| s.surface.wl_surface().clone());
    if target.is_some() {
        state.enter_keyboard(target);
    }
}

/// Point the seat at the lock surface under the cursor. Returns false when
/// no locker holds the lock.
pub fn motion(state: &mut State, pos: Point<f64, Logical>, time: InputTime) -> bool {
    let Some(tree) = client(state).map(|c| c.tree) else {
        return false;
    };
    let hit = state
        .scene
        .node_at(tree, pos)
        .and_then(|h| h.surface.map(|s| (s, h.origin)));
    if hit.is_none() {
        state.set_cursor("default");
    }
    state.pointer_motion(hit, pos, time);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use wayland_protocols::ext::session_lock::v1::client::ext_session_lock_v1::ExtSessionLockV1 as ClientSideLock;

    #[test]
    fn locked_waits_for_a_frame_queued_after_the_cover() {
        let mut w = CoverWait::new(vec!["DP-1", "HDMI-A-1"]);
        w.presented(&"DP-1");
        assert!(!w.done());
        w.queued(&"DP-1");
        w.presented(&"DP-1");
        assert!(!w.done(), "HDMI-A-1 has yet to present");
        w.queued(&"HDMI-A-1");
        w.presented(&"HDMI-A-1");
        assert!(w.done());
    }

    #[test]
    fn an_empty_frame_or_a_gone_output_stops_the_wait() {
        let mut w = CoverWait::new(vec!["DP-1", "DP-2"]);
        w.forget(&"DP-1");
        assert!(!w.done());
        w.forget(&"DP-2");
        assert!(w.done());
        assert!(CoverWait::<&str>::new(Vec::new()).done());
    }

    #[test]
    fn a_destroyed_lock_surface_asks_its_output_for_a_frame() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 1024, 768);
        let mut c = h.connect();
        let (_lock, surface) = h.map_lock_surface(&mut c);
        assert!(client(&mut h.state).is_some_and(|c| c.surfaces.iter().any(|s| s.mapped)));
        crate::backend::take_asks();
        surface.destroy();
        h.roundtrip(&mut c);
        assert!(client(&mut h.state).is_some_and(|c| c.surfaces.is_empty()));
        let asked = crate::backend::take_asks();
        let scene: Vec<&str> = (asked.iter())
            .filter(|(_, a)| *a == crate::backend::Ask::Scene)
            .map(|(o, _)| o.as_str())
            .collect();
        assert_eq!(scene, ["TEST-1"], "{asked:?}");
    }

    #[test]
    fn the_locker_holding_the_lock_unlocks_it() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let (lock, _surface) = h.map_lock_surface(&mut c);
        h.run_for(2300);
        h.roundtrip(&mut c);
        assert!(h.state.console_locked());
        lock.unlock_and_destroy();
        h.roundtrip(&mut c);
        assert!(!h.state.console_locked());
    }

    #[test]
    fn a_locker_destroying_its_lock_before_locked_leaves_the_screen_locked() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let (lock, surface) = h.map_lock_surface(&mut c);
        assert!(!confirmed(&mut h.state), "the lock waits for its covers");
        assert!(
            keyboard_focus(&h).is_some(),
            "the locker holds the keyboard"
        );
        lock.destroy();
        h.roundtrip(&mut c);
        assert!(h.state.console_locked(), "the session stays locked");
        assert!(!holds_input(&h.state), "the live lock surface is let go");
        let l = h.state.lock.console.as_ref().expect("console lock");
        assert!(l.screen_shown(), "the lock screen is back");
        assert_eq!(keyboard_focus(&h), None, "no client keeps the keyboard");
        surface.commit();
        h.roundtrip(&mut c);
        assert_eq!(
            keyboard_focus(&h),
            None,
            "a commit on the surface left behind takes no keyboard"
        );
    }

    fn keyboard_focus(h: &crate::harness::Harness) -> Option<WlSurface> {
        h.state.seat.get_keyboard().unwrap().current_focus()
    }

    fn pointer_surface(h: &crate::harness::Harness) -> Option<WlSurface> {
        let focus = h.state.seat.get_pointer().unwrap().current_focus();
        focus.and_then(|f| f.surface().cloned())
    }

    /// A button held on the lock surface over a window.
    struct Held {
        h: crate::harness::Harness,
        window: crate::harness::TestClient,
        locker: crate::harness::TestClient,
        lock: ClientSideLock,
        at: (f64, f64),
    }

    fn a_button_held_over_a_window() -> Held {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut window = h.connect();
        let t = h.map_toplevel(&mut window, "test.app", 300, 200);
        let w = h.state.win(t.id).expect("the window");
        let r = w.geom.client;
        let (x, y) = (f64::from(w.x + r.x + 50), f64::from(w.y + r.y + 50));
        h.pointer_to(x, y);
        h.roundtrip(&mut window);
        assert!(pointer_surface(&h).is_some(), "the window has the pointer");

        let mut locker = h.connect();
        let (lock, _surface) = h.map_lock_surface(&mut locker);
        h.pointer_to(x + 1.0, y);
        h.button(crate::harness::LEFT, true);
        assert!(
            pointer_surface(&h).is_some_and(|s| is_lock_surface(&h.state, &s)),
            "the press lands on the lock surface"
        );
        h.roundtrip(&mut window);
        window.side.buttons.clear();
        Held {
            h,
            window,
            locker,
            lock,
            at: (x, y),
        }
    }

    /// `go` ends the locker's hold (giving back a locker that lives on) with a button down on its
    /// surface, and the button comes up.
    fn a_held_button_ends_with_the_locker(
        go: impl FnOnce(
            &mut crate::harness::Harness,
            crate::harness::TestClient,
            ClientSideLock,
        ) -> Option<crate::harness::TestClient>,
    ) {
        let Held {
            mut h,
            window: mut c,
            locker,
            lock,
            at: (x, y),
        } = a_button_held_over_a_window();
        let _alive = go(&mut h, locker, lock);

        let nothing_behind = |h: &crate::harness::Harness, when: &str| {
            assert!(h.state.console_locked(), "{when}: the session stays locked");
            assert!(!holds_input(&h.state), "{when}: the locker is let go");
            assert_eq!(
                pointer_surface(h),
                None,
                "{when}: no client has the pointer"
            );
            assert_eq!(
                keyboard_focus(h),
                None,
                "{when}: no client has the keyboard"
            );
        };
        nothing_behind(&h, "with the button down");
        let grabbed = h.state.seat.get_pointer().unwrap().is_grabbed();
        assert!(!grabbed, "the click grab ends with the locker");
        h.pointer_to(x + 10.0, y);
        nothing_behind(&h, "after a motion");
        h.button(crate::harness::LEFT, false);
        nothing_behind(&h, "after the release");
        h.click(x, y);
        nothing_behind(&h, "after a click");
        h.roundtrip(&mut c);
        assert_eq!(c.side.buttons, [], "the window hears no button");
    }

    #[test]
    fn a_button_held_while_the_lock_is_destroyed_reaches_nothing_behind_it() {
        a_held_button_ends_with_the_locker(|h, mut l, lock| {
            lock.destroy();
            h.roundtrip(&mut l);
            Some(l)
        });
    }

    #[test]
    fn a_button_that_comes_up_after_the_unlock_reaches_no_window() {
        let mut held = a_button_held_over_a_window();
        held.lock.destroy();
        held.h.roundtrip(&mut held.locker);
        crate::lockview::unlock(&mut held.h.state);
        held.h.pointer_to(held.at.0, held.at.1);
        assert!(!held.h.state.console_locked());
        assert!(
            pointer_surface(&held.h).is_some(),
            "the window has the pointer again"
        );
        held.h.button(crate::harness::LEFT, false);
        held.h.roundtrip(&mut held.window);
        assert_eq!(held.window.side.buttons, [], "the window hears no button");
        held.h.click(held.at.0, held.at.1);
        held.h.roundtrip(&mut held.window);
        assert_eq!(
            held.window.side.buttons,
            [(crate::harness::LEFT, true), (crate::harness::LEFT, false)],
            "the next click is the window's"
        );
    }

    #[test]
    fn a_button_held_while_the_locker_dies_reaches_nothing_behind_it() {
        a_held_button_ends_with_the_locker(|h, mut l, _lock| {
            h.run_for(2300);
            h.roundtrip(&mut l);
            assert!(confirmed(&mut h.state));
            l.hang_up();
            h.run_for(50);
            None
        });
    }

    #[test]
    fn a_finished_lockers_unlock_leaves_a_newer_lockers_lock_up() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut a = h.connect();
        let (old, _surface) = h.map_lock_surface(&mut a);
        h.run_for(2300);
        h.roundtrip(&mut a);
        crate::lockview::unlock(&mut h.state);
        h.roundtrip(&mut a);
        assert!(!h.state.console_locked());
        let mut b = h.connect();
        let (_new, _surface) = h.map_lock_surface(&mut b);
        assert!(holds_input(&h.state));
        assert!(
            !confirmed(&mut h.state),
            "the newer lock waits for its covers"
        );
        old.unlock_and_destroy();
        h.roundtrip(&mut a);
        assert!(h.state.console_locked(), "the console stays locked");
        assert!(holds_input(&h.state), "the newer locker keeps its lock");
    }

    const KEY_A: u32 = 30;

    /// Asserts locker `l` holds the keyboard on `surface` and hears a tapped key.
    fn locker_hears_keys(
        h: &mut crate::harness::Harness,
        l: &mut crate::harness::TestClient,
        surface: &wayland_client::protocol::wl_surface::WlSurface,
    ) {
        let focus = h.state.seat.get_keyboard().unwrap().current_focus();
        assert!(
            focus.is_some_and(|s| is_lock_surface(&h.state, &s)),
            "the lock surface keeps the keyboard"
        );
        l.side.keys.clear();
        h.key(KEY_A, true);
        h.key(KEY_A, false);
        h.roundtrip(l);
        assert_eq!(l.side.keyboard_focus.as_ref(), Some(surface));
        assert_eq!(
            l.side.keys,
            [(KEY_A, true), (KEY_A, false)],
            "the locker hears the key"
        );
    }

    #[test]
    fn destroying_the_last_window_keeps_the_locker_focused() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
        assert_eq!(h.state.focused, Some(t.id));
        let mut l = h.connect();
        let (_lock, surface) = h.map_lock_surface(&mut l);
        c.destroy(t);
        h.roundtrip(&mut c);
        assert!(h.state.windows.is_empty());
        locker_hears_keys(&mut h, &mut l, &surface);
    }

    #[test]
    fn a_flyout_going_away_under_the_locker_keeps_it_focused() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut l = h.connect();
        let (_lock, surface) = h.map_lock_surface(&mut l);
        let mut f = h.connect();
        h.map_flyout(&mut f);
        f.hang_up();
        h.run_for(50);
        locker_hears_keys(&mut h, &mut l, &surface);
    }
}
