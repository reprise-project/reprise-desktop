//! One prompt at a time has the keyboard, so a key or a password meant for one reaches no other and
//! no window that opens. docs/security.md has the rules.
//!
//! - A prompt is a window that [`State::queues`], with the boxes it owns. One that maps while another
//!   has the keyboard `waits` under it, and the oldest comes up as that one goes, as if it had just
//!   mapped. Any other window is `held` under it ([`State::held_under_prompt`]), the keyring prompt
//!   under a box for a key too, in spite of its arm ([`crate::mapfocus::KeyringGrant`]).
//! - A password box is a prompt only until its password is sent, so one that needs opens over it.
//! - The location prompt, a dialog of Reprise's own, is held back unopened (`dialogs.held`).
//! - The prompt with the keyboard, and one that has not had it yet, lies over every other window
//!   ([`State::prompts_layer`]).

use reprisebus::asker::Asker;
use reprisescene::TreeId;
use smithay::reexports::wayland_server::Client;

use crate::compositor::{ClientState, State};
use crate::mapfocus::{JUST_TYPED, is_drives, is_prompt};
use crate::window::WindowId;

impl State {
    /// Whether `w` is a window prompts queue with.
    pub(crate) fn queues(&self, w: WindowId) -> bool {
        self.win(w).is_some_and(|x| x.asks) || self.keyring_grant.arm_ref(w).is_some()
    }

    /// The prompt `w` is or belongs to: the outermost up its owner chain.
    pub(crate) fn prompt_of(&self, w: WindowId) -> Option<WindowId> {
        let chain = self.with_owners(w);
        chain.into_iter().rev().find(|&x| self.queues(x))
    }

    /// The prompt whose family has the keyboard, or gets it back from the lock or a menu.
    pub(crate) fn front_prompt(&self) -> Option<WindowId> {
        (self.focused)
            .filter(|&f| self.win(f).is_some_and(|x| x.mapped && !x.hidden()))
            .and_then(|f| self.prompt_of(f))
    }

    /// Whether `w` is a prompt and the keyboard is in another one that neither owns it nor waits
    /// for its answer.
    pub(crate) fn queues_behind(&self, w: WindowId) -> bool {
        self.queues(w) && self.barred_by_prompt(w)
    }

    fn barred_by_prompt(&self, w: WindowId) -> bool {
        self.consent_form_has_keyboard()
            || (self.front_prompt())
                .is_some_and(|p| self.prompt_of(w) != Some(p) && !self.answers_unlock(w, p))
    }

    /// Whether `w` is the password box the unlock of passphrase box `p` waits for.
    fn answers_unlock(&self, w: WindowId, p: WindowId) -> bool {
        let asker = self.password_asker(w).filter(|a| a.unlocks).and_then(|a| a.pid);
        asker.is_some_and(|pid| self.unlocks(p, pid))
    }

    /// The program that `w` is for, where the password agent draws `w`.
    fn password_asker(&self, w: WindowId) -> Option<&Asker> {
        (self.win(w)?.asked_by.as_ref())
            .filter(|_| self.prompt_pid(w).is_some_and(crate::mapfocus::names_unlocker))
    }

    /// Whether prompt `p` is a passphrase box of process `pid`.
    fn unlocks(&self, p: WindowId, pid: u32) -> bool {
        (self.prompt_pid(p)).is_some_and(|p| u32::try_from(p) == Ok(pid) && is_drives(p))
    }

    /// Whether one of Reprise's own programs asks for a password in `x`.
    pub(crate) fn is_password_box(&self, x: &crate::window::Window) -> bool {
        x.asks && (x.password || self.prompt_pid(x.id).is_some_and(is_drives))
    }

    /// Whether `w` is the keyring's box or that of a `[focus] prompts` program, which opened as a
    /// prompt.
    pub(crate) fn is_foreign_prompt(&self, w: WindowId) -> bool {
        self.win(w).is_some_and(|x| !x.asks) && self.keyring_grant.arm_ref(w).is_some()
    }

    /// Input to password box `w` is no turn against the start that it asks for, or any start where
    /// it names nobody. `was`: the turn count before that input, or as `w` opens.
    pub(crate) fn renew_start(&self, w: WindowId, was: u64) {
        let asker = self.password_asker(w).and_then(|a| i32::try_from(a.pid?).ok());
        if asker.is_some() || self.is_foreign_prompt(w) {
            crate::mapfocus::renew(asker, was, self.turns.count());
        }
    }

    /// A press or key goes to `to`, `was` the turn count before it. Only the person's own counts:
    /// a program's could pick its moment.
    pub(crate) fn note_password_input(&mut self, to: Option<&Client>, was: u64) {
        let Some(to) = to.filter(|_| self.inputproto.source.is_person()) else {
            return;
        };
        (self.windows.iter())
            .filter(|x| x.mapped && x.wl_client().as_ref() == Some(to))
            .for_each(|x| self.renew_start(x.id, was));
        let pid = (to.get_data::<ClientState>()).and_then(|d| d.peer_pid());
        // The password agent's box hears what is typed on after another program's password.
        let boxes = |pid| {
            !crate::mapfocus::names_unlocker(pid)
                && (self.windows.iter()).any(|x| {
                    x.mapped && self.is_password_box(x) && self.prompt_pid(x.id) == Some(pid)
                })
        };
        if pid.is_some_and(boxes) {
            self.password_typed = Some((to.id(), std::time::Instant::now()));
        } else if self.password_typed.as_ref().is_some_and(|(c, _)| *c != to.id())
            // The next prompt up hears what is typed on after the password.
            && !pid.is_some_and(is_prompt)
        {
            self.password_typed = None;
        }
    }

    /// When a password box of process `pid` last heard the person; None once another program but a
    /// prompt did since.
    pub(crate) fn password_typed_at(&self, pid: i32) -> Option<std::time::Instant> {
        let (client, at) = self.password_typed.as_ref()?;
        (self.pid_of_client(client) == Some(pid)).then_some(*at)
    }

    /// Whether [`State::password_typed_at`] is within [`JUST_TYPED`], or `pid`'s passphrase box has
    /// the keyboard.
    pub(crate) fn typed_password_into(&self, pid: u32) -> bool {
        (i32::try_from(pid).ok().and_then(|p| self.password_typed_at(p)))
            .is_some_and(|at| at.elapsed() < JUST_TYPED)
            || self.front_prompt().is_some_and(|p| self.unlocks(p, pid))
    }

    /// Whether `w`, mapping, waits behind the prompt with the keyboard. The session end's box lets
    /// an answer to its close (`answers`) by.
    pub(crate) fn gives_way(&self, w: WindowId, answers: bool) -> bool {
        if answers && crate::sessionend::box_has_keys(self) {
            return false;
        }
        let listed = || !self.reprise_types() && self.listed_prompt(w, std::time::Instant::now());
        self.barred_by_prompt(w) && (self.win(w).is_some_and(|x| x.asks) || listed())
    }

    /// Whether `w`, no prompt, leaves the keyboard with the prompt that has it.
    pub(crate) fn held_under_prompt(&self, w: WindowId) -> bool {
        !self.queues(w)
            && (!self.reprise_types() || self.consent_form_has_keyboard())
            && self.barred_by_prompt(w)
    }

    /// Puts `w` under the prompt with the keyboard and next after it in `focus_order`, its task
    /// button flashing.
    pub(crate) fn place_under_prompt(&mut self, w: WindowId) {
        let front = self.front_prompt();
        if let Some(tree) = self.win(w).map(|x| x.tree) {
            self.scene.raise_to_top(tree);
            self.raise_children(w);
        }
        if let Some(win) = self.win_mut(w) {
            win.held = front;
            win.behind = false;
        }
        // A Reprise box with the keyboard leaves `focused` empty, so `w` is last.
        self.queue_focus(w, self.focused);
        self.raise_front_prompt();
        self.ask_attention(w);
    }

    /// Mapped `w`, asked to come up, goes under the prompt with the keyboard where it shows; its
    /// task button flashes.
    pub(crate) fn wait_under_prompt(&mut self, w: WindowId) {
        if self.shown_here(w) && !self.desktop_locked() {
            self.redraw_changed(|s| s.place_under_prompt(w));
        } else {
            self.ask_attention(w);
        }
        self.redraw_taskbars();
    }

    /// Raises the prompt with the keyboard over a window that came up.
    pub(crate) fn raise_front_prompt(&mut self) {
        let front = self.front_prompt().and_then(|p| Some((p, self.win(p)?.tree)));
        if let Some((p, tree)) = front {
            self.restack();
            self.scene.raise_to_top(tree);
            self.raise_children(p);
            self.stack_prompts();
        }
    }

    /// `w`, mapping, waits. A `[focus] prompts` box gets the arm it would have taken the keyboard
    /// with, and so does a box that only its mark makes a prompt; the others arm themselves.
    pub(crate) fn start_waiting(&mut self, w: WindowId) {
        if let Some(win) = self.win_mut(w) {
            win.waits = true;
        }
        if !self.queues(w) || self.only_marked(w) {
            self.keyring_grant.arm_window(w);
        }
    }

    /// Puts waiting `w` under the prompt in front and next after it in `focus_order`.
    pub(crate) fn place_waiting(&mut self, w: WindowId) {
        if let Some(tree) = self.win(w).map(|x| x.tree) {
            self.scene.raise_to_top(tree);
            self.raise_children(w);
        }
        self.queue_focus(w, self.focused);
        self.stack_prompts();
    }

    /// The keyboard goes to `w`: its prompt's family waits no more.
    pub(crate) fn end_wait(&mut self, w: WindowId) {
        let Some(p) = self.prompt_of(w) else {
            return;
        };
        for k in self.with_chain_below(p) {
            if let Some(win) = self.win_mut(k) {
                win.waits = false;
            }
        }
    }

    /// The prompts waiting in sight, the oldest first.
    fn waiting_prompts(&self) -> Vec<WindowId> {
        let mut waiting: Vec<_> = (self.windows.iter())
            .filter(|x| x.waits && self.shown_here(x.id) && self.prompt_of(x.id) == Some(x.id))
            .map(|x| (x.map_seq, x.id))
            .collect();
        waiting.sort_unstable_by_key(|&(seq, _)| seq);
        waiting.into_iter().map(|(_, w)| w).collect()
    }

    /// Whether a prompt waits in sight, so prompts share a layer.
    pub(crate) fn prompts_queue(&self) -> bool {
        (self.windows.iter()).any(|x| x.waits && self.shown_here(x.id))
    }

    /// The layer `w` goes into as a prompt. The one with the keyboard lies over Reprise's own boxes
    /// without it too, and one that came up without it over the windows until it is picked.
    pub(crate) fn prompts_layer(&self, w: WindowId) -> Option<TreeId> {
        let win = self.win(w)?;
        let front = self.front_prompt();
        let in_front = front.is_some() && self.prompt_of(w) == front;
        if in_front && !self.dialogs.views.is_empty() && !self.dialog_has_keyboard() {
            return Some(self.layers.menu);
        }
        let queued = || {
            let unmet =
                |p| self.win(p).is_some_and(|x| x.keyboard_seq.is_none()) && !self.only_marked(p);
            self.prompt_of(w).is_some_and(|p| unmet(p) || self.prompts_queue())
        };
        (in_front || win.consent || queued()).then_some(self.layers.prompts)
    }

    /// Whether mapped `w` is a prompt that does not wait.
    pub(crate) fn is_front_prompt(&self, w: WindowId) -> bool {
        self.win(w).is_some_and(|x| x.mapped && !x.waits) && self.prompt_of(w) == Some(w)
    }

    /// Puts the prompt that lies over Reprise's own boxes right above them, under an open menu,
    /// which has the keys.
    fn stack_over_boxes(&mut self) {
        let own = |n| self.dialogs.views.iter().any(|v| v.tree.node() == n);
        let prompt = |n| {
            let mut windows = self.windows.iter();
            windows.any(|x| x.tree.node() == n && x.over_dialog.is_none())
        };
        let nodes = self.scene.children(self.layers.menu).to_vec();
        let (prompts, mut order): (Vec<_>, Vec<_>) = nodes.into_iter().partition(|&n| prompt(n));
        if let Some(top) = order.iter().rposition(|&n| own(n)) {
            order.splice(top + 1..top + 1, prompts);
            self.scene.reorder_in_place(&order);
        }
    }

    /// While prompts wait, orders each layer's prompt windows in the slots they hold: the newest
    /// waiting one lowest, then those that do not wait as they stand, the one in front on top.
    pub(crate) fn stack_prompts(&mut self) {
        self.stack_over_boxes();
        let waiting = self.waiting_prompts();
        if waiting.is_empty() {
            return;
        }
        let front = self.front_prompt();
        let place = |w: WindowId| {
            let p = self.prompt_of(w)?;
            Some(match waiting.iter().position(|&x| x == p) {
                Some(i) => (0, waiting.len() - i),
                None if Some(p) == front => (2, 0),
                None => (1, 0),
            })
        };
        let ordered = |layer| {
            let mut nodes: Vec<_> = (self.scene.children(layer).iter())
                .filter_map(|&n| {
                    let w = self.windows.iter().find(|x| x.tree.node() == n)?.id;
                    Some((place(w)?, n))
                })
                .collect();
            nodes.sort_by_key(|&(at, _)| at);
            nodes.into_iter().map(|(_, n)| n).collect::<Vec<_>>()
        };
        let layers = [self.layers.prompts, self.layers.fullscreen, self.layers.menu];
        for nodes in layers.map(ordered) {
            self.scene.reorder_in_place(&nodes);
        }
    }

    /// The window that takes the keyboard where `w` is next for it with nobody's pick: the oldest
    /// waiting prompt in place of another waiting one, or of a window that is no prompt's while
    /// none is in front.
    pub(crate) fn waiting_over(&mut self, w: WindowId) -> WindowId {
        let next = self.prompt_of(self.modal_target(w));
        let yields = match next {
            Some(p) => self.win(p).is_some_and(|x| x.waits),
            None => !self.front_prompt_shown(),
        };
        if !yields || self.waiting_prompts().is_empty() {
            return w;
        }
        let heir = self.heir();
        self.next_waiting(heir, None).or(heir).unwrap_or(w)
    }

    /// The window that gets the keyboard back where no waiting prompt takes it.
    fn heir(&self) -> Option<WindowId> {
        let waits = |w| (self.prompt_of(w).and_then(|p| self.win(p))).is_some_and(|x| x.waits);
        self.next_in_line(|w| !waits(w)).map(|w| self.modal_target(w))
    }

    /// The oldest waiting prompt, where it opened before `form`, that takes the keyboard over
    /// `front`. A box that may not ([`State::keys_meant_elsewhere`]) comes up without it.
    fn next_waiting(&mut self, front: Option<WindowId>, form: Option<u64>) -> Option<WindowId> {
        loop {
            let w = *self.waiting_prompts().first()?;
            let opened = self.win(w)?.map_seq;
            if form.is_some_and(|asked| asked < opened) {
                return None;
            }
            if !self.keys_meant_elsewhere(w, front) {
                return Some(w);
            }
            log::info!("window {w:?}, a box that waited, comes up without the keyboard");
            self.end_wait(w);
            self.open_without_keyboard(w, front);
        }
    }

    /// Puts box `w` in front without the keyboard, next for it after `front`. A full-screen `front`
    /// keeps the screen from it.
    pub(crate) fn open_without_keyboard(&mut self, w: WindowId, front: Option<WindowId>) {
        self.redraw_changed(|s| {
            if let Some(tree) = s.win(w).map(|x| x.tree) {
                s.scene.raise_to_top(tree);
                s.raise_children(w);
            }
            s.queue_focus(w, front);
        });
        self.ask_attention(w);
        self.redraw_taskbars();
    }

    fn front_prompt_shown(&self) -> bool {
        // A box that came up without the keyboard is nothing the person left open.
        let unasked = |x: &crate::window::Window| x.keyboard_seq.is_none();
        let forms = || {
            (self.dialogs.views.iter())
                .any(|v| v.dialog.form().is_some_and(|f| f.open_page().is_consent()))
        };
        (self.windows.iter())
            .any(|x| self.is_front_prompt(x.id) && self.shown_here(x.id) && !unasked(x))
            || forms()
    }

    fn only_marked(&self, w: WindowId) -> bool {
        self.win(w).is_some_and(|x| {
            let asks = |pid| crate::mapfocus::is_prompt_window(pid, x.device_prompt);
            x.password && !self.prompt_pid(w).is_some_and(asks)
        })
    }

    /// `w`, whose password is on its way, has the keyboard: the boxes that wait by their mark alone
    /// come after it, before its owner.
    pub(crate) fn marked_come_after(&mut self, w: WindowId) {
        for b in self.waiting_prompts() {
            if self.only_marked(b)
                && let Some(x) = self.win_mut(b)
            {
                x.held = Some(w);
            }
        }
    }

    /// The prompt in front closed, with the keyboard when `had_keyboard`: the oldest waiting one
    /// takes it, unless another prompt that did not wait has it or gets it back. Whether one did.
    pub(crate) fn next_prompt(&mut self, had_keyboard: bool) -> bool {
        if self.desktop_locked() && !had_keyboard || self.consent_form_has_keyboard() {
            return false;
        }
        let holder = match had_keyboard {
            true => self.next_in_line(|_| true).map(|p| self.modal_target(p)),
            false => self.focused,
        };
        if (holder.and_then(|h| self.prompt_of(h)))
            .is_some_and(|p| self.win(p).is_some_and(|x| !x.waits))
        {
            return false;
        }
        // The mark alone takes the keyboard from no window the user turned to.
        for w in self.waiting_prompts() {
            if !had_keyboard
                && self.only_marked(w)
                && let Some(x) = self.win_mut(w)
            {
                x.waits = false;
            }
        }
        let front = match had_keyboard {
            true => self.heir(),
            false => self.focused,
        };
        let form = crate::location::held_since(self).filter(|_| !self.desktop_locked());
        if let Some(w) = self.next_waiting(front, form) {
            log::info!("window {w:?}, a prompt that waited, takes the keyboard");
            // What opened under the prompt that left comes after this one.
            for x in self.windows.iter_mut().filter(|x| x.held.is_some()) {
                x.held = Some(w);
            }
            self.focus_window(w);
            return true;
        }
        if form.is_some() {
            self.raise_held(true);
        }
        form.is_some() && self.consent_form_has_keyboard()
    }

    /// Takes the windows that are prompts no more back to their own layers, the focused window's
    /// family on top.
    fn leave_prompts_layer(&mut self) {
        let layers = [self.layers.prompts, self.layers.menu].map(Some);
        let up = |x: &crate::window::Window| {
            x.over_dialog.is_none() && layers.contains(&self.scene.parent(x.tree))
        };
        if !self.windows.iter().any(|x| up(x) && self.prompts_layer(x.id).is_none()) {
            return;
        }
        self.redraw_changed(|s| {
            s.restack();
            if let Some((f, tree)) = s.focused.and_then(|f| Some((f, s.win(f)?.tree))) {
                s.scene.raise_to_top(tree);
                s.raise_children(f);
            }
        });
    }

    /// Brings up the next prompt where one still waits and none is in front any more: the one it
    /// waited for was minimized, moved to another desktop or closed under the lock.
    pub(crate) fn settle_prompts(&mut self) {
        let waits = self.prompts_queue() || crate::location::held_since(self).is_some();
        if waits && !self.desktop_locked() && !self.front_prompt_shown() {
            self.next_prompt(false);
        }
        self.leave_prompts_layer();
    }
}

#[cfg(test)]
mod tests {
    use crate::harness::keys::*;
    use reprisebus::asker::Asker;
    use reprisescene::TreeId;
    use smithay::backend::input::InputTime;

    use crate::harness::{Harness, TestClient, Toplevel};
    use crate::inputproto::InputSource;
    use crate::mapfocus::{
        CONSENT_APP_ID, TEST_ASKED_NETWORK_PID, TEST_BLUETOOTH_PID, TEST_DRIVES_PID,
        TEST_LISTED_PROMPT_PID, TEST_MONITOR_PID, TEST_NETAGENT_PID, TEST_NETWORK_PID,
        TEST_PROMPT_PID, TEST_PROMPTER_PID, TEST_SETTINGS_PID,
    };
    use crate::window::WindowId;
    use crate::window::tests::above;
    use std::sync::atomic::{AtomicI32, Ordering};

    const POLKIT: &str = "reprise.polkit";
    const DRIVES: &str = "reprise.drives";
    /// The process of a second app.
    const OTHER_APP: i32 = i32::MAX - 40;

    fn desk() -> Harness {
        let mut h = Harness::new();
        h.state.config.remember_windows = false;
        h.output("o", 1024, 768);
        h
    }

    fn prompt(h: &mut Harness, app_id: &str) -> (TestClient, Toplevel) {
        let mut c = h.connect_as(TEST_PROMPT_PID);
        let t = h.map_toplevel(&mut c, app_id, 300, 150);
        (c, t)
    }

    fn app(h: &mut Harness) -> (TestClient, Toplevel) {
        let (c, t) = h.client("app", 400, 300);
        (c, t)
    }

    fn key(h: &mut Harness, code: u32, down: bool) {
        h.from(InputSource::Physical, |s| s.handle_key((code + 8).into(), down, InputTime::now()));
    }

    fn close(h: &mut Harness, c: &mut TestClient, t: Toplevel) {
        c.destroy(t);
        h.roundtrip(c);
    }

    /// The prompts' windows, bottom first.
    fn stacked(h: &Harness) -> Vec<WindowId> {
        let window = |n| h.state.windows.iter().find(|w| w.tree.node() == n);
        (h.state.scene.children(h.state.layers.prompts).iter())
            .filter_map(|&n| window(n).map(|w| w.id))
            .collect()
    }

    #[test]
    fn a_prompt_that_maps_while_another_has_the_keyboard_waits_under_it() {
        for (first, second) in [
            (CONSENT_APP_ID, CONSENT_APP_ID),
            (CONSENT_APP_ID, POLKIT),
            (POLKIT, CONSENT_APP_ID),
            (POLKIT, POLKIT),
        ] {
            let mut h = desk();
            let (mut a, one) = prompt(&mut h, first);
            let (mut b, two) = prompt(&mut h, second);
            assert_eq!(h.state.focused, Some(one.id), "{first} before {second}");
            assert_eq!(stacked(&h), [two.id, one.id], "{first} before {second}");
            for down in [true, false] {
                key(&mut h, KEY_D, down);
            }
            h.roundtrip(&mut a);
            h.roundtrip(&mut b);
            assert_eq!(a.side.keys, [(KEY_D, true), (KEY_D, false)]);
            assert_eq!((b.side.enters, b.side.keys.len()), (0, 0));
        }
    }

    #[test]
    fn a_second_prompt_of_the_same_program_waits_too() {
        let mut h = desk();
        let (mut a, one) = prompt(&mut h, POLKIT);
        let two = h.map_toplevel(&mut a, POLKIT, 300, 150);
        assert_eq!(h.state.focused, Some(one.id));
        close(&mut h, &mut a, one);
        assert_eq!(h.state.focused, Some(two.id));
    }

    #[test]
    fn prompts_come_up_the_oldest_first_and_get_the_keyboard_once_each() {
        let mut h = desk();
        let (mut a, _) = app(&mut h);
        let (mut p1, one) = prompt(&mut h, CONSENT_APP_ID);
        let (mut p2, two) = prompt(&mut h, POLKIT);
        let (mut p3, three) = prompt(&mut h, CONSENT_APP_ID);
        assert_eq!(stacked(&h), [three.id, two.id, one.id]);
        h.roundtrip(&mut a);
        let enters = a.side.enters;
        close(&mut h, &mut p1, one);
        h.roundtrip(&mut p2);
        assert_eq!(h.state.focused, Some(two.id));
        assert_eq!(p2.side.enters, 1, "its wait starts as it comes up");
        assert_eq!(stacked(&h), [three.id, two.id]);
        close(&mut h, &mut p2, two);
        h.roundtrip(&mut p3);
        assert_eq!(h.state.focused, Some(three.id));
        assert_eq!(p3.side.enters, 1);
        h.roundtrip(&mut a);
        assert_eq!(a.side.enters, enters, "the app gets no key in between");
    }

    #[test]
    fn a_key_held_from_the_first_answer_is_no_press_in_the_next_prompt() {
        let mut h = desk();
        let (mut a, one) = prompt(&mut h, CONSENT_APP_ID);
        let (mut b, two) = prompt(&mut h, CONSENT_APP_ID);
        key(&mut h, KEY_LEFTALT, true);
        key(&mut h, KEY_D, true);
        close(&mut h, &mut a, one);
        h.roundtrip(&mut b);
        assert_eq!(h.state.focused, Some(two.id));
        key(&mut h, KEY_D, false);
        key(&mut h, KEY_LEFTALT, false);
        h.roundtrip(&mut b);
        assert!(b.side.keys.iter().all(|&(_, down)| !down), "{:?}", b.side.keys);
    }

    #[test]
    fn a_box_the_prompt_owns_takes_the_keyboard_and_gives_it_back() {
        let mut h = desk();
        let (mut a, one) = prompt(&mut h, CONSENT_APP_ID);
        let (_b, two) = prompt(&mut h, CONSENT_APP_ID);
        let picker = h.map_modal(&mut a, CONSENT_APP_ID, one, (200, 100));
        assert_eq!(h.state.focused, Some(picker.id));
        assert_eq!(stacked(&h), [two.id, one.id, picker.id]);
        close(&mut h, &mut a, picker);
        assert_eq!(h.state.focused, Some(one.id), "not to the waiting one");
        close(&mut h, &mut a, one);
        assert_eq!(h.state.focused, Some(two.id));
    }

    #[test]
    fn a_waiting_prompt_comes_up_with_the_box_it_owns() {
        let mut h = desk();
        let (mut a, one) = prompt(&mut h, CONSENT_APP_ID);
        let (mut b, two) = prompt(&mut h, CONSENT_APP_ID);
        let picker = h.map_modal(&mut b, CONSENT_APP_ID, two, (200, 100));
        assert_eq!(h.state.focused, Some(one.id));
        assert_eq!(stacked(&h), [two.id, picker.id, one.id]);
        close(&mut h, &mut a, one);
        assert_eq!(h.state.focused, Some(picker.id));
        close(&mut h, &mut b, picker);
        assert_eq!(h.state.focused, Some(two.id));
    }

    #[test]
    fn a_prompt_takes_the_keyboard_from_an_app_while_another_is_left_open() {
        let mut h = desk();
        let (_c, w) = app(&mut h);
        let (_a, one) = prompt(&mut h, CONSENT_APP_ID);
        h.state.focus_window(w.id);
        let (mut b, two) = prompt(&mut h, CONSENT_APP_ID);
        assert_eq!(h.state.focused, Some(two.id));
        let (_d, three) = prompt(&mut h, CONSENT_APP_ID);
        assert_eq!(stacked(&h), [three.id, one.id, two.id]);
        close(&mut h, &mut b, two);
        assert_eq!(
            h.state.focused,
            Some(three.id),
            "the one left open does not keep the next from the person"
        );
    }

    #[test]
    fn a_prompt_withdrawn_without_the_keyboard_brings_the_next() {
        let mut h = desk();
        let (_c, w) = app(&mut h);
        let (mut a, one) = prompt(&mut h, POLKIT);
        let (_b, two) = prompt(&mut h, POLKIT);
        h.state.focus_window(w.id);
        assert_eq!(h.state.focused, Some(w.id), "leaving brings nothing up");
        assert_eq!(stacked(&h), [two.id, one.id]);
        close(&mut h, &mut a, one);
        assert_eq!(h.state.focused, Some(two.id));
        assert_eq!(stacked(&h), [two.id]);
    }

    #[test]
    fn a_waiting_prompt_that_is_withdrawn_changes_nothing() {
        let mut h = desk();
        let (mut a, one) = prompt(&mut h, POLKIT);
        let (mut b, two) = prompt(&mut h, POLKIT);
        h.roundtrip(&mut a);
        let enters = a.side.enters;
        close(&mut h, &mut b, two);
        h.roundtrip(&mut a);
        assert_eq!(h.state.focused, Some(one.id));
        assert_eq!((a.side.enters, a.side.leaves), (enters, 0));
        assert_eq!(stacked(&h), [one.id]);
    }

    #[test]
    fn a_click_picks_a_waiting_prompt_and_its_answer_goes_back_to_the_first() {
        let mut h = desk();
        let (_a, one) = prompt(&mut h, CONSENT_APP_ID);
        let (mut b, two) = prompt(&mut h, CONSENT_APP_ID);
        let r = h.state.win(one.id).unwrap().frame_rect();
        h.state.move_to(two.id, r.right(), r.y);
        h.click_into(&mut b, two);
        assert_eq!(h.state.focused, Some(two.id));
        assert_eq!(stacked(&h).last(), Some(&two.id));
        close(&mut h, &mut b, two);
        assert_eq!(h.state.focused, Some(one.id));
    }

    #[test]
    fn a_token_does_not_raise_a_prompt_over_the_one_with_the_keyboard() {
        let mut h = desk();
        let (_a, one) = prompt(&mut h, CONSENT_APP_ID);
        let (mut b, two) = prompt(&mut h, CONSENT_APP_ID);
        let token = h.state.new_activation_token();
        b.activate(&token, two);
        h.roundtrip(&mut b);
        assert_eq!(h.state.focused, Some(one.id));
        let token = h.state.new_activation_token();
        let mut c = h.connect_as(TEST_PROMPT_PID);
        h.map_toplevel_after(&mut c, CONSENT_APP_ID, 300, 150, |h, c, t| {
            c.activate(&token, t);
            h.roundtrip(c);
        });
        assert_eq!(h.state.focused, Some(one.id), "nor as it maps");
    }

    type Arrive = fn(&mut Harness) -> (TestClient, Toplevel);
    type Set = fn(&mut Harness, &mut TestClient, Toplevel);

    /// An app's window that maps with a token, after `set`.
    fn arrive_as(h: &mut Harness, set: Set) -> (TestClient, Toplevel) {
        let token = h.state.new_activation_token();
        let mut c = h.connect();
        let t = h.map_toplevel_after(&mut c, "app", 400, 300, |h, c, t| {
            set(h, c, t);
            c.activate(&token, t);
            h.roundtrip(c);
        });
        (c, t)
    }

    /// The ways an app's window takes the keyboard from a window as it maps.
    const ARRIVALS: [(&str, Arrive); 2] = [
        ("a token", |h| arrive_as(h, |_, _, _| {})),
        ("a start", |h| {
            let turns = h.state.turns.count();
            // Every test shares the launches, so no other arrival names this process.
            static NEXT: AtomicI32 = AtomicI32::new(i32::MAX - 5000);
            let pid = NEXT.fetch_sub(1, Ordering::Relaxed);
            crate::mapfocus::grant(pid, turns);
            let mut c = h.connect_as(pid);
            let t = h.map_toplevel(&mut c, "app", 400, 300);
            (c, t)
        }),
    ];

    #[test]
    fn a_window_that_maps_under_a_prompt_has_the_keyboard_once_that_closes() {
        for (way, arrive) in ARRIVALS {
            for id in [CONSENT_APP_ID, POLKIT] {
                let mut h = desk();
                let mut other = h.connect_as(OTHER_APP);
                h.map_toplevel(&mut other, "other", 400, 300);
                let (mut a, one) = prompt(&mut h, id);
                let (mut b, w) = arrive(&mut h);
                h.roundtrip(&mut b);
                assert_eq!(h.state.focused, Some(one.id), "{way}, {id}");
                assert_eq!(b.side.enters, 0, "{way}, {id}");
                assert!(above(&h, one.id, w.id), "{way}, {id}");
                assert!(h.state.win(w.id).unwrap().attention.is_some(), "{way}");
                close(&mut h, &mut a, one);
                assert_eq!(h.state.focused, Some(w.id), "{way}, {id}");
            }
        }
    }

    #[test]
    fn a_window_held_under_a_prompt_comes_after_the_waiting_ones_and_before_its_owner() {
        let (_, arrive) = ARRIVALS[0];
        let mut h = desk();
        let mut p = h.connect_as(TEST_PROMPT_PID);
        let owner = h.map_toplevel(&mut p, POLKIT, 400, 300);
        let one = h.map_modal(&mut p, POLKIT, owner, (200, 100));
        let picker = h.map_modal(&mut p, POLKIT, one, (100, 50));
        let (_b, w) = arrive(&mut h);
        let (mut q, two) = prompt(&mut h, CONSENT_APP_ID);
        close(&mut h, &mut p, picker);
        assert_eq!(h.state.focused, Some(one.id), "the prompt's own box closed");
        close(&mut h, &mut p, one);
        assert_eq!(h.state.focused, Some(owner.id), "the prompt they belong to");
        close(&mut h, &mut p, owner);
        assert_eq!(h.state.focused, Some(two.id));
        close(&mut h, &mut q, two);
        assert_eq!(h.state.focused, Some(w.id));
    }

    /// The programs with a main window and a box over it that is typed into, and that one's tag.
    const TYPED_INTO: [(i32, &str); 2] =
        [(TEST_BLUETOOTH_PID, crate::window::DEVICE_PROMPT_TAG), KEY_BOX];
    const KEY_BOX: (i32, &str) = (TEST_NETWORK_PID, "fixed-dialog password-box");

    /// One of [`TYPED_INTO`]'s boxes and the main window it is over.
    fn typed_into(h: &mut Harness, (pid, tag): (i32, &str)) -> (TestClient, Toplevel, Toplevel) {
        let mut c = h.connect_as(pid);
        let main = h.map_toplevel(&mut c, "typed", 400, 300);
        let b = h.map_dialog(&mut c, "typed", Some(main), tag, (300, 150));
        h.state.win_mut(b.id).unwrap().modal = true;
        assert_eq!(h.state.focused, Some(b.id));
        (c, main, b)
    }

    #[test]
    fn a_late_box_of_the_prompts_own_program_opens_under_it() {
        for (of, locked) in TYPED_INTO.into_iter().flat_map(|of| [(of, false), (of, true)]) {
            let mut h = desk();
            let (mut c, main, b) = typed_into(&mut h, of);
            if locked {
                crate::lockview::lock(&mut h.state);
            }
            let late = h.map_modal(&mut c, "typed", main, (200, 100));
            if locked {
                crate::lockview::unlock(&mut h.state);
            }
            assert_eq!(h.state.focused, Some(b.id), "{of:?}, locked {locked}");
            assert!(above(&h, b.id, late.id), "{of:?}");
            let own = h.map_modal(&mut c, "typed", b, (100, 50));
            assert_eq!(h.state.focused, Some(own.id), "{of:?}: a box it owns");
            close(&mut h, &mut c, own);
            assert_eq!(h.state.focused, Some(b.id), "{of:?}");
            close(&mut h, &mut c, b);
            assert_eq!(h.state.focused, Some(late.id), "{of:?}");
        }
    }

    #[test]
    fn a_window_held_under_a_prompt_comes_before_the_window_that_one_is_over() {
        let (_, arrive) = ARRIVALS[0];
        for of in TYPED_INTO {
            let mut h = desk();
            let (mut c, _main, b) = typed_into(&mut h, of);
            let (_a, w) = arrive(&mut h);
            let own = h.map_modal(&mut c, "typed", b, (100, 50));
            close(&mut h, &mut c, own);
            h.state.set_tag(b.id, crate::window::FIXED_DIALOG_TAG);
            assert_eq!(h.state.focused, Some(b.id), "{of:?}: it is no prompt now");
            close(&mut h, &mut c, b);
            assert_eq!(h.state.focused, Some(w.id), "{of:?}");
        }
    }

    #[test]
    fn a_window_held_under_a_prompt_comes_after_one_that_waited_and_before_its_owner() {
        let (_, arrive) = ARRIVALS[0];
        let mut h = desk();
        let mut c = h.connect_as(KEY_BOX.0);
        let list = h.map_toplevel(&mut c, "typed", 400, 300);
        let (mut a, one) = prompt(&mut h, POLKIT);
        let key_box = h.map_dialog(&mut c, "typed", Some(list), KEY_BOX.1, (300, 150));
        let (_b, w) = arrive(&mut h);
        close(&mut h, &mut a, one);
        assert_eq!(h.state.focused, Some(key_box.id));
        close(&mut h, &mut c, key_box);
        assert_eq!(h.state.focused, Some(w.id));
    }

    #[test]
    fn a_window_held_under_a_prompt_gets_no_keyboard_after_a_turn_elsewhere() {
        let (_, arrive) = ARRIVALS[0];
        let mut h = desk();
        let mut other = h.connect_as(OTHER_APP);
        let o = h.map_toplevel(&mut other, "other", 400, 300);
        let (mut a, one) = prompt(&mut h, POLKIT);
        let (_b, w) = arrive(&mut h);
        h.state.focus_window(o.id);
        h.state.focus_window(one.id);
        close(&mut h, &mut a, one);
        assert_eq!(h.state.focused, Some(o.id));
        let own = h.map_modal(&mut other, "other", o, (100, 50));
        assert_eq!(h.state.focused, Some(own.id));
        close(&mut h, &mut other, own);
        assert_eq!(h.state.focused, Some(o.id), "a box of its own closed");
        h.state.pick_window(w.id);
        assert_eq!(h.state.focused, Some(w.id));
    }

    #[test]
    fn a_window_held_under_the_location_prompt_has_the_keyboard_once_that_closes() {
        for (way, arrive) in ARRIVALS {
            let mut h = desk();
            let mut other = h.connect_as(OTHER_APP);
            h.map_toplevel(&mut other, "other", 400, 300);
            let _reply = crate::location::wait_on(&mut h.state, "org.example.Maps");
            crate::consent::tests::open_location_prompt(&mut h);
            let (mut b, w) = arrive(&mut h);
            h.roundtrip(&mut b);
            assert!(h.state.consent_form_has_keyboard(), "{way}");
            assert_eq!(b.side.enters, 0, "{way}");
            h.state.close_dialog_at(0);
            assert_eq!(h.state.focused, Some(w.id), "{way}");
        }
    }

    #[test]
    fn a_window_over_all_others_opens_under_the_prompt_too() {
        let kinds: [(&str, Set); 2] = [
            ("fullscreen", |_, c, t| c.side.shells[t.shell].toplevel.set_fullscreen(None)),
            ("always on top", |h, _, t| h.state.set_on_top(t.id, true)),
        ];
        for (kind, set) in kinds {
            let mut h = desk();
            let (mut a, one) = prompt(&mut h, POLKIT);
            let (_c, w) = arrive_as(&mut h, set);
            h.dispatch();
            assert_eq!(h.state.focused, Some(one.id), "{kind}");
            assert!(above(&h, one.id, w.id), "{kind}");
            close(&mut h, &mut a, one);
            assert_eq!(h.state.focused, Some(w.id), "{kind}");
        }
    }

    #[test]
    fn a_window_marked_as_a_prompt_with_the_keyboard_stays_over_one_kept_on_top() {
        let mut h = desk();
        let (mut a, w) = app(&mut h);
        h.state.set_on_top(w.id, true);
        let mut c = h.connect_as(TEST_BLUETOOTH_PID);
        let b = h.map_toplevel(&mut c, "typed", 400, 300);
        h.state.focus_window(b.id);
        h.state.set_tag(b.id, crate::window::DEVICE_PROMPT_TAG);
        let token = h.state.new_activation_token();
        a.activate(&token, w);
        h.roundtrip(&mut a);
        assert_eq!(h.state.focused, Some(b.id));
        assert!(above(&h, b.id, w.id));
    }

    #[test]
    fn a_taskbar_program_brings_a_window_up_over_a_prompt_only_right_after_input_to_it() {
        for used in [false, true] {
            for (what, minimized) in [("app", false), ("app", true), (DRIVES, false)] {
                let mut h = desk();
                let (_c, w) = app(&mut h);
                h.state.set_minimized(w.id, minimized);
                let (_a, one) = prompt(&mut h, POLKIT);
                let (_b, two) = prompt(&mut h, DRIVES);
                let mut dock = h.connect();
                let _manager = dock.watch_toplevels();
                h.roundtrip(&mut dock);
                if used {
                    h.state.pressed_into(Some(&dock.server), Default::default());
                }
                let picked = if what == DRIVES { two } else { w };
                match minimized {
                    true => dock.listed(what).unset_minimized(),
                    false => dock.listed(what).activate(dock.seat()),
                }
                h.roundtrip(&mut dock);
                let what = format!("{what}, minimized {minimized}, used {used}");
                assert_eq!(h.state.focused, Some(if used { picked.id } else { one.id }), "{what}");
                let win = h.state.win(picked.id).unwrap();
                assert_eq!(win.attention.is_some(), !used, "{what}");
                assert_eq!(win.minimized, minimized && !used, "{what}");
            }
        }
    }

    #[test]
    fn a_window_asked_to_come_up_stays_under_a_prompt_and_a_pick_brings_it_up() {
        use reprisebus::tray::WindowAct;
        type Ask = fn(&mut Harness, &mut TestClient, Toplevel);
        let asks: [(&str, Ask); 3] = [
            ("a token", |h, c, t| {
                let token = h.state.new_activation_token();
                c.activate(&token, t);
                h.roundtrip(c);
            }),
            ("the bus", |h, _, t| {
                assert!(h.state.task_window(t.id.raw(), WindowAct::Activate, None));
            }),
            ("a startup id heard late", |h, _, t| {
                let (id, turns) = ("late-under-a-prompt", h.state.turns.count());
                crate::mapfocus::grant_on(OTHER_APP - 1, turns, None, Some(id.into()), None);
                h.state.take_launch_late(t.id, id);
            }),
        ];
        for (way, ask) in asks {
            let mut h = desk();
            let (mut c, w) = app(&mut h);
            let mut other = h.connect_as(OTHER_APP);
            h.map_toplevel(&mut other, "other", 400, 300);
            let (mut a, one) = prompt(&mut h, POLKIT);
            ask(&mut h, &mut c, w);
            assert_eq!(h.state.focused, Some(one.id), "{way}");
            assert!(above(&h, one.id, w.id), "{way}");
            h.state.pick_window(w.id);
            assert_eq!(h.state.focused, Some(w.id), "{way}");
            h.state.focus_window(one.id);
            ask(&mut h, &mut c, w);
            close(&mut h, &mut a, one);
            assert_eq!(h.state.focused, Some(w.id), "{way}");
        }
    }

    #[test]
    fn an_x11_launcher_opens_under_a_prompt() {
        const LAUNCHER: i32 = i32::MAX - 1042;
        let mut h = desk();
        let x = h.connect_x11();
        let (_a, one) = prompt(&mut h, POLKIT);
        let launcher = h.map_x11_override(&x, 300, 20, None);
        h.state.win_mut(launcher).unwrap().x11_pid = Some(LAUNCHER);
        let turns = h.state.turns.count();
        crate::mapfocus::grant(LAUNCHER, turns);
        let xid = h.hide_x11(&x, launcher);
        let launcher = h.show_x11(&x, xid);
        assert_eq!(h.state.focused, Some(one.id));
        assert!(above(&h, one.id, launcher));
    }

    /// A password box that says it is for a request of `by`.
    fn password_box(h: &mut Harness, by: &Asker) -> (TestClient, Toplevel) {
        let mut c = h.connect_as(TEST_PROMPT_PID);
        let tag = by.onto("");
        let t = h.map_dialog(&mut c, POLKIT, None, &tag, (300, 150));
        (c, t)
    }

    fn unlocker(pid: i32, unlocks: bool) -> Asker {
        Asker { unlocks, ..Asker::process(pid as u32) }
    }

    #[test]
    fn only_the_password_box_a_passphrase_box_waits_for_takes_the_keyboard_from_it() {
        for (front, by, unlocks, takes) in [
            (TEST_DRIVES_PID, TEST_DRIVES_PID, true, true),
            (TEST_DRIVES_PID, TEST_DRIVES_PID, false, false),
            (TEST_DRIVES_PID, 1, true, false),
            // A permission prompt's or a password box's own process named as the asker.
            (TEST_PROMPT_PID, TEST_PROMPT_PID, true, false),
            (TEST_PROMPT_PID, TEST_DRIVES_PID, true, false),
        ] {
            let mut h = desk();
            let mut a = h.connect_as(front);
            let one = h.map_toplevel(&mut a, DRIVES, 300, 150);
            let (_b, two) = password_box(&mut h, &unlocker(by, unlocks));
            let focused = if takes { two.id } else { one.id };
            assert_eq!(h.state.focused, Some(focused), "{front} {by} {unlocks}");
        }
    }

    #[test]
    fn a_box_with_a_half_typed_password_keeps_the_keyboard() {
        for id in [CONSENT_APP_ID, POLKIT] {
            let mut h = desk();
            let (mut c, _, key_box) = typed_into(&mut h, KEY_BOX);
            let (_a, one) = prompt(&mut h, id);
            assert_eq!(h.state.focused, Some(key_box.id), "{id}");
            assert!(above(&h, key_box.id, one.id), "{id}");
            let (_, arrive) = ARRIVALS[0];
            let _app = arrive(&mut h);
            assert_eq!(h.state.focused, Some(key_box.id), "{id}: an app's window");
            h.map_toplevel(&mut c, "typed", 400, 300);
            assert_eq!(h.state.focused, Some(key_box.id), "{id}: its own program's");
            close(&mut h, &mut c, key_box);
            assert_eq!(h.state.focused, Some(one.id), "{id}");
        }
    }

    #[test]
    fn a_password_box_waits_behind_a_prompt_and_comes_up_with_its_wait() {
        let tag = reprisebus::tagmark::PASSWORD.onto("");
        for (pid, app_id, hears) in [
            (TEST_NETWORK_PID, "reprise.network", false),
            // These say that a key came too early, so they have to hear it.
            (TEST_PROMPT_PID, POLKIT, true),
            (TEST_DRIVES_PID, DRIVES, true),
        ] {
            let mut h = desk();
            let mut c = h.connect_as(pid);
            let (mut a, one) = prompt(&mut h, POLKIT);
            let key_box = h.map_dialog(&mut c, app_id, None, &tag, (300, 150));
            assert_eq!(h.state.focused, Some(one.id));
            assert!(above(&h, one.id, key_box.id));
            close(&mut h, &mut a, one);
            assert_eq!(h.state.focused, Some(key_box.id));
            key(&mut h, KEY_D, true);
            key(&mut h, KEY_D, false);
            h.roundtrip(&mut c);
            assert_eq!(c.side.keys.contains(&(KEY_D, true)), hears, "{app_id}");
        }
    }

    #[test]
    fn a_password_box_that_waited_takes_the_keyboard_from_no_window_turned_to() {
        for (pid, tag, takes) in [(TEST_PROMPT_PID, "", true), (KEY_BOX.0, KEY_BOX.1, false)] {
            let mut h = desk();
            let mut other = h.connect_as(OTHER_APP);
            let o = h.map_toplevel(&mut other, "other", 400, 300);
            let (mut a, one) = prompt(&mut h, POLKIT);
            let mut c = h.connect_as(pid);
            let two = h.map_dialog(&mut c, "asks", None, tag, (300, 150));
            assert_eq!(h.state.focused, Some(one.id), "{pid}");
            h.state.focus_window(o.id);
            close(&mut h, &mut a, one);
            h.dispatch();
            let holder = if takes { two.id } else { o.id };
            assert_eq!(h.state.focused, Some(holder), "{pid}");
            assert!(takes || above(&h, o.id, two.id), "{pid}");
        }
    }

    #[test]
    fn a_granted_keyring_prompt_opens_under_a_box_a_key_is_typed_into() {
        let mut h = desk();
        let (mut c, _, key_box) = typed_into(&mut h, KEY_BOX);
        h.state.keyring_grant.arm(std::time::Instant::now());
        let mut gcr = h.connect_as(TEST_PROMPTER_PID);
        let keyring = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        assert_eq!(h.state.focused, Some(key_box.id));
        assert!(above(&h, key_box.id, keyring.id));
        close(&mut h, &mut c, key_box);
        assert_eq!(h.state.focused, Some(keyring.id));
    }

    #[test]
    fn a_password_box_lets_the_prompts_by_once_its_password_is_sent() {
        let mut h = desk();
        let (_c, _, key_box) = typed_into(&mut h, KEY_BOX);
        let (mut a, one) = prompt(&mut h, POLKIT);
        assert_eq!(h.state.focused, Some(key_box.id));
        h.state.set_tag(key_box.id, crate::window::FIXED_DIALOG_TAG);
        h.dispatch();
        assert_eq!(h.state.focused, Some(one.id), "the one that waited");
        close(&mut h, &mut a, one);
        assert_eq!(h.state.focused, Some(key_box.id));
        let (mut b, two) = prompt(&mut h, POLKIT);
        assert_eq!(h.state.focused, Some(two.id), "the one its answer needs");
        let tag = reprisebus::tagmark::PASSWORD.onto(crate::window::FIXED_DIALOG_TAG);
        h.state.set_tag(key_box.id, &tag);
        close(&mut h, &mut b, two);
        assert_eq!(h.state.focused, Some(key_box.id), "asked again");
        let (_d, _) = prompt(&mut h, POLKIT);
        assert_eq!(h.state.focused, Some(key_box.id));
    }

    #[test]
    fn a_password_box_is_typed_into_by_the_person_until_they_turn_to_another_program() {
        let tap = |h: &mut Harness, source| {
            for down in [true, false] {
                h.from(source, |s| s.handle_key((KEY_D + 8).into(), down, InputTime::now()));
            }
        };
        let plain = (KEY_BOX.0, crate::window::FIXED_DIALOG_TAG);
        for (of, source, counts) in [
            (KEY_BOX, InputSource::Physical, true),
            ((TEST_SETTINGS_PID, KEY_BOX.1), InputSource::Physical, true),
            (KEY_BOX, InputSource::Remote, true),
            (KEY_BOX, InputSource::App, false),
            (KEY_BOX, InputSource::Other, false),
            ((TEST_DRIVES_PID, ""), InputSource::Other, true),
            (plain, InputSource::Physical, false),
            ((OTHER_APP, KEY_BOX.1), InputSource::Physical, false),
        ] {
            let mut h = desk();
            let (_c, ..) = typed_into(&mut h, of);
            tap(&mut h, source);
            let typed = h.state.typed_password_into(of.0 as u32);
            assert_eq!(typed, counts, "{of:?} from {source:?}");
        }

        let mut h = desk();
        let (mut c, _, key_box) = typed_into(&mut h, KEY_BOX);
        let (_other, elsewhere) = app(&mut h);
        let typed = |h: &Harness| h.state.typed_password_into(KEY_BOX.0 as u32);
        assert!(!typed(&h), "opening is no input");
        h.state.turns.age_client_input(crate::mapfocus::JUST_TYPED);
        let (mut a, one) = prompt(&mut h, POLKIT);
        h.click_into(&mut c, key_box);
        h.state.set_tag(key_box.id, crate::window::FIXED_DIALOG_TAG);
        h.dispatch();
        h.state.set_tag(one.id, &reprisebus::tagmark::PASSWORD.onto(""));
        h.click_into(&mut a, one);
        assert!(typed(&h), "the prompt that comes up hears the person too");
        assert!(!h.state.typed_password_into(TEST_PROMPT_PID as u32));
        let noted = h.state.password_typed.clone();
        h.state.password_typed =
            (noted.clone()).map(|(c, at)| (c, at - crate::mapfocus::JUST_TYPED));
        assert!(!typed(&h), "a while ago");
        h.state.password_typed = noted;
        h.state.focus_window(elsewhere.id);
        tap(&mut h, InputSource::Physical);
        assert!(!typed(&h), "turned to another program");

        for of in [KEY_BOX, (TEST_DRIVES_PID, "")] {
            let mut h = desk();
            let (mut c, main, sent) = typed_into(&mut h, of);
            tap(&mut h, InputSource::Physical);
            let typed = |h: &Harness| h.state.typed_password_into(of.0 as u32);
            close(&mut h, &mut c, sent);
            close(&mut h, &mut c, main);
            assert!(typed(&h), "{of:?}: its box closed");
            c.hang_up();
            h.dispatch();
            assert!(!typed(&h), "{of:?}: the program ended");
        }
    }

    #[test]
    fn a_password_box_that_waits_comes_up_after_one_whose_password_was_sent() {
        let mut h = desk();
        let (mut c, _, key_box) = typed_into(&mut h, KEY_BOX);
        let mut d = h.connect_as(KEY_BOX.0);
        let two = h.map_dialog(&mut d, "two", None, KEY_BOX.1, (300, 150));
        h.state.set_tag(key_box.id, crate::window::FIXED_DIALOG_TAG);
        h.dispatch();
        assert_eq!(h.state.focused, Some(key_box.id), "nobody turned away");
        close(&mut h, &mut c, key_box);
        assert_eq!(h.state.focused, Some(two.id));
    }

    #[test]
    fn the_password_mark_of_another_program_queues_nothing() {
        let mut h = desk();
        let mut c = h.connect_as(OTHER_APP);
        let tag = reprisebus::tagmark::PASSWORD.onto("");
        h.map_dialog(&mut c, "other", None, &tag, (300, 150));
        let (_a, one) = prompt(&mut h, POLKIT);
        assert_eq!(h.state.focused, Some(one.id));
    }

    #[test]
    fn a_program_that_is_not_the_password_agent_names_no_asker() {
        let mut h = desk();
        let mut a = h.connect_as(TEST_DRIVES_PID);
        let one = h.map_toplevel(&mut a, DRIVES, 300, 150);
        let tag = unlocker(TEST_DRIVES_PID, true).onto("");
        let _two = h.map_dialog(&mut a, DRIVES, None, &tag, (300, 150));
        assert_eq!(h.state.focused, Some(one.id));
    }

    #[test]
    fn a_password_box_that_waited_comes_up_before_the_passphrase_box_that_needs_it() {
        let mut h = desk();
        let mut d = h.connect_as(TEST_DRIVES_PID);
        let drive = h.map_toplevel(&mut d, DRIVES, 300, 150);
        let (mut a, one) = prompt(&mut h, CONSENT_APP_ID);
        h.state.focus_window(one.id);
        let (mut b, password) = password_box(&mut h, &unlocker(TEST_DRIVES_PID, true));
        assert_eq!(h.state.focused, Some(one.id));
        close(&mut h, &mut a, one);
        assert_eq!(h.state.focused, Some(password.id));
        close(&mut h, &mut b, password);
        assert_eq!(h.state.focused, Some(drive.id));
    }

    #[test]
    fn a_listed_programs_password_box_waits_with_its_arm() {
        let mut h = desk();
        let (mut a, one) = prompt(&mut h, POLKIT);
        h.click_into(&mut a, one);
        let mut kio = h.connect_as(TEST_LISTED_PROMPT_PID);
        let login = h.map_modal_of(&mut kio, "org.kde.kiod6", None, (300, 200));
        assert_eq!(h.state.focused, Some(one.id));
        close(&mut h, &mut a, one);
        assert_eq!(h.state.focused, Some(login.id));
        key(&mut h, KEY_D, true);
        key(&mut h, KEY_D, false);
        h.roundtrip(&mut kio);
        assert!(!kio.side.keys.contains(&(KEY_D, true)), "its wait runs");
    }

    #[test]
    fn a_prompt_waits_behind_the_keyring_prompt_and_gets_no_key_once_that_is_withdrawn() {
        let mut h = desk();
        let (mut k, keyring) = crate::consent::tests::granted_prompt(&mut h);
        assert_eq!(h.state.focused, Some(keyring.id));
        let (_b, two) = prompt(&mut h, POLKIT);
        assert_eq!(h.state.focused, Some(keyring.id));
        assert_eq!(stacked(&h), [two.id, keyring.id]);
        h.state.keyring_grant.closed = Some(keyring.id);
        close(&mut h, &mut k, keyring);
        h.dispatch();
        assert_eq!(h.state.focused, None, "half a password goes nowhere");
        assert!(h.state.win(two.id).is_some_and(|w| w.mapped));
    }

    #[test]
    fn a_location_prompt_opens_without_the_keyboard_once_the_keyring_prompt_is_withdrawn() {
        let mut h = desk();
        let (mut k, keyring) = crate::consent::tests::granted_prompt(&mut h);
        let reply = crate::location::wait_on(&mut h.state, "org.example.Maps");
        crate::consent::tests::open_location_prompt(&mut h);
        assert!(h.state.dialogs.views.is_empty(), "held");
        h.state.keyring_grant.closed = Some(keyring.id);
        close(&mut h, &mut k, keyring);
        h.dispatch();
        assert_eq!(h.state.dialogs.views.len(), 1, "in view");
        assert!(!h.state.dialogs.active);
        assert_eq!(h.state.focused, None);
        for code in [KEY_D, KEY_ENTER] {
            key(&mut h, code, true);
            key(&mut h, code, false);
        }
        h.dispatch();
        assert_eq!(h.state.dialogs.views.len(), 1);
        assert!(reply.is_empty() && !reply.is_closed(), "not answered");
    }

    #[test]
    fn under_the_lock_a_prompt_waits_and_comes_up_with_the_unlock_once_the_first_is_gone() {
        let mut h = desk();
        let (_c, w) = app(&mut h);
        let (mut a, one) = prompt(&mut h, CONSENT_APP_ID);
        h.state.focus_window(w.id);
        h.state.focus_window(one.id);
        crate::lockview::lock(&mut h.state);
        let (mut b, two) = prompt(&mut h, CONSENT_APP_ID);
        crate::lockview::unlock(&mut h.state);
        h.dispatch();
        assert_eq!(h.state.focused, Some(one.id), "the first has it back");
        h.state.focus_window(w.id);
        crate::lockview::lock(&mut h.state);
        close(&mut h, &mut a, one);
        h.roundtrip(&mut b);
        assert_eq!(b.side.enters, 0, "nothing enters it under the lock");
        crate::lockview::unlock(&mut h.state);
        h.dispatch();
        assert_eq!(h.state.focused, Some(two.id));
    }

    #[test]
    fn a_wake_rearms_the_front_prompt_and_leaves_the_waiting_one_alone() {
        let mut h = desk();
        let (mut a, _) = prompt(&mut h, CONSENT_APP_ID);
        let (mut b, _) = prompt(&mut h, CONSENT_APP_ID);
        h.roundtrip(&mut a);
        let enters = a.side.enters;
        h.state.rearm_consent();
        h.roundtrip(&mut a);
        h.roundtrip(&mut b);
        assert_eq!((a.side.enters, b.side.enters), (enters + 1, 0));
    }

    #[test]
    fn a_prompt_comes_up_where_the_first_goes_out_of_sight() {
        let mut h = desk();
        let (_a, one) = prompt(&mut h, POLKIT);
        let (_b, two) = prompt(&mut h, POLKIT);
        h.state.set_all_desktops(two.id, true);
        h.state.switch_desktop(1);
        h.dispatch();
        assert!(!h.state.shown_here(one.id));
        assert_eq!(h.state.focused, Some(two.id));
    }

    #[test]
    fn a_box_that_a_job_opens_leaves_the_keyboard_with_a_prompt() {
        type Open = fn(&mut super::State, crate::dialog::Dialog);
        let ways: [(&str, Open, bool); 2] = [
            ("a pick", |s, d| s.open_dialog(d), true),
            ("the answer of a job", |s, d| s.as_of(s.turns.queued(), |s| s.open_dialog(d)), false),
        ];
        for (way, open, takes) in ways {
            for asked in [true, false] {
                let mut h = desk();
                let (_c, w) = app(&mut h);
                let front = if asked { prompt(&mut h, POLKIT).1 } else { w };
                open(&mut h.state, crate::dialog::Dialog::error("App", "It failed.".into()));
                assert_eq!(h.state.dialogs.views.len(), 1, "{way}, a prompt {asked}");
                let kept = asked && !takes;
                assert_eq!(h.state.focused, kept.then_some(front.id), "{way}, a prompt {asked}");
            }
        }
    }

    #[test]
    fn the_location_prompt_is_held_back_while_a_prompt_has_the_keyboard() {
        let mut h = desk();
        let (mut a, one) = prompt(&mut h, CONSENT_APP_ID);
        let _reply = crate::location::wait_on(&mut h.state, "org.example.Maps");
        crate::consent::tests::open_location_prompt(&mut h);
        assert_eq!(h.state.focused, Some(one.id));
        assert!(h.state.dialogs.views.is_empty());
        close(&mut h, &mut a, one);
        assert!(h.state.consent_form_has_keyboard());

        let (mut b, two) = prompt(&mut h, POLKIT);
        h.roundtrip(&mut b);
        assert!(h.state.consent_form_has_keyboard(), "a window waits for it");
        assert_eq!(b.side.enters, 0);
        h.state.close_dialog_at(0);
        assert_eq!(h.state.focused, Some(two.id));
    }

    #[test]
    fn a_location_prompt_nobody_waits_for_any_more_never_opens() {
        let mut h = desk();
        let (mut a, one) = prompt(&mut h, CONSENT_APP_ID);
        let reply = crate::location::wait_on(&mut h.state, "org.example.Maps");
        crate::consent::tests::open_location_prompt(&mut h);
        drop(reply);
        crate::location::expired(&mut h.state, "org.example.Maps");
        close(&mut h, &mut a, one);
        h.dispatch();
        assert!(h.state.dialogs.views.is_empty());
    }

    #[test]
    fn a_prompt_for_a_program_elsewhere_takes_no_key_of_the_window_typed_into() {
        type Client = fn(&mut Harness) -> TestClient;
        type Then = fn(&mut Harness);
        let this: Client = |h| h.connect_as(std::process::id() as i32);
        let flatpak: Client = |h| h.connect_in_flatpak("org.example.App");
        let other: Client = |h| h.connect_as(OTHER_APP);
        let nothing: Then = |_| {};
        let installed: Then = |h| {
            let text = "[Desktop Entry]\nType=Application\nName=App\nExec=app\n";
            let entry = reprisefs::apps::parse_desktop(text, &"app.desktop".parse().unwrap());
            h.state.app_index = entry.into_iter().collect();
        };
        // Every test shares the launches, so no other one names this process.
        const STARTED: i32 = i32::MAX - 1041;
        let started: Then = |h| crate::mapfocus::grant(STARTED, h.state.turns.count());
        let paused: Then = |h| h.state.turns.age_client_input(crate::mapfocus::JUST_TYPED);
        let to_reprise: Then = |h| h.state.input_to_reprise();
        let entered: Then = |h| tap(h, KEY_ENTER);
        fn clicked(h: &mut Harness) {
            let (x, y) = h.centre(h.state.focused.expect("a window"));
            h.click(x, y);
        }
        let later: Then = |h| {
            clicked(h);
            h.state.turns.age_client_input(crate::activation::PICK_GRACE);
        };
        let monitor = || Asker::process(TEST_MONITOR_PID as u32);
        let process = Asker::process;
        let app = |id: &str| Asker { app_id: Some(id.into()), ..Asker::default() };
        for (id, what, client, then, asker, takes) in [
            ("nobody known", this, nothing, Asker::default(), false),
            ("another process", this, nothing, process(1), false),
            ("the front one", this, nothing, process(std::process::id()), true),
            ("another app", flatpak, nothing, app("org.example.B"), false),
            ("the front app", flatpak, nothing, app("org.example.App"), true),
            ("the front entry", this, installed, app("app"), true),
            ("just started", this, started, process(STARTED as u32), true),
            ("typed a while ago", this, paused, Asker::default(), true),
            ("a drive just clicked, through gvfs", this, clicked, monitor(), true),
            ("gvfs, while typing", this, nothing, monitor(), false),
            ("gvfs, at the end of a line", this, entered, monitor(), false),
            ("gvfs, a moment later", this, later, monitor(), false),
            ("Reprise", other, nothing, process(std::process::id()), false),
            ("Reprise, just used", other, to_reprise, process(std::process::id()), true),
        ]
        .into_iter()
        .flat_map(|row| [(CONSENT_APP_ID, row.clone()), (POLKIT, row)])
        .map(|(id, (what, client, then, asker, takes))| {
            let takes = takes && (id, what) != (POLKIT, "the front entry");
            (id, format!("{id}: {what}"), client, then, asker, takes)
        }) {
            let mut h = desk();
            let mut c = client(&mut h);
            let w = h.map_toplevel(&mut c, "app", 400, 300);
            for down in [true, false] {
                key(&mut h, KEY_D, down);
            }
            then(&mut h);
            let mut p = h.connect_as(TEST_PROMPT_PID);
            let tag = asker.onto(crate::window::FIXED_DIALOG_TAG);
            let t = h.map_dialog(&mut p, id, None, &tag, (300, 150));
            let front = if takes { t.id } else { w.id };
            assert_eq!(h.state.focused, Some(front), "{what}");
            if takes {
                continue;
            }
            assert!(h.state.win(t.id).unwrap().attention.is_some(), "{what}");
            h.state.focus_window(w.id);
            assert!(above(&h, t.id, w.id), "{what}");
            key(&mut h, KEY_ENTER, true);
            key(&mut h, KEY_ENTER, false);
            h.roundtrip(&mut c);
            h.roundtrip(&mut p);
            assert!(c.side.keys.contains(&(KEY_ENTER, true)), "{what}");
            assert_eq!((p.side.enters, p.side.keys.len()), (0, 0), "{what}");
            h.click_into(&mut p, t);
        }
    }

    fn minimize(h: &mut Harness, c: &mut TestClient, w: Toplevel) {
        c.side.shells[w.shell].toplevel.set_minimized();
        h.roundtrip(c);
        assert!(h.state.win(w.id).unwrap().minimized);
    }

    #[test]
    fn a_prompt_for_a_flatpak_that_hid_its_window_takes_the_keyboard_until_the_person_types_on() {
        type Leave = fn(&mut Harness, &mut TestClient, Toplevel);
        let hide: Leave = crate::activation::tests::hide;
        for (leave, typed_on, asked, front) in [
            (hide, false, true, true),
            (minimize, false, true, true),
            (hide, true, true, false),
            (hide, false, false, false),
        ] {
            let mut h = desk();
            let mut other = h.connect_as(OTHER_APP);
            let behind = h.map_toplevel(&mut other, "other", 400, 300);
            let mut c = h.connect_in_flatpak("org.example.App");
            let w = h.map_toplevel(&mut c, "org.example.App", 400, 300);
            h.state.focus_window(w.id);
            tap(&mut h, KEY_D);
            leave(&mut h, &mut c, w);
            assert_eq!(h.state.focused, Some(behind.id));
            if typed_on {
                tap(&mut h, KEY_D);
            }
            let by = if asked { Asker::process(1) } else { Asker::default() };
            let tag = Asker { app_id: Some("org.example.App".into()), ..by };
            let tag = tag.onto(crate::window::FIXED_DIALOG_TAG);
            let mut p = h.connect_as(TEST_PROMPT_PID);
            let t = h.map_dialog(&mut p, CONSENT_APP_ID, None, &tag, (300, 150));
            let front = if front { t.id } else { behind.id };
            assert_eq!(h.state.focused, Some(front), "typed on: {typed_on}, asked: {asked}");
        }
    }

    #[test]
    fn the_administrators_box_takes_the_keyboard_only_for_the_program_in_front() {
        type Client<'a> = &'a dyn Fn(&mut Harness) -> TestClient;
        type Then<'a> = &'a dyn Fn(&mut Harness, &mut TestClient, Toplevel);
        let terminal = std::process::id() as i32;
        // Started from the terminal, as its command is from it. Every test shares the launches,
        // and most connect as this process, so the one started here is another.
        let mut started = std::process::Command::new("sh")
            .args(["-c", "sleep 60 & echo $!; wait"])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("sh");
        let mut line = String::new();
        let out = started.stdout.take().expect("its output");
        std::io::BufRead::read_line(&mut std::io::BufReader::new(out), &mut line).expect("a line");
        let command_pid: i32 = line.trim().parse().expect("the command's pid");
        let program_pid = started.id() as i32;
        let program: Client = &|h| h.connect_as(program_pid);
        let flatpak: Client = &|h| h.connect_in_flatpak_as("org.example.App", i32::MAX - 46);
        let drives: Client = &|h| h.connect_as(TEST_DRIVES_PID);
        let other: Client = &|h| h.connect_as(OTHER_APP);
        let stays: Then = &|_, _, _| {};
        let draws: Then = &|h, _, _| {
            let x = h.connect_x11();
            let w = h.map_x11(&x, "app", 400, 300);
            std::mem::forget(x);
            let win = h.state.win_mut(w).expect("the window");
            win.x11_pid = Some(command_pid);
            win.x11_pidfd = crate::hang::process_pidfd(command_pid).ok();
            h.state.set_minimized(w, true);
        };
        fn password(h: &mut Harness, _: &mut TestClient, _: Toplevel) {
            let (mut a, one) = prompt(h, POLKIT);
            h.click_into(&mut a, one);
            tap(h, KEY_D);
            close(h, &mut a, one);
        }
        let unlocked: Then = &|h, c, w| {
            close(h, c, w);
            password(h, c, w);
        };
        let started_and_closed: Then = &|h, c, w| {
            let turns = h.state.turns.count();
            crate::mapfocus::grant(program_pid, turns);
            let launch = crate::mapfocus::take_recorded_launch(&[program_pid], None, None, turns);
            h.state.win_mut(w.id).expect("the window").launch = launch;
            close(h, c, w);
        };
        let picked: Then = &|h, c, w| {
            started_and_closed(h, c, w);
            crate::mapfocus::grant(program_pid, h.state.turns.count());
        };
        fn panel(h: &mut Harness, c: &mut TestClient, w: Toplevel) {
            use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;
            close(h, c, w);
            let (_, layer) = h.map_exclusive_layer_on(c, None, Layer::Overlay);
            tap(h, KEY_ENTER);
            layer.destroy();
            h.roundtrip(c);
        }
        let panel_shut: Then = &|h, c, w| {
            use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;
            close(h, c, w);
            let (_, layer) = h.map_exclusive_layer_on(c, None, Layer::Overlay);
            h.state.input_to_reprise();
            layer.destroy();
            h.roundtrip(c);
        };
        let panel_left: Then = &|h, c, w| {
            panel(h, c, w);
            tap(h, KEY_D);
        };
        let turned: Then = &|h, c, w| {
            close(h, c, w);
            h.state.input_to_reprise();
        };
        let this = Asker::process(started.id());
        let its_command = Asker::process(command_pid as u32);
        let app = Asker { app_id: Some("org.example.App".into()), ..its_command.clone() };
        let applet = Asker::process(TEST_DRIVES_PID as u32);
        let tray = Asker::process(OTHER_APP as u32);
        for (what, client, then, asker, takes) in [
            ("in front", program, stays, &this, true),
            ("in front, its command asks", program, stays, &its_command, true),
            ("minimized", program, &minimize, &this, false),
            ("minimized, its command asks", program, &minimize, &its_command, false),
            ("hidden", program, &crate::activation::tests::hide, &this, false),
            ("closed, still running", program, &close, &this, false),
            ("just started and closed", program, started_and_closed, &this, false),
            ("closed, then picked in the tray", program, picked, &this, true),
            ("picked in its tray panel", other, &panel, &tray, true),
            ("typed on since the pick", other, panel_left, &tray, false),
            ("its panel closed by a click elsewhere", other, panel_shut, &tray, false),
            ("a command without windows", other, &minimize, &its_command, true),
            ("its command, an X11 program, minimized", program, draws, &its_command, false),
            ("a Flatpak in front", flatpak, stays, &app, true),
            ("a Flatpak, minimized", flatpak, &minimize, &app, false),
            ("after another one's password", other, &password, &Asker::process(1), false),
            ("a password, nobody known", other, &password, &Asker::default(), false),
            ("the mount after an unlock", drives, &close, &applet, true),
            ("the mount after two passwords", drives, unlocked, &applet, true),
            ("the mount, Reprise used since", drives, turned, &applet, false),
        ] {
            let mut h = desk();
            let mut shell = h.connect_as(terminal);
            let behind = h.map_toplevel(&mut shell, "terminal", 400, 300);
            let mut c = client(&mut h);
            let w = h.map_toplevel(&mut c, "app", 400, 300);
            h.state.focus_window(w.id);
            tap(&mut h, KEY_D);
            then(&mut h, &mut c, w);
            let stays = h.state.win(w.id).is_some_and(|x| x.mapped && !x.hidden());
            let front = if stays { w.id } else { behind.id };
            assert_eq!(h.state.focused, Some(front), "{what}");
            let mut p = h.connect_as(TEST_PROMPT_PID);
            let tag = asker.onto(crate::window::FIXED_DIALOG_TAG);
            let t = h.map_dialog(&mut p, POLKIT, None, &tag, (300, 150));
            let front = if takes { t.id } else { front };
            assert_eq!(h.state.focused, Some(front), "{what}");
        }
        let command = crate::hang::process_pidfd(command_pid).expect("the command");
        reprisebus::pidfd::signal(&command, libc::SIGTERM).expect("it ends");
        started.wait().expect("and sh with it");
    }

    #[test]
    fn a_box_that_a_device_brings_takes_the_keyboard_only_where_its_program_was_just_used() {
        for (pid, tag) in
            [(TEST_DRIVES_PID, ""), (TEST_BLUETOOTH_PID, crate::window::DEVICE_PROMPT_TAG)]
        {
            for used in [false, true] {
                let mut h = desk();
                let (_c, w) = app(&mut h);
                tap(&mut h, KEY_D);
                let mut p = h.connect_as(pid);
                if used {
                    h.state.pressed_into(Some(&p.server), Default::default());
                }
                let t = h.map_dialog(&mut p, "device", None, tag, (300, 150));
                let front = if used { t.id } else { w.id };
                assert_eq!(h.state.focused, Some(front), "{pid}, used {used}");
            }
        }
    }

    #[test]
    fn a_network_key_box_takes_no_key_once_the_person_turned_from_the_join() {
        type Then = fn(&mut Harness, WindowId);
        let typed: Then = |h, _| tap(h, KEY_D);
        let picked: Then = |h, w| {
            h.state.input_to_reprise();
            h.state.focus_window(w);
        };
        let tray: Then = |h, _| {
            crate::activation::tests::click_tray_item(h, TEST_ASKED_NETWORK_PID);
        };
        let balloon: Then = |h, _| {
            let (events, _heard) = crate::tray::headless(&mut h.state);
            let mut n = crate::tray::Notification::new(8, "Wi-Fi".into(), "x".into());
            n.actions = vec![("default".into(), "Connect".into())];
            n.pid = Some(TEST_ASKED_NETWORK_PID);
            events.emit(crate::tray::TrayEvent::Notify(n));
            h.dispatch();
            h.state.input_to_reprise();
            crate::notifyview::invoke(&mut h.state, 8, "default");
        };
        let password: Then = |h, _| {
            h.state.turns.age_client_input(crate::mapfocus::JUST_TYPED);
            let (mut a, one) = prompt(h, POLKIT);
            tap(h, KEY_D);
            close(h, &mut a, one);
        };
        let volume: Then = |h, _| h.state.input_to_reprise();
        for (what, in_front, then, takes) in [
            ("nothing since", false, &[][..], true),
            ("typed elsewhere", false, &[typed], false),
            ("picked another window", false, &[picked], false),
            ("a pick in the tray, then another window", false, &[tray, picked], false),
            ("a connection picked in the tray", false, &[typed, tray], true),
            ("a click on the balloon that offers one", false, &[typed, balloon], true),
            ("a password for the join", false, &[password], true),
            ("typed elsewhere, then a password", false, &[typed, password], false),
            ("a volume key over the network list", true, &[volume], true),
        ] {
            let mut h = desk();
            let mut net = h.connect_as(TEST_NETWORK_PID);
            let list = h.map_toplevel(&mut net, "reprise.network", 300, 200);
            let (_c, w) = h.client("app", 400, 300);
            h.state.set_on_top(w.id, true);
            h.state.focus_window(if in_front { list.id } else { w.id });
            let tag = format!("{} password-box", crate::window::DEVICE_PROMPT_TAG);
            let mut agent = h.connect_as(TEST_NETAGENT_PID);
            h.state.turns.picked_for(TEST_NETAGENT_PID);
            let first = h.map_dialog(&mut agent, "reprise.netagent", None, &tag, (300, 150));
            assert_eq!(h.state.focused, Some(first.id), "{what}: the first box");
            tap(&mut h, KEY_ENTER);
            close(&mut h, &mut agent, first);
            for step in then {
                step(&mut h, w.id);
            }
            let front = h.state.focused;
            crate::harness::clock::advance(crate::mapfocus::HANDOVER);
            let again = h.map_dialog(&mut agent, "reprise.netagent", None, &tag, (300, 150));
            assert_eq!(h.state.focused, if takes { Some(again.id) } else { front }, "{what}");
            if takes {
                continue;
            }
            assert!(h.state.win(again.id).unwrap().attention.is_some(), "{what}");
            assert!(above(&h, again.id, w.id), "{what}: on top");
            h.roundtrip(&mut agent);
            let heard = agent.side.keys.len();
            tap(&mut h, KEY_ENTER);
            h.roundtrip(&mut agent);
            assert_eq!(agent.side.keys.len(), heard, "{what}");
            h.click_into(&mut agent, again);
        }
    }

    /// A box about a file process `by` handed over.
    fn file_box(h: &mut Harness, by: u32) -> (TestClient, Toplevel) {
        let mut p = h.connect_as(TEST_PROMPT_PID);
        let tag = Asker::process(by).onto(crate::window::FIXED_DIALOG_TAG);
        let t = h.map_dialog(&mut p, CONSENT_APP_ID, None, &tag, (300, 150));
        (p, t)
    }

    fn tap(h: &mut Harness, code: u32) {
        key(h, code, true);
        key(h, code, false);
    }

    /// The box that password agent `p` opens for `asker`.
    fn admin_box(h: &mut Harness, p: &mut TestClient, asker: i32) -> Toplevel {
        let tag = reprisebus::tagmark::PASSWORD.onto(&Asker::process(asker as u32).onto(""));
        h.map_dialog(p, POLKIT, None, &tag, (300, 150))
    }

    /// Lets a foreign prompt `b` hear keys at once.
    fn open_arm(h: &mut Harness, b: Toplevel) {
        if let Some(arm) = h.state.keyring_grant.arm_of(b.id) {
            arm.focused(std::time::Instant::now() - reprisekit::controls::form::CONSENT_ARM);
        }
    }

    /// Whether a window that process `pid` opens now has the keyboard.
    fn opens_in_front(h: &mut Harness, pid: i32) -> bool {
        let mut c = h.connect_as(pid);
        let w = h.map_toplevel(&mut c, "started", 400, 300);
        h.state.focused == Some(w.id)
    }

    #[test]
    fn a_password_is_no_turn_against_the_start_that_asks_for_it() {
        use crate::mapfocus::{LAUNCH_GRACE, age_starts, grant};
        // Every test shares the launches, so no other one names these processes.
        const STARTED: i32 = i32::MAX - 6101;
        const TOO: i32 = i32::MAX - 6102;
        const UNASKED: i32 = i32::MAX - 6103;
        const AGENT: i32 = TEST_PROMPT_PID;
        const KEYRING: i32 = TEST_PROMPTER_PID;
        const LISTED: i32 = TEST_LISTED_PROMPT_PID;
        type During = fn(&mut Harness, &mut TestClient, Toplevel, WindowId);
        type After = fn(&mut Harness);
        fn age(by: std::time::Duration) {
            age_starts(|l| l.pid == Some(STARTED), by);
        }
        fn picked_and_typed(h: &mut Harness, p: &mut TestClient, b: Toplevel, _: WindowId) {
            h.state.focus_window(b.id);
            open_arm(h, b);
            h.click_into(p, b);
            tap(h, KEY_ENTER);
        }
        let at_once: After = |_| {};
        let later: After = |_| age(LAUNCH_GRACE * 2 / 3);
        let too_late: After = |_| age(LAUNCH_GRACE);
        let types_on: After = |h| tap(h, KEY_D);
        let typed: During = |h, _, _, _| tap(h, KEY_D);
        let typed_late: During = |h, _, _, _| {
            age(LAUNCH_GRACE * 2 / 3);
            tap(h, KEY_D);
        };
        let sent: During = |h, _, _, _| {
            tap(h, KEY_D);
            tap(h, KEY_ENTER);
        };
        let clicked: During = |h, p, b, _| h.click_into(p, b);
        let away_and_back: During = |h, p, b, editor| {
            let (x, y) = h.centre(editor);
            h.click(x - 300.0, y);
            assert_eq!(h.state.focused, Some(editor));
            picked_and_typed(h, p, b, editor);
        };
        let wrong_then_right: During = |h, _, b, _| {
            tap(h, KEY_D);
            tap(h, KEY_ENTER);
            h.state.set_tag(b.id, &Asker::process(STARTED as u32).onto(""));
            age(LAUNCH_GRACE * 2 / 3);
            tap(h, KEY_D);
        };
        let withdrawn: During = |h, _, b, _| {
            tap(h, KEY_D);
            h.state.set_tag(b.id, reprisebus::tagmark::WITHDRAWN);
        };
        let by_a_program: During = |h, _, _, _| {
            h.from(InputSource::Other, |s| {
                s.handle_key((KEY_ENTER + 8).into(), true, InputTime::now());
            });
        };
        let another_opens: During = |h, p, _, _| {
            tap(h, KEY_D);
            let mut c = h.connect_as(TOO);
            h.map_toplevel(&mut c, "started", 400, 300);
            tap(h, KEY_D);
            h.roundtrip(&mut c);
            h.roundtrip(p);
            assert_eq!((c.side.keys.len(), p.side.keys.len()), (0, 4), "under the box");
            tap(h, KEY_ENTER);
        };
        let two_starts = || {
            let mut h = desk();
            let (e, editor) = h.client("editor", 800, 600);
            tap(&mut h, KEY_D);
            h.state.input_to_reprise();
            for started in [STARTED, TOO] {
                grant(started, h.state.turns.count());
            }
            (h, e, editor)
        };
        for (what, agent, asker, during, after, pid, front) in [
            ("typed", AGENT, STARTED, typed, at_once, STARTED, true),
            ("Cancel clicked", AGENT, STARTED, clicked, at_once, STARTED, true),
            ("a wrong one first", AGENT, STARTED, wrong_then_right, at_once, STARTED, true),
            ("late each time", AGENT, STARTED, typed_late, later, STARTED, true),
            ("too late", AGENT, STARTED, typed, too_late, STARTED, false),
            ("typed for another start", AGENT, TOO, typed, at_once, STARTED, false),
            ("a program nobody started", AGENT, UNASKED, typed, at_once, UNASKED, false),
            ("not the agent", OTHER_APP, STARTED, picked_and_typed, at_once, STARTED, false),
            ("a click away", AGENT, STARTED, away_and_back, at_once, STARTED, false),
            ("half typed", AGENT, STARTED, withdrawn, at_once, STARTED, false),
            ("by a program", AGENT, STARTED, by_a_program, at_once, STARTED, false),
            ("typed on in the editor", AGENT, STARTED, typed, types_on, STARTED, false),
            ("keyring", KEYRING, UNASKED, sent, at_once, STARTED, true),
            ("keyring, the other start", KEYRING, UNASKED, sent, at_once, TOO, true),
            ("keyring, Cancel clicked", KEYRING, UNASKED, clicked, at_once, STARTED, true),
            ("keyring, 30 s anew", KEYRING, UNASKED, sent, later, STARTED, true),
            ("keyring, too late", KEYRING, UNASKED, sent, too_late, STARTED, false),
            ("keyring, one opens", KEYRING, UNASKED, another_opens, at_once, STARTED, true),
            ("keyring, a click away", KEYRING, UNASKED, away_and_back, at_once, STARTED, false),
            ("keyring, half typed", KEYRING, UNASKED, typed, at_once, STARTED, false),
            ("keyring, by a program", KEYRING, UNASKED, by_a_program, at_once, STARTED, false),
            ("keyring, typed on", KEYRING, UNASKED, sent, types_on, STARTED, false),
            ("listed", LISTED, UNASKED, sent, at_once, STARTED, true),
        ] {
            let (mut h, _e, editor) = two_starts();
            age(LAUNCH_GRACE * 2 / 3);
            let mut p = h.connect_as(agent);
            let b = match agent {
                KEYRING | LISTED => h.map_modal_of(&mut p, "asks", None, (300, 150)),
                _ => admin_box(&mut h, &mut p, asker),
            };
            open_arm(&mut h, b);
            during(&mut h, &mut p, b, editor.id);
            close(&mut h, &mut p, b);
            after(&mut h);
            assert_eq!(opens_in_front(&mut h, pid), front, "{what}");
        }
        for (next, takes) in [(STARTED, true), (UNASKED, false)] {
            let (mut h, _e, editor) = two_starts();
            let mut p = h.connect_as(AGENT);
            let b = admin_box(&mut h, &mut p, STARTED);
            tap(&mut h, KEY_ENTER);
            close(&mut h, &mut p, b);
            let b = admin_box(&mut h, &mut p, next);
            let front = if takes { b.id } else { editor.id };
            assert_eq!(h.state.focused, Some(front), "its next box at once, same program: {takes}");
        }
        for turned in [false, true] {
            let mut h = desk();
            let _e = h.client("editor", 800, 600);
            grant(STARTED, crate::activation::LOGIN_TURNS);
            let mut p = h.connect_as(AGENT);
            let b = admin_box(&mut h, &mut p, STARTED);
            if turned {
                tap(&mut h, KEY_D);
            }
            close(&mut h, &mut p, b);
            assert_eq!(opens_in_front(&mut h, STARTED), !turned, "at login, typed: {turned}");
        }
    }

    #[test]
    fn a_prompt_that_waited_behind_another_takes_no_key_of_another_window_either() {
        type Leave = fn(&mut Harness, &mut TestClient, Toplevel, WindowId);
        let ways: [(&str, Leave); 3] = [
            ("withdrawn while the person types elsewhere", |h, a, one, w| {
                h.state.focus_window(w);
                tap(h, KEY_D);
                close(h, a, one);
            }),
            ("answered", |h, a, one, _| {
                tap(h, KEY_ENTER);
                close(h, a, one);
            }),
            ("minimized", |h, _, one, _| {
                tap(h, KEY_D);
                h.state.set_minimized(one.id, true);
                h.dispatch();
            }),
        ];
        let front = std::process::id();
        let boxes = [CONSENT_APP_ID, POLKIT].map(|id| ways.map(|(way, leave)| (id, way, leave)));
        for (id, way, leave) in boxes.into_iter().flatten() {
            for (by, another) in [(1, false), (1, true), (front, false)] {
                let what = format!("{id} {way}, by {by}, another prompt: {another}");
                let mut h = desk();
                let (_c, w) = app(&mut h);
                let mut a = h.connect_as(TEST_DRIVES_PID);
                let one = h.map_toplevel(&mut a, DRIVES, 300, 150);
                let (mut p, t) = match id {
                    POLKIT => password_box(&mut h, &Asker::process(by)),
                    _ => file_box(&mut h, by),
                };
                let two = another.then(|| password_box(&mut h, &Asker::process(front)));
                assert_eq!(h.state.focused, Some(one.id), "{what}");
                leave(&mut h, &mut a, one, w.id);
                h.roundtrip(&mut p);
                let elsewhere = two.map_or(w.id, |(_, two)| two.id);
                let next = if by == front { t.id } else { elsewhere };
                assert_eq!(h.state.focused, Some(next), "{what}");
                assert_eq!(p.side.enters, usize::from(by == front), "{what}");
                let lit = h.state.win(t.id).unwrap().attention.is_some();
                assert_eq!(lit, by != front, "{what}");
                assert!(above(&h, t.id, w.id), "{what}");
            }
        }
    }

    #[test]
    fn a_file_box_nobody_picked_holds_up_no_prompt() {
        let mut h = desk();
        let (_c, w) = app(&mut h);
        tap(&mut h, KEY_D);
        let (_p, t) = file_box(&mut h, 1);
        let front = Asker::process(std::process::id());
        let (_a, one) = password_box(&mut h, &front);
        assert_eq!(h.state.focused, Some(one.id));
        assert!(above(&h, one.id, t.id), "nobody types into a box out of sight");
        let (_b, two) = password_box(&mut h, &front);
        h.state.focus_window(w.id);
        h.dispatch();
        assert_eq!(h.state.focused, Some(w.id), "the first is still open");
        h.state.set_minimized(one.id, true);
        h.dispatch();
        assert_eq!(h.state.focused, Some(two.id));
        assert!(h.state.win(t.id).unwrap().keyboard_seq.is_none());
    }

    #[test]
    fn a_prompt_lies_over_the_mini_views_with_what_it_opens_while_it_has_the_keyboard() {
        let mut h = desk();
        let (_c, w) = app(&mut h);
        let (mut a, one) = prompt(&mut h, POLKIT);
        let list = h.map_modal(&mut a, POLKIT, one, (200, 100));
        assert_eq!(stacked(&h), [one.id, list.id]);
        h.state.focus_window(w.id);
        assert!(stacked(&h).is_empty(), "left open, it stands among the windows");
    }

    #[test]
    fn a_prompt_with_the_keyboard_lies_over_the_desktops_own_boxes() {
        let mut h = desk();
        let (_c, w) = app(&mut h);
        let (mut a, one) = prompt(&mut h, POLKIT);
        let over = |h: &Harness| {
            let trees = h.state.scene.children(h.state.layers.menu);
            let at = |t: TreeId| trees.iter().position(|&n| n == t.node());
            at(h.state.win(one.id).unwrap().tree) > at(h.state.dialogs.views[0].tree)
        };
        let failed = crate::dialog::Dialog::error("App", "It did not start.".into());
        h.state.open_dialog_behind(failed);
        assert_eq!(h.state.focused, Some(one.id));
        assert!(over(&h), "a box that opens by itself");
        h.state.raise_dialog(0);
        assert_eq!(h.state.focused, None);
        assert!(!over(&h));
        let menu = h.state.scene.tree_create(h.state.layers.menu);
        h.click_into(&mut a, one);
        assert!(over(&h), "clicked");
        assert_eq!(h.state.scene.children(h.state.layers.menu).last(), Some(&menu.node()));
        h.state.focus_window(w.id);
        assert!(!over(&h), "left open, it stands among the windows");
        h.state.focus_window(one.id);
        h.state.dismiss_dialog();
        assert_eq!(stacked(&h), [one.id], "the last box closed");
    }

    #[test]
    fn a_file_box_under_a_full_screen_window_shows_as_that_leaves_full_screen() {
        let mut h = desk();
        let (_c, w) = app(&mut h);
        h.state.set_fullscreen(w.id, true);
        h.dispatch();
        tap(&mut h, KEY_D);
        let (_p, t) = file_box(&mut h, 1);
        let at = |h: &Harness| {
            let r = h.state.win(t.id).unwrap().frame_rect();
            let mid = (r.x + r.width / 2, r.y + r.height / 2);
            match h.state.scene_hit((f64::from(mid.0), f64::from(mid.1)).into()) {
                crate::input::Hit::Surface { window, .. } => window,
                _ => None,
            }
        };
        assert_eq!(at(&h), Some(w.id));
        h.state.set_fullscreen(w.id, false);
        h.dispatch();
        assert_eq!(at(&h), Some(t.id));
        assert_eq!(h.state.focused, Some(w.id));
        assert!(h.state.win(t.id).unwrap().attention.is_some());
    }

    #[test]
    fn a_file_box_over_its_programs_window_lights_that_windows_button_until_it_is_picked() {
        let mut h = desk();
        let mut p = h.connect_as(TEST_PROMPT_PID);
        let home = h.map_toplevel(&mut p, "app", 400, 300);
        let (_c, w) = app(&mut h);
        h.state.focus_window(w.id);
        tap(&mut h, KEY_D);
        let tag = Asker::process(1).onto(crate::window::FIXED_DIALOG_TAG);
        let t = h.map_dialog(&mut p, CONSENT_APP_ID, Some(home), &tag, (300, 150));
        let lit = |h: &Harness| h.state.win(home.id).unwrap().attention.is_some();
        assert_eq!(h.state.focused, Some(w.id));
        assert!(lit(&h));
        h.click_into(&mut p, t);
        assert!(!lit(&h));
    }
}
