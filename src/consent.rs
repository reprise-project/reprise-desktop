//! Input and the consent prompts: the portal's prompt windows (`Window::consent`), and the location
//! prompt and the session-end box, consent forms ([`Form::set_consent`]). An app's RemoteDesktop
//! session reaches one only where [`State::app_may_answer`] lets it, and else a notice at the prompt
//! says so ([`crate::promptnotice`]); the area overlay and colour picker a program asked for count
//! as prompts such a session may always cancel.
//! The keyring prompt a grant gave the keyboard is armed too ([`crate::mapfocus::KeyringGrant`]).

use std::time::Instant;

use reprisekit::controls::form::{Arm, Form};
use smithay::reexports::wayland_server::Resource;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, SERIAL_COUNTER};

use crate::compositor::State;
use crate::input::Hit;
use crate::inputproto::{AppSession, InputSource};
use crate::keyroute::KeyRoute;
use crate::promptnotice::{self, At};
use crate::window::WindowId;

impl State {
    /// An app's RemoteDesktop session makes the input being handled.
    pub(crate) fn app_input(&self) -> bool {
        self.inputproto.source == InputSource::App
    }

    /// Whether the app's session the input being handled is from may answer the prompt at `at`: the
    /// person let it answer prompts, the prompt is no remote control or input capture one, and
    /// the app it asks for is known and another. Asked at each press, so it holds for a session
    /// that started, and a right that went, while the prompt was up.
    fn app_may_answer(&self, at: At) -> bool {
        let asker = match at {
            At::Window(w) => {
                (self.prompt_pid(w)).and_then(|pid| self.inputproto.permission_asker(pid))
            }
            // Nothing tells which program asked for the session's end.
            At::Dialog(id) => (self.dialogs.views.iter().find(|v| v.id == id))
                .and_then(|v| crate::location::asker(&v.dialog)),
            At::Pick => (self.panels.region.as_ref()).map_or_else(
                || self.panels.colorpick.as_ref()?.asker_app(),
                |v| v.asker_app(),
            ),
        };
        (self.inputproto.answering_app())
            .zip(asker.filter(|a| !a.is_empty()))
            .is_some_and(|(app, asker)| !app.eq_ignore_ascii_case(asker))
    }

    /// Window `w` became a prompt unless it `was` one: while it has the keyboard, its enter counts
    /// from now, so a press another program heard before does not count against it.
    pub(crate) fn note_prompt_became(&mut self, w: WindowId, was: bool) {
        if !was && self.prompt_window(w) {
            self.keyboard_turn
                .restart_window(w, SERIAL_COUNTER.next_serial());
        }
    }

    /// Whether window `w` may hold a prompt that arms when the keyboard enters it: a portal
    /// prompt, the keyring prompt a grant focused, or one [`crate::mapfocus::arms_on_enter`] named
    /// at map.
    pub fn prompt_window(&self, w: WindowId) -> bool {
        self.win(w).is_some_and(|x| x.consent || x.prompt)
            || self.keyring_grant.arm_ref(w).is_some()
    }

    /// Whether `menu`'s grab is refused: a consent form has the keyboard, or a focused prompt of
    /// another program does and `menu`'s client heard no press since the prompt's window took it,
    /// nor took a drop of a drag begun by such a press in the prompt's window.
    pub(crate) fn prompt_bars_menu(&self, menu: &WlSurface) -> bool {
        if self.consent_form_has_keyboard() {
            return true;
        }
        let Some(prompt) = self.focused.filter(|&f| self.prompt_window(f)) else {
            return false;
        };
        let same = |a: Option<&crate::activation::Minter>,
                    b: Option<&crate::activation::Minter>| {
            a.zip(b).is_some_and(|(a, b)| a.same_program(b))
        };
        let holder = self.keyboard_client();
        let held = holder.as_ref().map(|k| self.program_of(k));
        let Some(prompt_program) = (self.win(prompt))
            .and_then(|x| x.wl_client())
            .map(|c| self.program_of(&c.id()))
        else {
            return false;
        };
        let menu_client = menu.client().map(|c| c.id());
        let menu_program = menu_client.as_ref().map(|c| self.program_of(c));
        if same(Some(&prompt_program), menu_program.as_ref()) {
            return false;
        }
        let holds = same(held.as_ref(), Some(&prompt_program));
        let since = self.keyboard_turn.window_since(prompt);
        let pressed_since = (menu_client.zip(since)).is_some_and(|(c, since)| {
            self.last_press.heard_since(&c, since)
                || self.last_press.took_drop_from(&c, prompt, since)
        });
        holds && !pressed_since
    }

    /// Whether the press or key routed to `route` (the client with the keyboard when
    /// `Client`) is for a prompt that waits for the picture after a wake, or that only outputs
    /// a client keeps switched off show.
    fn prompt_awaits_picture(&mut self, route: &KeyRoute) -> bool {
        let waits = crate::wake::awaits_picture(self);
        match route {
            KeyRoute::Client => self.focused.is_some_and(|w| {
                self.prompt_window(w) && (waits || crate::wake::window_unseen(self, w))
            }),
            KeyRoute::Dialog => {
                self.consent_dialog_mut().is_some()
                    && (waits || crate::wake::unseen(self, self.keyboard_dialog_node()))
            }
            _ => false,
        }
    }

    /// The scene node of the dialog with the keyboard.
    fn keyboard_dialog_node(&self) -> Option<reprisescene::NodeId> {
        let holder = self.active_dialog_id();
        let view = (self.dialogs.views.iter()).find(|v| Some(v.id) == holder);
        view.map(|v| v.tree.into())
    }

    /// The outputs showing the dialog with the keyboard.
    fn keyboard_dialog_outputs(&self) -> Vec<smithay::output::Output> {
        (self.keyboard_dialog_node()).map_or_else(Vec::new, |n| self.scene.outputs_of(n))
    }

    /// The outputs showing the prompt with the keyboard, the one a re-arm restarts; None when no
    /// prompt has it.
    pub(crate) fn keyboard_prompt_outputs(&mut self) -> Option<Vec<smithay::output::Output>> {
        if self.consent_dialog_mut().is_some() {
            return Some(self.keyboard_dialog_outputs());
        }
        let w = self.focused.filter(|&w| self.prompt_window(w))?;
        Some(crate::wake::window_outputs(self, w))
    }

    /// Moves each consent form [`crate::wake::unseen`] where it is to an output that is on, where a
    /// short off waits until it was in sight for its arm.
    pub(crate) fn show_consent_forms(&mut self) {
        for i in 0..self.dialogs.views.len() {
            let v = &self.dialogs.views[i];
            let consent = v.dialog.form().is_some_and(|f| f.open_page().is_consent());
            if consent
                && crate::wake::unseen(self, Some(v.tree.into()))
                && let Some(o) = crate::wake::lit_output(self)
            {
                self.move_dialog_to_output(i, o);
                let outputs = self.scene.outputs_of(self.dialogs.views[i].tree);
                crate::wake::prompt_changed(self, outputs, crate::wake::Change::Keyboard);
            }
        }
    }

    /// The arm of the keyring prompt a grant focused, while it holds the keyboard.
    fn keyring_arm(&mut self) -> Option<&mut Arm> {
        let w = self.focused?;
        self.keyring_grant.arm_of(w)
    }

    /// The keyboard just moved to the window of `surface`: a keyring prompt a grant focused starts
    /// its arm again.
    pub fn follow_keyring_keyboard(&mut self, surface: Option<&WlSurface>) {
        let Some(w) = surface.and_then(|s| self.window_for_surface(s)) else {
            return;
        };
        if let Some(arm) = self.keyring_grant.arm_of(w) {
            arm.focused(Instant::now());
        }
    }

    /// Whether the dialog with the keyboard shows a consent form.
    pub(crate) fn consent_form_has_keyboard(&self) -> bool {
        let id = self.active_dialog_id();
        (self.dialogs.views.iter()).any(|v| {
            Some(v.id) == id && v.dialog.form().is_some_and(|f| f.open_page().is_consent())
        })
    }

    /// The consent form of the dialog with the keyboard.
    fn consent_dialog_mut(&mut self) -> Option<&mut Form> {
        let id = self.active_dialog_id()?;
        let v = self.dialogs.views.iter_mut().find(|v| v.id == id)?;
        Some(v.dialog.form_mut()?.open_page_mut()).filter(|f| f.is_consent())
    }

    /// Whether the key or text being typed, an app's RemoteDesktop session's, stays away from the
    /// consent prompt `route` takes it to: one the session may not answer, which then says why,
    /// or one waiting for the picture after a wake.
    pub fn consent_refuses_text(&mut self, route: &KeyRoute) -> bool {
        let at = match route {
            _ if !self.app_input() => None,
            KeyRoute::Client => (self
                .focused
                .filter(|&w| self.win(w).is_some_and(|w| w.consent)))
            .map(At::Window),
            KeyRoute::Dialog => (self
                .active_dialog_id()
                .filter(|_| self.consent_form_has_keyboard()))
            .map(At::Dialog),
            _ => None,
        };
        let Some(at) = at else {
            return false;
        };
        if self.app_may_answer(at) {
            return self.prompt_awaits_picture(route);
        }
        promptnotice::show(self, at);
        true
    }

    /// The consent prompt a press of an app's RemoteDesktop session at `pos` stays away from.
    fn app_refused_at(&self, pos: Point<f64, Logical>) -> Option<At> {
        if !self.app_input() {
            return None;
        }
        let at = match self.scene_hit(pos) {
            Hit::Surface {
                window: Some(w), ..
            }
            | Hit::Frame { window: w, .. } => self
                .win(w)
                .is_some_and(|x| x.consent)
                .then_some(At::Window(w)),
            Hit::Dialog { index, .. } => (self.dialogs.views.get(index))
                .filter(|v| v.dialog.form().is_some_and(|f| f.open_page().is_consent()))
                .map(|v| At::Dialog(v.id)),
            _ => None,
        };
        at.filter(|&at| !self.app_may_answer(at))
    }

    /// Whether an app's RemoteDesktop session's button or key stays away from the area overlay
    /// or colour picker a program asked for: only one that `cancels` reaches them, unless the
    /// session may answer them.
    pub fn consent_refuses_pick(&self, cancels: bool) -> bool {
        let region = self.panels.region.as_ref().is_some_and(|v| v.asked());
        let colour = self.panels.colorpick.as_ref().is_some_and(|v| v.asked());
        self.app_input() && !cancels && (region || colour) && !self.app_may_answer(At::Pick)
    }

    /// Whether key `code`, pressed or released and routed to `route`, stays away from a consent
    /// prompt: an app's RemoteDesktop session's key, a press for a prompt waiting for the picture
    /// after a wake, or one the location prompt's or the keyring prompt's arm delay refuses. A
    /// release always reaches the prompt's gate.
    pub fn consent_refuses_key(&mut self, route: &KeyRoute, code: u32, pressed: bool) -> bool {
        if !pressed {
            if let Some(f) = self.consent_dialog_mut() {
                f.consent_key_up(code);
            }
            if let Some(arm) = self.keyring_arm() {
                arm.key_up(code);
            }
            return false;
        }
        if self.consent_refuses_text(route) || self.prompt_awaits_picture(route) {
            return true;
        }
        if *route == KeyRoute::Client
            && (self.keyring_arm()).is_some_and(|a| !a.key(code, Instant::now()))
        {
            return true;
        }
        *route == KeyRoute::Dialog
            && (self.consent_dialog_mut()).is_some_and(|f| !f.consent_key(code, Instant::now()))
    }

    /// Whether a press at `pos` stays away from a consent prompt whoever makes it: one on a prompt
    /// waiting for the picture after a wake, or one the location prompt's or the keyring prompt's
    /// arm delay refuses.
    pub fn consent_refuses_press(&self, pos: Point<f64, Logical>) -> bool {
        let waits = crate::wake::awaits_picture(self);
        let keyring_shut = |w| {
            self.focused == Some(w)
                && (self.keyring_grant.arm_ref(w)).is_some_and(|arm| !arm.press(Instant::now()))
        };
        match self.scene_hit(pos) {
            Hit::Surface {
                window: Some(w), ..
            } => {
                let unseen = || waits || crate::wake::window_unseen(self, w);
                keyring_shut(w)
                    || self.prompt_window(w) && (unseen() || self.aim_lost(At::Window(w)))
            }
            Hit::Dialog { index, .. } => {
                let view = self.dialogs.views.get(index);
                let form = view
                    .and_then(|v| Some(v.dialog.form()?.open_page()))
                    .filter(|f| f.is_consent());
                // A press that gives the prompt the keyboard is a focus gain, refused as one.
                let gains = view.map(|v| v.id) != self.active_dialog_id();
                let unseen = || {
                    crate::wake::unseen(self, view.map(|v| v.tree.into()))
                        || view.is_some_and(|v| self.aim_lost(At::Dialog(v.id)))
                };
                form.is_some_and(|f| gains || waits || unseen() || !f.consent_press(Instant::now()))
            }
            _ => false,
        }
    }

    /// Whether text typed as a whole (an emoji pick, a remote client's text or Unicode key) stays
    /// away from the keyring prompt a grant focused, as a key does while its arm is shut.
    pub fn keyring_refuses_text(&mut self) -> bool {
        (self.keyring_arm()).is_some_and(|a| !a.key(0, Instant::now()))
    }

    /// Whether a drag's drop on `surface` stays away from it: the keyring prompt a grant gave the
    /// keyboard, while its arm is shut.
    pub fn keyring_refuses_drop(&self, surface: &WlSurface) -> bool {
        let w = self.window_for_surface(&crate::constraint::root_of(surface));
        w.and_then(|w| self.keyring_grant.arm_ref(w))
            .is_some_and(|arm| !arm.is_open(Instant::now()))
    }

    /// [`State::consent_refuses_press`] for a button, finger or tablet tip going down at `pos`. A
    /// refused one still gives the prompt the keyboard, unless an app's session made it.
    pub fn consent_refuses_down(&mut self, pos: Point<f64, Logical>) -> bool {
        if let Some(at) = self.app_refused_at(pos) {
            promptnotice::show(self, at);
            return true;
        }
        if let Hit::Dialog { index, .. } = self.scene_hit(pos)
            && let Some(v) = self.dialogs.views.get(index)
            && v.dialog.form().is_some_and(|f| f.open_page().is_consent())
            && Some(v.id) != self.active_dialog_id()
        {
            self.raise_dialog(index);
            if !self.second_press()
                && let Some(arm) = self.consent_dialog_mut().and_then(Form::arm_mut)
            {
                arm.clicked_in(Instant::now());
            }
            return self.consent_refuses_press(pos);
        }
        if let Hit::Surface {
            window: Some(w),
            surface,
            ..
        } = self.scene_hit(pos)
            && self.focused != Some(w)
            && (self.keyring_grant.arm_ref(w).is_some()
                || self.prompt_window(w) && self.aimed_before(w))
        {
            self.focus_for_press(&surface, Some(w));
            return true;
        }
        self.consent_refuses_press(pos)
    }

    /// Whether the press being handled is the second of a double click, wherever the first went:
    /// that one may have closed what covered the prompt.
    fn second_press(&self) -> bool {
        (self.turns).press_follows(self.double_click(), Instant::now())
    }

    fn double_click(&self) -> std::time::Duration {
        std::time::Duration::from_millis(self.config.theme.metrics.double_click_ms.max(0) as u64)
    }

    /// Whether the press being handled on `w` may have been aimed at what was there before it.
    fn aimed_before(&self, w: WindowId) -> bool {
        let up = self.win(w).and_then(|x| x.mapped_at);
        self.second_press()
            || up.is_some_and(|at| at.elapsed() < reprisekit::controls::form::CONSENT_ARM)
            || self.aim_lost(At::Window(w))
    }

    /// Whether the press being handled may have been aimed at something other than `what`: that
    /// came under the pointer, or a program moved it, just now. A reader's press names its spot.
    fn aim_lost(&self, what: At) -> bool {
        if self.access.click_at.is_some() {
            return false;
        }
        let arm = reprisekit::controls::form::CONSENT_ARM;
        let within = if self.second_press() {
            arm.max(self.double_click())
        } else {
            arm
        };
        let presser = self.inputproto.session;
        (self.pointers.slid).is_some_and(|(w, at)| w == what && at.elapsed() < within)
            || (self.pointers.led.iter())
                .any(|&(by, at)| (by.is_none() || by != presser) && at.elapsed() < within)
    }

    /// A program moved the pointer: app session `by`, whose own presses go with its moves, or None
    /// for one that no press goes with.
    pub(crate) fn note_led(&mut self, by: Option<AppSession>) {
        let kept = reprisekit::controls::form::CONSENT_ARM.max(self.double_click());
        let led = &mut self.pointers.led;
        led.retain(|&(b, at)| b != by && at.elapsed() < kept);
        led.push((by, Instant::now()));
    }

    /// [`State::note_led`] when the input being handled is an app's session's.
    pub(crate) fn note_app_led(&mut self) {
        if self.app_input() {
            self.note_led(self.inputproto.session);
        }
    }

    /// [`State::consent_refuses_down`] for button `button` going down or up at `pos`; a refused
    /// press's release stays away too.
    pub fn consent_refuses_button(
        &mut self,
        button: u32,
        pressed: bool,
        pos: Point<f64, Logical>,
    ) -> bool {
        if !pressed {
            let held = &mut self.inputproto.consent_held;
            let refused = held.contains(&button);
            held.retain(|&b| b != button);
            return refused;
        }
        let refused = self.consent_refuses_down(pos);
        if refused {
            self.inputproto.consent_held.push(button);
        }
        refused
    }

    /// The picture came back after a wake or a return to the seat (`wake`), or the desktop
    /// unlocked: a prompt with the keyboard starts its arm delay again, so input sent blind
    /// answers nothing. A prompt window ([`State::prompt_window`]) hears it as a
    /// `wl_keyboard.leave` and `enter` on its own surface, its xdg popups and every menu grab
    /// closed first; no other window hears a keyboard event.
    pub fn rearm_consent(&mut self) {
        crate::wake::keyboard_moved(self);
        if let Some(f) = self.consent_dialog_mut() {
            f.consent_focused(Instant::now());
        }
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let Some(focus) = keyboard.current_focus() else {
            return;
        };
        let own = self.window_for_surface(&focus);
        let root = (self.popups.find_popup(&focus))
            .and_then(|k| smithay::desktop::find_popup_root_surface(&k).ok());
        let window = own.or_else(|| root.as_ref().and_then(|r| self.window_for_surface(r)));
        if !window.is_some_and(|w| self.prompt_window(w)) {
            return;
        }
        let surface = root.filter(|_| own.is_none()).unwrap_or(focus);
        self.flush_motion();
        crate::wake::rearming(self, |state| {
            // Every menu grab closes, so none a drag holds takes the keyboard at its end; the
            // window's popups close too, as the lock ends a grab, not the menu.
            crate::popupgrab::dismiss(state);
            crate::popupgrab::close_on(&surface, |_| true);
            // The enter below counts afresh against other programs' menus, as after a withhold.
            state.keyboard_turn.forget_window();
            for to in [Some(surface.clone()), None, Some(surface)] {
                keyboard.set_focus(state, to, SERIAL_COUNTER.next_serial());
            }
        });
    }

    /// Start the arm delay of the consent form the keyboard just moved to; runs after every
    /// change of the dialog with the keyboard.
    pub fn follow_consent_keyboard(&mut self) {
        let holder = self.active_dialog_id();
        if holder == self.dialogs.keyboard_holder {
            return;
        }
        self.dialogs.keyboard_holder = holder;
        crate::wake::keyboard_moved(self);
        if let Some(f) = self.consent_dialog_mut() {
            f.consent_focused(Instant::now());
            if crate::wake::unseen(self, self.keyboard_dialog_node())
                && let Some(o) = crate::wake::lit_output(self)
                && let Some(i) = holder.and_then(|id| self.dialog_index(id))
            {
                self.move_dialog_to_output(i, o);
            }
            let outputs = self.keyboard_dialog_outputs();
            crate::wake::prompt_changed(self, outputs, crate::wake::Change::Keyboard);
        }
    }
}

#[cfg(test)]
pub(crate) mod answering;

#[cfg(test)]
pub(crate) mod tests {
    use std::time::Instant;

    use reprisekit::controls::form::CONSENT_ARM;
    use smithay::backend::input::{ButtonState, InputTime};
    use smithay::utils::{Logical, Point, SERIAL_COUNTER};

    use crate::harness::{FocusHeard, Harness, TestClient, Toplevel};
    use crate::inputproto::InputSource;

    const KEY_ESC: u32 = 1;
    const KEY_A: u32 = 30;
    const KEY_ENTER: u32 = 28;
    const LEFT: u32 = 0x110;

    /// A consent prompt mapped with the keyboard, and a plain window of another client.
    pub(crate) fn prompt_and_window(
        h: &mut Harness,
    ) -> ((TestClient, Toplevel), (TestClient, Toplevel)) {
        h.output("o", 800, 600);
        let mut c = h.connect();
        let app = h.map_toplevel(&mut c, "app", 300, 150);
        let mut p = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
        let prompt = h.map_toplevel(&mut p, crate::mapfocus::CONSENT_APP_ID, 300, 150);
        assert_eq!(
            h.state.focused,
            Some(prompt.id),
            "the prompt has the keyboard"
        );
        ((p, prompt), (c, app))
    }

    pub(crate) fn tap(h: &mut Harness, source: InputSource, code: u32) {
        for down in [true, false] {
            h.from(source, |s| {
                s.handle_key((code + 8).into(), down, InputTime::now())
            });
        }
    }

    pub(crate) fn middle(h: &Harness, t: &Toplevel) -> Point<f64, Logical> {
        let r = h.state.win(t.id).unwrap().frame_rect();
        Point::from((f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2)))
    }

    pub(crate) fn click(h: &mut Harness, source: InputSource, t: &Toplevel) {
        let at = middle(h, t);
        h.from(source, |s| {
            s.pointer_to(at, InputTime::now());
            s.settle_pointer();
        });
        for down in [ButtonState::Pressed, ButtonState::Released] {
            h.from(source, |s| s.handle_button(LEFT, down, InputTime::now()));
        }
    }

    #[test]
    fn an_apps_remote_keys_never_reach_a_consent_prompt() {
        let mut h = Harness::new();
        let ((mut p, _), (mut c, app)) = prompt_and_window(&mut h);
        tap(&mut h, InputSource::App, KEY_A);
        h.roundtrip(&mut p);
        assert_eq!(p.side.keys, [], "an app's session types nothing");
        tap(&mut h, InputSource::Remote, KEY_A);
        h.roundtrip(&mut p);
        assert_eq!(
            p.side.keys,
            [(KEY_A, true), (KEY_A, false)],
            "the remote desktop server's viewer types"
        );
        h.state.focus_window(app.id);
        tap(&mut h, InputSource::App, KEY_A);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.keys,
            [(KEY_A, true), (KEY_A, false)],
            "an app's session still types into a plain window"
        );
    }

    #[test]
    fn an_apps_remote_clicks_never_reach_a_consent_prompt() {
        let mut h = Harness::new();
        let ((mut p, prompt), _) = prompt_and_window(&mut h);
        click(&mut h, InputSource::App, &prompt);
        h.roundtrip(&mut p);
        assert_eq!(p.side.buttons, [], "an app's session clicks nothing");
        crate::harness::clock::advance(CONSENT_ARM);
        click(&mut h, InputSource::Remote, &prompt);
        h.roundtrip(&mut p);
        assert_eq!(
            p.side.buttons,
            [(LEFT, true), (LEFT, false)],
            "the remote desktop server's viewer clicks"
        );
    }

    #[test]
    fn a_click_meant_for_what_was_there_before_a_prompt_only_gives_it_the_keyboard() {
        for (what, new, double, heard) in [
            ("a click on a box that is up", false, false, 2),
            ("a click as it opens", true, false, 0),
            ("the second of a double click", false, true, 0),
        ] {
            let mut h = Harness::new();
            let ((mut p, prompt), (_c, app)) = prompt_and_window(&mut h);
            h.state.focus_window(app.id);
            if !new {
                h.state.win_mut(prompt.id).unwrap().mapped_at =
                    Instant::now().checked_sub(CONSENT_ARM);
            }
            if double {
                h.click(5.0, 5.0);
            }
            click(&mut h, InputSource::Physical, &prompt);
            h.roundtrip(&mut p);
            assert_eq!(h.state.focused, Some(prompt.id), "{what}");
            assert_eq!(p.side.buttons.len(), heard, "{what}");
        }
    }

    #[test]
    fn a_click_aimed_at_what_lay_over_an_open_prompt_answers_nothing() {
        for (what, clicked, waits, heard) in [
            ("at once", false, false, 0),
            ("the second of a slow double click", true, true, 0),
            ("half a second later", false, true, 2),
        ] {
            let mut h = Harness::new();
            h.state.config.theme.metrics.double_click_ms = 900;
            let ((mut p, prompt), (mut c, _)) = prompt_and_window(&mut h);
            h.state.move_to(prompt.id, 250, 200);
            let cover = h.map_flyout(&mut c);
            h.pointer_to(400.0, 300.0);
            crate::harness::clock::advance(CONSENT_ARM);
            if clicked {
                h.button(LEFT, true);
                h.button(LEFT, false);
            }
            cover.destroy();
            h.roundtrip(&mut c);
            if waits {
                crate::harness::clock::advance(CONSENT_ARM);
            }
            assert_eq!(h.state.focused, Some(prompt.id), "{what}");
            h.button(LEFT, true);
            h.button(LEFT, false);
            h.roundtrip(&mut p);
            assert_eq!(p.side.buttons.len(), heard, "{what}");
        }
    }

    #[test]
    fn a_click_right_after_the_location_prompt_moved_under_the_pointer_answers_nothing() {
        type Row = (&'static str, usize, fn(&mut Harness, (i32, i32)));
        fn corner(h: &Harness) -> (i32, i32) {
            let v = &h.state.dialogs.views[0];
            (v.x, v.y)
        }
        let rows: [Row; 4] = [
            ("in the turn of the click", 1, |h, to| {
                h.state.move_dialog(0, to.0, to.1);
            }),
            ("a turn before it", 1, |h, to| {
                h.state.move_dialog(0, to.0, to.1);
                h.dispatch();
            }),
            ("and the pointer jittered", 1, |h, to| {
                h.state.move_dialog(0, to.0, to.1);
                h.pointer_to(401.0, 300.0);
            }),
            ("as the person dragged it there", 0, |h, to| {
                let from = corner(h);
                h.pointer_to(f64::from(from.0 + 40), f64::from(from.1 + 10));
                h.button(LEFT, true);
                h.pointer_to(f64::from(to.0 + 40), f64::from(to.1 + 10));
                h.button(LEFT, false);
                assert_eq!(corner(h), to, "it follows the drag");
                crate::harness::clock::advance(CONSENT_ARM / 5);
                h.pointer_to(400.0, 300.0);
            }),
        ];
        for (what, left, moves) in rows {
            let mut h = Harness::new();
            h.state.config.theme.metrics.double_click_ms = 1;
            location_prompt(&mut h);
            h.pointer_to(400.0, 300.0);
            h.state.move_dialog(0, 0, 0);
            h.dispatch();
            crate::harness::clock::advance(CONSENT_ARM);
            let close = h.state.dialogs.views[0].layout.close.expect("a close box");
            let to = (
                400 - close.x - close.width / 2,
                300 - close.y - close.height / 2,
            );
            moves(&mut h, to);
            h.button(LEFT, true);
            h.button(LEFT, false);
            assert_eq!(h.state.dialogs.views.len(), left, "{what}");
            crate::harness::clock::advance(CONSENT_ARM);
            h.button(LEFT, true);
            h.button(LEFT, false);
            assert!(h.state.dialogs.views.is_empty(), "{what}, a while later");
        }
    }

    #[test]
    fn a_click_right_after_the_person_dragged_or_sized_a_prompt_reaches_it() {
        for size in [false, true] {
            let mut h = Harness::new();
            let ((mut p, prompt), _app) = prompt_and_window(&mut h);
            let f = h.state.win(prompt.id).unwrap().frame_rect();
            let (x, y) = if size {
                (f.right() - 1, f.y + f.height / 2)
            } else {
                (f.x + f.width / 2, f.y + 10)
            };
            h.pointer_to(f64::from(x), f64::from(y));
            crate::harness::clock::advance(CONSENT_ARM);
            h.button(LEFT, true);
            h.pointer_to(f64::from(x + 40), f64::from(y + 1));
            h.button(LEFT, false);
            if size {
                h.resize_self(&mut p, prompt, 340, 150);
            }
            let now = h.state.win(prompt.id).unwrap().frame_rect();
            assert_ne!(now, f, "sized: {size}");
            let r = h.state.win(prompt.id).unwrap().geom.client;
            let at = (now.x + r.x + r.width / 2, now.y + r.y + r.height / 2);
            h.state.config.theme.metrics.double_click_ms = 1;
            crate::harness::clock::advance(CONSENT_ARM / 5);
            h.pointer_to(f64::from(at.0), f64::from(at.1));
            p.side.buttons.clear();
            h.button(LEFT, true);
            h.button(LEFT, false);
            h.roundtrip(&mut p);
            assert_eq!(p.side.buttons.len(), 2, "sized: {size}");
        }
    }

    #[test]
    fn a_click_right_after_a_pointer_lock_ended_over_or_beside_a_prompt_answers_nothing() {
        for beside in [false, true] {
            lock_ends(beside);
        }
    }

    fn lock_ends(beside: bool) {
        let mut h = Harness::new();
        let ((mut p, prompt), (mut c, app)) = prompt_and_window(&mut h);
        h.state.move_to(app.id, 10, 10);
        h.state.move_to(prompt.id, 400, 300);
        h.state.focus_window(app.id);
        h.pointer_to(100.0, 100.0);
        crate::harness::clock::advance(CONSENT_ARM);
        let mut on = middle(&h, &prompt);
        let by = if beside { 20.0 } else { 1.0 };
        if beside {
            on.x = f64::from(h.state.win(prompt.id).unwrap().frame_rect().x) - 5.0;
        }
        let r = h.state.win(app.id).unwrap().geom.client;
        let hint = (on.x - f64::from(10 + r.x), on.y - f64::from(10 + r.y));
        h.settle_animations();
        h.dispatch();
        let lock = h.lock_pointer(&mut c, app, false, hint);
        assert!(h.state.pointers.constrained.is_some(), "the lock is on");
        assert!(
            !h.state.pointers.unheard,
            "nothing else makes it look again"
        );
        let compositor: wayland_client::protocol::wl_compositor::WlCompositor =
            c.bind("wl_compositor", 1);
        let elsewhere = compositor.create_region(&c.qh(), ());
        elsewhere.add(0, 0, 1, 1);
        lock.set_region(Some(&elsewhere));
        c.side.shells[app.shell].surface.commit();
        h.roundtrip(&mut c);
        h.from(InputSource::Physical, |s| {
            let by = (by, 0.0).into();
            s.pointer_moved(by, (by, by), InputTime::now());
        });
        let at = on + Point::from((by, 0.0));
        assert_eq!(h.state.pointer_location(), at, "where the program said");
        for (heard, what) in [(0, "at once"), (2, "a while later")] {
            h.button(LEFT, true);
            h.button(LEFT, false);
            h.roundtrip(&mut p);
            assert_eq!(p.side.buttons.len(), heard, "{what}, beside: {beside}");
            crate::harness::clock::advance(CONSENT_ARM * 2);
        }
    }

    #[test]
    fn a_readers_press_answers_a_prompt_right_after_a_program_moved_the_pointer() {
        let mut h = Harness::new();
        location_prompt(&mut h);
        arm(&mut h);
        crate::harness::clock::advance(CONSENT_ARM * 2);
        let v = &h.state.dialogs.views[0];
        let close = v.layout.close.expect("a close box");
        let at = (
            v.x + close.x + close.width / 2,
            v.y + close.y + close.height / 2,
        );
        let at = (f64::from(at.0), f64::from(at.1));
        h.pointer_to(at.0, at.1);
        h.state.note_led(None);
        h.button(LEFT, true);
        h.button(LEFT, false);
        assert_eq!(h.state.dialogs.views.len(), 1, "the pointer's press waits");
        crate::access::click(&mut h.state, at, LEFT);
        assert!(h.state.dialogs.views.is_empty(), "the reader's does not");
    }

    fn location_prompt(h: &mut Harness) {
        h.output("o", 800, 600);
        open_location_prompt(h);
    }

    /// The location prompt opens, as it does on its own when a program asks for the location.
    pub(crate) fn open_location_prompt(h: &mut Harness) {
        let fields = reprisekit::controls::locationprompt::Fields {
            program: "Maps".into(),
            icon: None,
        };
        let t = &h.state.config.theme;
        let (px, u) = (t.fonts.size_px, t.text);
        let d = crate::dialog::Dialog::location_prompt(
            &fields,
            "org.example.Maps".into(),
            &h.state.text,
            px,
            u,
        );
        h.state.open_dialog(d);
        h.dispatch();
    }

    pub(crate) fn arm(h: &mut Harness) {
        let f = h
            .state
            .consent_dialog_mut()
            .expect("the prompt has the keyboard");
        f.consent_focused(Instant::now() - CONSENT_ARM);
    }

    #[test]
    fn the_location_prompt_ignores_keys_right_after_it_opens() {
        let mut h = Harness::new();
        location_prompt(&mut h);
        tap(&mut h, InputSource::Physical, KEY_ESC);
        assert_eq!(
            h.state.dialogs.views.len(),
            1,
            "Escape at once does nothing"
        );
        arm(&mut h);
        tap(&mut h, InputSource::Physical, KEY_ESC);
        assert!(h.state.dialogs.views.is_empty(), "Escape later closes it");
    }

    #[test]
    fn a_consent_prompt_waits_again_when_the_screen_saver_stops() {
        let mut h = Harness::new();
        let ((mut p, _), _) = prompt_and_window(&mut h);
        h.roundtrip(&mut p);
        let enters = p.side.enters;
        crate::saverview::start(&mut h.state, reprisekit::saver::Kind::Blank);
        for down in [true, false] {
            h.from(InputSource::Physical, |s| {
                crate::idle::notify_activity(s);
                s.handle_key((KEY_A + 8).into(), down, InputTime::now());
            });
        }
        h.roundtrip(&mut p);
        assert!(!crate::saverview::running(&h.state));
        assert_eq!(p.side.enters, enters + 1, "the keyboard enters it again");
        assert_eq!(p.side.keys, [], "the waking key reaches nothing");
    }

    /// Whether a program that keeps a window's keyboard while it moves to the window's menu and
    /// back hears `window` get the keyboard afresh in `log`: a leave once its menu (`menu`, closed
    /// by a done on any of its levels) is gone, then an enter.
    pub(crate) fn entered_afresh(
        log: &[FocusHeard],
        window: &wayland_client::protocol::wl_surface::WlSurface,
        menu: &[wayland_protocols::xdg::shell::client::xdg_popup::XdgPopup],
    ) -> bool {
        let (mut open, mut left) = (!menu.is_empty(), false);
        for e in log {
            match e {
                FocusHeard::PopupDone(p) if menu.contains(p) => open = false,
                FocusHeard::Leave(s) if s == window && !open => left = true,
                FocusHeard::Enter(s) if s == window && left => return true,
                _ => {}
            }
        }
        false
    }

    fn stop_saver(h: &mut Harness) {
        crate::saverview::start(&mut h.state, reprisekit::saver::Kind::Blank);
        for down in [true, false] {
            h.from(InputSource::Physical, |s| {
                crate::idle::notify_activity(s);
                s.handle_key((KEY_A + 8).into(), down, InputTime::now());
            });
        }
    }

    fn lock_and_unlock(h: &mut Harness) {
        crate::lockview::lock(&mut h.state);
        h.dispatch();
        crate::lockview::unlock(&mut h.state);
        h.dispatch();
    }

    #[test]
    fn a_consent_prompt_with_its_menu_open_gets_the_keyboard_afresh_once_the_menu_closes() {
        type Rearm = fn(&mut Harness);
        let ways: [(&str, Rearm); 2] = [("saver", stop_saver), ("unlock", lock_and_unlock)];
        for (way, rearm) in ways {
            let mut h = Harness::new();
            let ((mut p, prompt), _) = prompt_and_window(&mut h);
            let menu = h.map_popup(&mut p, prompt, 80, 40);
            h.roundtrip(&mut p);
            assert_eq!(p.side.keyboard_focus, Some(menu.surface.clone()), "{way}");
            p.side.focus_log.clear();
            rearm(&mut h);
            h.roundtrip(&mut p);
            assert_eq!(
                p.side.popups_done,
                std::slice::from_ref(&menu.popup),
                "{way}: the menu closes"
            );
            let window = p.side.shells[prompt.shell].surface.clone();
            assert!(
                entered_afresh(&p.side.focus_log, &window, &[menu.popup]),
                "{way}: the window leaves and enters after the menu closed: {:?}",
                p.side.focus_log
            );
            assert_eq!(
                p.side.keyboard_focus,
                Some(window),
                "{way}: the window keeps it"
            );
        }
    }

    /// A press on `t` held, and a drag out of it started.
    fn drag_from(h: &mut Harness, c: &mut TestClient, t: &Toplevel) {
        use crate::dnd::{DragSource, Origin};
        let r = h.state.win(t.id).expect("the window").frame_rect();
        h.pointer_to(f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
        h.button(LEFT, true);
        h.roundtrip(c);
        let pointer = h.state.seat.get_pointer().expect("pointer");
        let start = crate::popupgrab::press_start(&pointer).expect("the press");
        let on = (start.focus.as_ref())
            .and_then(|(f, _)| f.surface())
            .expect("the press is on the window");
        let source = DragSource::new(Origin::Local(on.clone()));
        let serial = SERIAL_COUNTER.next_serial();
        h.state.start_drag(source, None, start, serial);
    }

    #[test]
    fn a_consent_prompt_whose_menu_a_drag_holds_gets_the_keyboard_afresh_once_the_menu_closes() {
        let mut h = Harness::new();
        let ((mut p, prompt), _) = prompt_and_window(&mut h);
        drag_from(&mut h, &mut p, &prompt);
        let menu = h.map_popup(&mut p, prompt, 80, 40);
        assert!(h.state.dnd.holds_popup(), "the drag holds the menu's grab");
        p.side.focus_log.clear();
        h.state.rearm_consent();
        h.roundtrip(&mut p);
        assert_eq!(
            p.side.popups_done,
            std::slice::from_ref(&menu.popup),
            "the menu closes"
        );
        let window = p.side.shells[prompt.shell].surface.clone();
        assert!(
            entered_afresh(&p.side.focus_log, &window, &[menu.popup]),
            "the window leaves and enters after the menu closed: {:?}",
            p.side.focus_log
        );
        h.button(LEFT, false);
        h.roundtrip(&mut p);
        assert!(!h.state.dnd.running(), "the drag ends");
        assert_eq!(p.side.keyboard_focus, Some(window), "the window keeps it");
    }

    #[test]
    fn a_consent_prompt_rearm_closes_another_clients_menu_a_drag_holds_and_keeps_the_keyboard() {
        let mut h = Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect();
        let app = h.map_toplevel(&mut c, "app", 300, 150);
        drag_from(&mut h, &mut c, &app);
        let menu = h.map_popup(&mut c, app, 80, 40);
        assert!(h.state.dnd.holds_popup(), "the drag holds the menu's grab");
        let mut p = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
        let prompt = h.map_toplevel(&mut p, crate::mapfocus::CONSENT_APP_ID, 300, 150);
        let window = p.side.shells[prompt.shell].surface.clone();
        assert_eq!(
            p.side.keyboard_focus,
            Some(window.clone()),
            "the prompt has it"
        );
        p.side.focus_log.clear();
        h.state.rearm_consent();
        h.roundtrip(&mut p);
        assert!(
            entered_afresh(&p.side.focus_log, &window, &[]),
            "the window leaves and enters: {:?}",
            p.side.focus_log
        );
        h.button(LEFT, false);
        h.roundtrip(&mut c);
        h.roundtrip(&mut p);
        assert!(!h.state.dnd.running(), "the drag ends");
        assert_eq!(p.side.keyboard_focus, Some(window), "the prompt keeps it");
        assert!(!crate::popupgrab::open(&h.state), "no menu holds the seat");
        assert_eq!(
            c.side.popups_done,
            std::slice::from_ref(&menu.popup),
            "the other menu closes"
        );
    }

    type Surface = wayland_client::protocol::wl_surface::WlSurface;

    /// A consent prompt of its own client mapped with the keyboard.
    fn map_prompt(h: &mut Harness) -> (TestClient, Surface) {
        let mut p = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
        let prompt = h.map_toplevel(&mut p, crate::mapfocus::CONSENT_APP_ID, 300, 150);
        let window = p.side.shells[prompt.shell].surface.clone();
        assert_eq!(
            p.side.keyboard_focus,
            Some(window.clone()),
            "the prompt has it"
        );
        (p, window)
    }

    /// A password box of a `[focus] prompts` program mapped with the keyboard after input.
    fn map_listed_box(h: &mut Harness) -> (TestClient, Surface) {
        let mut kio = h.connect_as(crate::mapfocus::TEST_LISTED_PROMPT_PID);
        let login = h.map_modal_of(&mut kio, "org.kde.kiod6", None, (300, 200));
        let window = kio.side.shells[login.shell].surface.clone();
        assert_eq!(
            kio.side.keyboard_focus,
            Some(window.clone()),
            "the box has it"
        );
        (kio, window)
    }

    #[test]
    fn a_consent_prompt_that_maps_while_a_drag_holds_another_clients_menu_keeps_the_keyboard() {
        let mut h = Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect();
        let app = h.map_toplevel(&mut c, "app", 300, 150);
        drag_from(&mut h, &mut c, &app);
        let menu = h.map_popup(&mut c, app, 80, 40);
        assert!(h.state.dnd.holds_popup(), "the drag holds the menu's grab");
        let (mut p, window) = map_prompt(&mut h);
        h.button(LEFT, false);
        h.roundtrip(&mut c);
        h.roundtrip(&mut p);
        assert!(!h.state.dnd.running(), "the drag ends");
        assert_eq!(p.side.keyboard_focus, Some(window), "the prompt keeps it");
        assert!(!crate::popupgrab::open(&h.state), "no menu holds the seat");
        assert_eq!(
            c.side.popups_done,
            std::slice::from_ref(&menu.popup),
            "the other menu closes"
        );
    }

    /// An app's window and a panel that takes no keyboard: the app's client, the panel's and the
    /// panel.
    fn app_and_panel(
        h: &mut Harness,
    ) -> (
        TestClient,
        TestClient,
        wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    ) {
        h.output("o", 800, 600);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "app", 300, 150);
        let mut bar = h.connect();
        let panel = h.map_panel(&mut bar);
        (c, bar, panel)
    }

    #[test]
    fn a_menu_another_client_asks_for_on_a_press_or_drop_before_a_prompt_closes() {
        type MapPrompt = fn(&mut Harness) -> (TestClient, Surface);
        let prompts: [(&str, MapPrompt); 2] =
            [("consent", map_prompt), ("listed box", map_listed_box)];
        for (which, map) in prompts {
            let mut h = Harness::new();
            let (_c, mut bar, panel) = app_and_panel(&mut h);
            h.click(20.0, 10.0);
            h.roundtrip(&mut bar);
            let (mut p, window) = map(&mut h);
            let menu = h.panel_popup(&mut bar, &panel, 120, 90, true);
            h.roundtrip(&mut p);
            assert_eq!(
                bar.side.popups_done,
                std::slice::from_ref(&menu.popup),
                "{which}: the panel's menu closes"
            );
            assert_eq!(p.side.keyboard_focus, Some(window), "{which}: it keeps it");
        }

        let (mut h, _a, mut b, target) = crate::harness::drop_from_a_onto_b();
        let (mut p, window) = map_prompt(&mut h);
        let menu = h.map_popup(&mut b, target, 100, 80);
        h.roundtrip(&mut p);
        assert_eq!(
            b.side.popups_done,
            std::slice::from_ref(&menu.popup),
            "the drop menu closes"
        );
        assert_eq!(p.side.keyboard_focus, Some(window), "the prompt keeps it");
    }

    #[test]
    fn a_panels_menu_on_a_press_after_a_prompt_took_the_keyboard_opens() {
        let mut h = Harness::new();
        let (_c, mut bar, panel) = app_and_panel(&mut h);
        let (mut p, _) = map_prompt(&mut h);
        h.click(20.0, 10.0);
        h.roundtrip(&mut bar);
        h.roundtrip(&mut p);
        let menu = h.panel_popup(&mut bar, &panel, 120, 90, true);
        assert!(
            bar.side.popups_done.is_empty(),
            "{:?}",
            bar.side.popups_done
        );
        assert_eq!(bar.side.keyboard_focus, Some(menu.surface));
    }

    #[test]
    fn a_menu_on_a_press_before_a_prompt_took_the_keyboard_from_its_programs_window_closes() {
        type MapPrompt = fn(&mut Harness, &mut TestClient, Toplevel) -> Toplevel;
        let consent: MapPrompt =
            |h, p, main| h.map_modal(p, crate::mapfocus::CONSENT_APP_ID, main, (300, 150));
        let key_box: MapPrompt = |h, p, main| h.map_modal(p, "reprise.network", main, (200, 100));
        let cases: [(&str, i32, MapPrompt); 2] = [
            ("portal", crate::mapfocus::TEST_PROMPT_PID, consent),
            ("network", crate::mapfocus::TEST_NETWORK_PID, key_box),
        ];
        for (which, pid, map) in cases {
            let mut h = Harness::new();
            let (_c, mut bar, panel) = app_and_panel(&mut h);
            let mut p = h.connect_as(pid);
            let main = h.map_toplevel(&mut p, "main", 300, 150);
            h.state.focus_window(main.id);
            h.click(20.0, 10.0);
            h.roundtrip(&mut bar);
            let prompt = map(&mut h, &mut p, main);
            let window = p.side.shells[prompt.shell].surface.clone();
            assert_eq!(
                p.side.keyboard_focus,
                Some(window.clone()),
                "{which}: the prompt has it"
            );
            let menu = h.panel_popup(&mut bar, &panel, 120, 90, true);
            h.roundtrip(&mut p);
            assert_eq!(
                bar.side.popups_done,
                std::slice::from_ref(&menu.popup),
                "{which}: the panel's menu closes"
            );
            assert_eq!(p.side.keyboard_focus, Some(window), "{which}: it keeps it");
        }
    }

    #[test]
    fn a_menu_on_a_press_before_the_location_prompt_opened_closes_and_hears_no_key() {
        let mut h = Harness::new();
        let (_c, mut bar, panel) = app_and_panel(&mut h);
        h.click(20.0, 10.0);
        h.roundtrip(&mut bar);
        open_location_prompt(&mut h);
        arm(&mut h);
        let menu = h.panel_popup(&mut bar, &panel, 120, 90, true);
        assert_eq!(
            bar.side.popups_done,
            std::slice::from_ref(&menu.popup),
            "the menu closes"
        );
        tap(&mut h, InputSource::Physical, KEY_ESC);
        assert!(h.state.dialogs.views.is_empty(), "Escape closes the prompt");
        tap(&mut h, InputSource::Physical, KEY_A);
        h.roundtrip(&mut bar);
        assert_eq!(bar.side.keys, [], "the menu hears no key");
    }

    #[test]
    fn a_menu_open_as_the_location_prompt_opens_closes_and_hears_no_key() {
        let mut h = Harness::new();
        let (_c, mut bar, panel) = app_and_panel(&mut h);
        h.click(20.0, 10.0);
        h.roundtrip(&mut bar);
        let menu = h.panel_popup(&mut bar, &panel, 120, 90, true);
        assert_eq!(bar.side.keyboard_focus, Some(menu.surface.clone()));
        open_location_prompt(&mut h);
        h.roundtrip(&mut bar);
        assert_eq!(
            bar.side.popups_done,
            std::slice::from_ref(&menu.popup),
            "the menu closes"
        );
        arm(&mut h);
        tap(&mut h, InputSource::Physical, KEY_ESC);
        assert!(h.state.dialogs.views.is_empty(), "Escape closes the prompt");
        tap(&mut h, InputSource::Physical, KEY_A);
        h.roundtrip(&mut bar);
        assert_eq!(bar.side.keys, [], "the menu hears no key");
    }

    #[test]
    fn a_prompts_keyboard_enter_counts_again_only_once_a_withhold_gives_the_keyboard_back() {
        let mut h = Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect();
        let other = h.map_toplevel(&mut c, "app", 300, 150);
        let (mut p, _) = map_prompt(&mut h);
        let prompt = h.state.focused.expect("the prompt is focused");
        let turn = |h: &Harness| h.state.keyboard_turn.window_since(prompt);
        let before = turn(&h).expect("the prompt's enter");
        h.state.open_window_menu_below(prompt, false);
        h.dispatch();
        let keyboard = h.state.seat.get_keyboard().expect("a keyboard");
        assert!(keyboard.is_withheld(), "the menu takes the keys");
        h.state.focus_window(other.id);
        h.state.focus_window(prompt);
        assert_eq!(turn(&h), None, "no enter counts while withheld");
        h.state.close_menu();
        h.dispatch();
        h.roundtrip(&mut p);
        let after = turn(&h).expect("the enter that gave it back");
        assert!(
            after != before && after.is_no_older_than(&before),
            "the enter that gave the keyboard back is newer than the prompt's first"
        );
    }

    #[test]
    fn a_prompts_menu_closing_under_the_lock_leaves_its_enter_to_count_afresh() {
        let mut h = Harness::new();
        h.output("o", 800, 600);
        let mut p = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
        let prompt = h.map_toplevel(&mut p, crate::mapfocus::CONSENT_APP_ID, 300, 150);
        let dropdown = h.map_popup(&mut p, prompt, 80, 40);
        assert_eq!(p.side.keyboard_focus, Some(dropdown.surface.clone()));
        let before = h.state.keyboard_turn.window_since(prompt.id);
        assert!(before.is_some(), "the prompt's enter");
        crate::lockview::lock(&mut h.state);
        h.dispatch();
        dropdown.popup.destroy();
        dropdown.xdg.destroy();
        dropdown.surface.destroy();
        h.roundtrip(&mut p);
        assert_eq!(
            p.side.keyboard_focus, None,
            "the lock leaves the prompt no keyboard"
        );
        crate::lockview::unlock(&mut h.state);
        h.dispatch();
        h.roundtrip(&mut p);
        let window = p.side.shells[prompt.shell].surface.clone();
        assert_eq!(
            p.side.keyboard_focus,
            Some(window),
            "the prompt has it back"
        );
        let after = h.state.keyboard_turn.window_since(prompt.id);
        assert!(
            after.is_some() && after != before,
            "the enter after the unlock counts, not the one before the lock"
        );
    }

    #[test]
    fn a_prompts_enter_counts_afresh_once_a_drag_out_of_it_ends_with_other_modifiers() {
        const KEY_LEFTCTRL: u32 = 29;
        let mut h = Harness::new();
        let ((mut p, prompt), _) = prompt_and_window(&mut h);
        let before = h.state.keyboard_turn.window_since(prompt.id);
        assert!(before.is_some(), "the prompt's enter");
        drag_from(&mut h, &mut p, &prompt);
        h.key(KEY_LEFTCTRL, true);
        h.button(LEFT, false);
        h.dispatch();
        h.roundtrip(&mut p);
        assert!(!h.state.drag_running(), "the drag ends");
        let after = h.state.keyboard_turn.window_since(prompt.id);
        assert!(
            after.is_some() && after != before,
            "the enter that tells the prompt its modifiers counts"
        );
    }

    #[test]
    fn a_panels_menu_on_a_press_before_the_focused_window_became_a_prompt_closes() {
        let mut h = Harness::new();
        let (_c, mut bar, panel) = app_and_panel(&mut h);
        let mut net = h.connect_as(crate::mapfocus::TEST_NETWORK_PID);
        let main = h.map_toplevel(&mut net, "reprise.network", 300, 150);
        let other = h.map_toplevel(&mut net, "reprise.network", 200, 100);
        h.state.focus_window(other.id);
        h.roundtrip(&mut net);
        assert!(
            !h.state.prompt_window(other.id),
            "a main window is no prompt"
        );
        h.click(20.0, 10.0);
        h.roundtrip(&mut bar);
        let owner = net.side.shells[main.shell].toplevel.clone();
        net.side.shells[other.shell]
            .toplevel
            .set_parent(Some(&owner));
        h.roundtrip(&mut net);
        assert!(h.state.prompt_window(other.id), "its dialog is one");
        assert_eq!(h.state.focused, Some(other.id), "it keeps the keyboard");
        let menu = h.panel_popup(&mut bar, &panel, 120, 90, true);
        assert_eq!(
            bar.side.popups_done,
            std::slice::from_ref(&menu.popup),
            "the panel's menu closes"
        );
    }

    /// A panel and a consent prompt mapped with the keyboard, then a click on the panel.
    fn panel_click_beside_a_prompt(
        h: &mut Harness,
    ) -> (
        TestClient,
        wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        TestClient,
        Toplevel,
    ) {
        let (_c, mut bar, panel) = app_and_panel(h);
        let mut p = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
        let prompt = h.map_toplevel(&mut p, crate::mapfocus::CONSENT_APP_ID, 300, 150);
        assert_eq!(h.state.focused, Some(prompt.id), "the prompt has it");
        h.click(20.0, 10.0);
        h.roundtrip(&mut bar);
        h.roundtrip(&mut p);
        (bar, panel, p, prompt)
    }

    #[test]
    fn a_panels_menu_on_a_press_before_the_prompts_own_menu_opened_and_closed_opens() {
        let mut h = Harness::new();
        let (mut bar, panel, mut p, prompt) = panel_click_beside_a_prompt(&mut h);
        let window = p.side.shells[prompt.shell].surface.clone();
        let dropdown = h.map_popup(&mut p, prompt, 80, 40);
        assert_eq!(
            p.side.keyboard_focus,
            Some(dropdown.surface.clone()),
            "the prompt's own menu has it"
        );
        p.hide_popup(&dropdown);
        h.roundtrip(&mut p);
        assert_eq!(
            p.side.keyboard_focus,
            Some(window),
            "the prompt has it back"
        );
        let menu = h.panel_popup(&mut bar, &panel, 120, 90, true);
        assert!(
            bar.side.popups_done.is_empty(),
            "the panel's menu stays open: {:?}",
            bar.side.popups_done
        );
        assert_eq!(bar.side.keyboard_focus, Some(menu.surface));
    }

    #[test]
    fn a_panels_menu_on_a_press_before_the_keyboard_left_the_prompts_window_and_came_back_closes() {
        for programs in ["another program's", "the prompt program's"] {
            let mut h = Harness::new();
            let (mut bar, panel, mut p, prompt) = panel_click_beside_a_prompt(&mut h);
            let mut c = h.connect();
            let other = match programs {
                "another program's" => h.map_toplevel(&mut c, "other", 200, 100),
                _ => h.map_toplevel(&mut p, "chooser", 200, 100),
            };
            h.state.focus_window(other.id);
            h.state.focus_window(prompt.id);
            h.roundtrip(&mut p);
            assert_eq!(
                h.state.focused,
                Some(prompt.id),
                "{programs}: the prompt has it"
            );
            let menu = h.panel_popup(&mut bar, &panel, 120, 90, true);
            assert_eq!(
                bar.side.popups_done,
                std::slice::from_ref(&menu.popup),
                "{programs}: the panel's menu closes"
            );
        }
    }

    #[test]
    fn a_panels_menu_on_a_press_before_reprise_held_or_rearmed_the_prompts_keys_closes() {
        for how in ["a window menu", "a re-arm"] {
            let mut h = Harness::new();
            let (mut bar, panel, mut p, prompt) = panel_click_beside_a_prompt(&mut h);
            let keyboard = h.state.seat.get_keyboard().expect("a keyboard");
            if how == "a window menu" {
                h.state.open_window_menu_below(prompt.id, false);
                h.dispatch();
                assert!(keyboard.is_withheld(), "the window menu takes the keys");
                h.state.close_menu();
                h.dispatch();
            } else {
                h.state.rearm_consent();
            }
            h.roundtrip(&mut p);
            assert!(
                !keyboard.is_withheld(),
                "{how}: the prompt has the keys back"
            );
            let menu = h.panel_popup(&mut bar, &panel, 120, 90, true);
            assert_eq!(
                bar.side.popups_done,
                std::slice::from_ref(&menu.popup),
                "{how}: the panel's menu closes"
            );
        }
    }

    /// A window of another program that takes drags, at the screen's lower right.
    fn drop_target(h: &mut Harness) -> (TestClient, Toplevel) {
        h.output("o", 1024, 768);
        let mut b = h.connect();
        let target = h.map_toplevel(&mut b, "target.app", 300, 200);
        b.side.takes_drags = true;
        b.data_device();
        h.roundtrip(&mut b);
        h.state.move_to(target.id, 600, 400);
        (b, target)
    }

    /// Moves the pointer to the middle of `t`'s window.
    fn pointer_into(h: &mut Harness, t: Toplevel) {
        let w = h.state.win(t.id).expect("the window");
        let c = w.geom.client;
        let (x, y) = (w.x + c.x + c.width / 2, w.y + c.y + c.height / 2);
        h.pointer_to(f64::from(x), f64::from(y));
    }

    /// Presses in `from`'s window and starts a drag of text from it.
    fn press_and_drag(h: &mut Harness, c: &mut TestClient, from: Toplevel) {
        h.state.move_to(from.id, 40, 40);
        pointer_into(h, from);
        h.button(LEFT, true);
        h.roundtrip(c);
        c.start_text_drag(from.shell);
        h.roundtrip(c);
        assert!(h.state.drag_running(), "the drag started");
    }

    /// Drops the running drag on `target` and has its client open a drop menu.
    fn drop_and_open_menu(
        h: &mut Harness,
        b: &mut TestClient,
        target: Toplevel,
    ) -> crate::harness::Popup {
        pointer_into(h, target);
        h.roundtrip(b);
        h.button(LEFT, false);
        h.roundtrip(b);
        assert_eq!(b.side.drops, 1, "the drop landed");
        h.map_popup(b, target, 100, 80)
    }

    #[test]
    fn a_drop_menu_of_a_drag_out_of_the_prompts_window_opens() {
        let mut h = Harness::new();
        let (mut b, target) = drop_target(&mut h);
        let mut p = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
        let prompt = h.map_toplevel(&mut p, crate::mapfocus::CONSENT_APP_ID, 300, 150);
        assert_eq!(h.state.focused, Some(prompt.id), "the prompt has it");
        press_and_drag(&mut h, &mut p, prompt);
        let menu = drop_and_open_menu(&mut h, &mut b, target);
        h.roundtrip(&mut p);
        assert!(
            b.side.popups_done.is_empty(),
            "the drop menu stays open: {:?}",
            b.side.popups_done
        );
        assert_eq!(b.side.keyboard_focus, Some(menu.surface));
    }

    #[test]
    fn a_drop_menu_of_a_drag_out_of_the_prompt_begun_before_it_got_the_keyboard_afresh_closes() {
        let mut h = Harness::new();
        let (mut b, target) = drop_target(&mut h);
        let mut p = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
        let prompt = h.map_toplevel(&mut p, crate::mapfocus::CONSENT_APP_ID, 300, 150);
        press_and_drag(&mut h, &mut p, prompt);
        let before = h.state.keyboard_turn.window_since(prompt.id);
        h.state.rearm_consent();
        h.roundtrip(&mut p);
        let after = h.state.keyboard_turn.window_since(prompt.id);
        assert!(
            after.is_some() && after != before,
            "the prompt got the keyboard afresh"
        );
        let menu = drop_and_open_menu(&mut h, &mut b, target);
        h.roundtrip(&mut p);
        assert_eq!(
            b.side.popups_done,
            std::slice::from_ref(&menu.popup),
            "the drop menu closes"
        );
    }

    #[test]
    fn a_drop_menu_of_a_drag_begun_in_another_window_before_the_prompt_mapped_closes() {
        for programs in ["another program's", "the prompt program's"] {
            let mut h = Harness::new();
            let (mut b, target) = drop_target(&mut h);
            let mut p = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
            let mut a = h.connect();
            let source = match programs {
                "another program's" => &mut a,
                _ => &mut p,
            };
            let from = h.map_toplevel(source, "source.app", 300, 200);
            press_and_drag(&mut h, source, from);
            // A window of the prompt program's gives way only to a box it owns.
            let owner = (programs != "another program's").then_some(from);
            let id = crate::mapfocus::CONSENT_APP_ID;
            let prompt = h.map_modal_of(&mut p, id, owner, (300, 150));
            let window = p.side.shells[prompt.shell].surface.clone();
            assert_eq!(
                h.state.focused,
                Some(prompt.id),
                "{programs}: the prompt has it"
            );
            let menu = drop_and_open_menu(&mut h, &mut b, target);
            h.roundtrip(&mut p);
            assert_eq!(
                b.side.popups_done,
                std::slice::from_ref(&menu.popup),
                "{programs}: the drop menu closes"
            );
            assert_eq!(
                p.side.keyboard_focus,
                Some(window),
                "{programs}: the prompt keeps it"
            );
        }
    }

    #[test]
    fn a_drop_menu_of_a_drag_out_of_the_prompts_own_menu_closes() {
        use wayland_client::protocol::wl_data_device_manager::DndAction;
        let mut h = Harness::new();
        let (mut b, target) = drop_target(&mut h);
        let mut p = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
        let prompt = h.map_toplevel(&mut p, crate::mapfocus::CONSENT_APP_ID, 300, 150);
        h.state.move_to(prompt.id, 40, 40);
        let dropdown = h.map_popup_with(&mut p, prompt, 80, 40, |pos| {
            pos.set_anchor_rect(0, 0, 1, 1);
            pos.set_anchor(wayland_protocols::xdg::shell::client::xdg_positioner::Anchor::TopLeft);
            pos.set_gravity(
                wayland_protocols::xdg::shell::client::xdg_positioner::Gravity::BottomRight,
            );
        });
        assert_eq!(p.side.keyboard_focus, Some(dropdown.surface.clone()));
        let w = h.state.win(prompt.id).expect("the window");
        let (x, y) = (w.x + w.geom.client.x + 10, w.y + w.geom.client.y + 10);
        h.pointer_to(f64::from(x), f64::from(y));
        h.button(LEFT, true);
        h.roundtrip(&mut p);
        let source = p.data_source(&["text/plain"], b"x");
        source.set_actions(DndAction::Copy);
        let serial = p.side.button_serial;
        (p.data_device()).start_drag(Some(&source), &dropdown.surface, None, serial);
        h.roundtrip(&mut p);
        assert!(h.state.drag_running(), "the drag started");
        let menu = drop_and_open_menu(&mut h, &mut b, target);
        h.roundtrip(&mut p);
        assert_eq!(
            b.side.popups_done,
            std::slice::from_ref(&menu.popup),
            "the drop menu closes"
        );
    }

    #[test]
    fn a_drop_menu_of_a_drag_out_of_the_window_under_a_key_box_closes() {
        let mut h = Harness::new();
        let (mut b, target) = drop_target(&mut h);
        let mut net = h.connect_as(crate::mapfocus::TEST_NETWORK_PID);
        let main = h.map_toplevel(&mut net, "reprise.network", 300, 200);
        h.state.move_to(main.id, 40, 40);
        h.state.focus_window(main.id);
        let key_box = h.map_modal(&mut net, "reprise.network", main, (120, 60));
        assert_eq!(h.state.focused, Some(key_box.id), "the key box has it");
        let r = h.state.win(main.id).expect("the window").frame_rect();
        h.pointer_to(f64::from(r.x + 20), f64::from(r.y + r.height - 20));
        h.button(LEFT, true);
        h.roundtrip(&mut net);
        net.start_text_drag(main.shell);
        h.roundtrip(&mut net);
        assert!(h.state.drag_running(), "the drag started");
        assert_eq!(h.state.focused, Some(key_box.id), "the key box keeps it");
        let menu = drop_and_open_menu(&mut h, &mut b, target);
        h.roundtrip(&mut net);
        assert_eq!(
            b.side.popups_done,
            std::slice::from_ref(&menu.popup),
            "the drop menu closes"
        );
    }

    #[test]
    fn the_location_prompt_waits_again_when_the_screen_saver_stops() {
        let mut h = Harness::new();
        location_prompt(&mut h);
        arm(&mut h);
        crate::saverview::start(&mut h.state, reprisekit::saver::Kind::Blank);
        h.from(InputSource::Physical, crate::idle::notify_activity);
        tap(&mut h, InputSource::Physical, KEY_ESC);
        assert_eq!(
            h.state.dialogs.views.len(),
            1,
            "the Escape that woke the screen does nothing"
        );
    }

    #[test]
    fn the_location_prompt_waits_again_after_an_unlock() {
        let mut h = Harness::new();
        location_prompt(&mut h);
        arm(&mut h);
        crate::lockview::lock(&mut h.state);
        h.dispatch();
        crate::lockview::unlock(&mut h.state);
        h.dispatch();
        let v = &h.state.dialogs.views[0];
        let at = Point::from((f64::from(v.x + 40), f64::from(v.y + 40)));
        assert!(
            h.state.consent_refuses_press(at),
            "the first click after the unlock answers nothing"
        );
        tap(&mut h, InputSource::Physical, KEY_ESC);
        assert_eq!(
            h.state.dialogs.views.len(),
            1,
            "an Escape right after the unlock does nothing"
        );
        arm(&mut h);
        assert!(
            !h.state.consent_refuses_press(at),
            "a click after the wait answers it"
        );
    }

    #[test]
    fn the_location_prompt_waits_again_when_the_session_comes_back_after_an_unlock_while_away() {
        let mut h = Harness::new();
        location_prompt(&mut h);
        crate::backend::pause_session(&mut h.state);
        crate::lockview::lock(&mut h.state);
        h.dispatch();
        crate::lockview::unlock(&mut h.state);
        h.dispatch();
        arm(&mut h);
        crate::backend::activate_session(&mut h.state);
        let v = &h.state.dialogs.views[0];
        let at = Point::from((f64::from(v.x + 40), f64::from(v.y + 40)));
        assert!(
            h.state.consent_refuses_press(at),
            "the first click once the session is back answers nothing"
        );
    }

    #[test]
    fn the_keyring_prompt_waits_again_after_an_unlock() {
        let mut h = Harness::new();
        let (mut gcr, prompt) = granted_prompt(&mut h);
        age_keyring_arm(&mut h, prompt.id, CONSENT_ARM);
        crate::lockview::lock(&mut h.state);
        h.dispatch();
        crate::lockview::unlock(&mut h.state);
        h.dispatch();
        tap(&mut h, InputSource::Physical, KEY_A);
        h.roundtrip(&mut gcr);
        assert_eq!(
            gcr.side.keys,
            [],
            "a key right after the unlock types nothing"
        );
    }

    #[test]
    fn a_click_that_gives_the_location_prompt_the_keyboard_answers_nothing() {
        let mut h = Harness::new();
        location_prompt(&mut h);
        arm(&mut h);
        let v = &h.state.dialogs.views[0];
        let at = Point::from((f64::from(v.x + 40), f64::from(v.y + 40)));
        assert!(matches!(
            h.state.scene_hit(at),
            crate::input::Hit::Dialog { .. }
        ));
        assert!(
            !h.state.consent_refuses_press(at),
            "armed with the keyboard"
        );
        let mut c = h.connect();
        let app = h.map_toplevel(&mut c, "app", 100, 100);
        h.state.focus_window(app.id);
        h.dispatch();
        assert_eq!(h.state.active_dialog_id(), None);
        assert!(
            h.state.consent_refuses_press(at),
            "the press that brings the keyboard back"
        );
        let id = h.state.dialogs.views[0].id;
        h.click(at.x, at.y);
        assert_eq!(h.state.active_dialog_id(), Some(id), "and it does");
        assert!(
            h.state.consent_refuses_press(at),
            "a second click inside the arm is refused"
        );
        assert!(
            h.state.dialogs.views.iter().any(|v| v.id == id),
            "and nothing answered the prompt"
        );
    }

    #[test]
    fn a_key_the_slow_keys_aid_holds_keeps_its_apps_source() {
        let mut h = Harness::new();
        let ((mut p, _), _) = prompt_and_window(&mut h);
        let a = &mut h.state.config.accessibility;
        a.slow_keys = true;
        a.slow_keys_delay = 1;
        h.state.aids_configured();
        let accepted = |h: &mut Harness, source| {
            h.from(source, |s| {
                s.handle_key((KEY_A + 8).into(), true, InputTime::now())
            });
            std::thread::sleep(std::time::Duration::from_millis(20));
            h.dispatch();
            h.from(source, |s| {
                s.handle_key((KEY_A + 8).into(), false, InputTime::now())
            });
        };
        accepted(&mut h, InputSource::App);
        h.roundtrip(&mut p);
        assert!(
            !p.side.keys.contains(&(KEY_A, true)),
            "an app's held key never reaches the prompt"
        );
        accepted(&mut h, InputSource::Remote);
        h.roundtrip(&mut p);
        assert!(
            p.side.keys.contains(&(KEY_A, true)),
            "the viewer's held key does"
        );
    }

    #[test]
    fn a_held_key_keeps_its_source_when_another_programs_bounced_press_of_it_ends() {
        for (source, reaches) in [(InputSource::App, false), (InputSource::Physical, true)] {
            let mut h = Harness::new();
            let ((mut p, _), _) = prompt_and_window(&mut h);
            let a = &mut h.state.config.accessibility;
            (a.slow_keys, a.slow_keys_delay) = (true, 1);
            (a.bounce_keys, a.bounce_keys_delay) = (true, 30);
            h.state.aids_configured();
            let key = |h: &mut Harness, source, down| {
                h.from(source, |s| {
                    s.handle_key((KEY_A + 8).into(), down, InputTime::now())
                });
            };
            for down in [true, false, true] {
                key(&mut h, InputSource::App, down);
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
            key(&mut h, source, true);
            key(&mut h, InputSource::App, false);
            std::thread::sleep(std::time::Duration::from_millis(20));
            h.dispatch();
            h.roundtrip(&mut p);
            let typed = p.side.keys.contains(&(KEY_A, true));
            assert_eq!(typed, reaches, "{source:?}");
        }
    }

    #[test]
    fn an_apps_remote_keys_never_answer_the_location_prompt() {
        let mut h = Harness::new();
        location_prompt(&mut h);
        arm(&mut h);
        tap(&mut h, InputSource::App, KEY_ESC);
        assert_eq!(
            h.state.dialogs.views.len(),
            1,
            "an app's Escape does nothing"
        );
        tap(&mut h, InputSource::Remote, KEY_ESC);
        assert!(
            h.state.dialogs.views.is_empty(),
            "the viewer's Escape closes it"
        );
    }

    /// The keyring's prompt mapped through an armed grant over the network program's window,
    /// with the keyboard.
    pub(crate) fn granted_prompt(h: &mut Harness) -> (TestClient, Toplevel) {
        granted_prompt_over_network(h).1
    }

    /// [`granted_prompt`], and the network program's client and window under it.
    fn granted_prompt_over_network(
        h: &mut Harness,
    ) -> ((TestClient, Toplevel), (TestClient, Toplevel)) {
        h.output("o", 800, 600);
        let mut net = h.connect_as(crate::mapfocus::TEST_NETWORK_PID);
        let chooser = h.map_toplevel(&mut net, "reprise.network", 600, 440);
        h.state.focus_window(chooser.id);
        h.state.keyring_grant.arm(Instant::now());
        let mut gcr = h.connect_as(crate::mapfocus::TEST_PROMPTER_PID);
        let prompt = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        assert_eq!(
            h.state.focused,
            Some(prompt.id),
            "the prompt has the keyboard"
        );
        let arm = h.state.keyring_grant.arm_of(prompt.id).unwrap();
        let now = Instant::now();
        assert!(
            !arm.is_open(now) && arm.is_open(now + CONSENT_ARM),
            "its arm started as it got the keyboard"
        );
        ((net, chooser), (gcr, prompt))
    }

    fn centre(h: &Harness, t: &Toplevel) -> (f64, f64) {
        let r = h.state.win(t.id).unwrap().frame_rect();
        (f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2))
    }

    /// Moves the keyring prompt's arm `by` into the past.
    fn age_keyring_arm(h: &mut Harness, w: crate::window::WindowId, by: std::time::Duration) {
        let arm = h.state.keyring_grant.arm_of(w).unwrap();
        arm.focused(Instant::now() - by);
    }

    #[test]
    fn the_keyring_prompt_a_grant_focused_ignores_keys_right_after_it_opens() {
        let mut h = Harness::new();
        let (mut gcr, prompt) = granted_prompt(&mut h);
        tap(&mut h, InputSource::Physical, KEY_A);
        h.roundtrip(&mut gcr);
        assert_eq!(gcr.side.keys, [], "a key typed ahead reaches nothing");
        age_keyring_arm(&mut h, prompt.id, CONSENT_ARM);
        tap(&mut h, InputSource::Physical, KEY_A);
        h.roundtrip(&mut gcr);
        assert_eq!(
            gcr.side.keys,
            [(KEY_A, true), (KEY_A, false)],
            "a key after the arm types"
        );
    }

    #[test]
    fn the_keyring_prompt_a_grant_focused_ignores_clicks_right_after_it_opens() {
        let mut h = Harness::new();
        let (mut gcr, prompt) = granted_prompt(&mut h);
        click(&mut h, InputSource::Physical, &prompt);
        h.roundtrip(&mut gcr);
        assert_eq!(gcr.side.buttons, [], "a click right away presses nothing");
        age_keyring_arm(&mut h, prompt.id, CONSENT_ARM);
        click(&mut h, InputSource::Physical, &prompt);
        h.roundtrip(&mut gcr);
        assert_eq!(
            gcr.side.buttons.len(),
            2,
            "a click after the arm presses and releases"
        );
    }

    #[test]
    fn a_click_that_gives_the_keyring_prompt_the_keyboard_presses_nothing() {
        let mut h = Harness::new();
        let (mut gcr, prompt) = granted_prompt(&mut h);
        age_keyring_arm(&mut h, prompt.id, CONSENT_ARM);
        let mut c = h.connect();
        let editor = h.map_toplevel(&mut c, "editor", 60, 40);
        h.state.focus_window(editor.id);
        click(&mut h, InputSource::Physical, &prompt);
        h.roundtrip(&mut gcr);
        assert_eq!(
            h.state.focused,
            Some(prompt.id),
            "the click gives it the keyboard"
        );
        assert_eq!(gcr.side.buttons, [], "and presses nothing");
        age_keyring_arm(&mut h, prompt.id, CONSENT_ARM);
        click(&mut h, InputSource::Physical, &prompt);
        h.roundtrip(&mut gcr);
        assert_eq!(
            gcr.side.buttons.len(),
            2,
            "the next click after the arm presses"
        );
    }

    #[test]
    fn the_keyring_prompt_a_grant_focused_ignores_touches_right_after_it_opens() {
        let mut h = Harness::new();
        let (mut gcr, prompt) = granted_prompt(&mut h);
        h.add_touchscreen();
        gcr.bind_touch();
        h.roundtrip(&mut gcr);
        let (x, y) = centre(&h, &prompt);
        h.tap(x, y);
        h.roundtrip(&mut gcr);
        assert_eq!(
            gcr.side.touch_down_serial, 0,
            "a touch right away reaches nothing"
        );
        age_keyring_arm(&mut h, prompt.id, CONSENT_ARM);
        h.tap(x, y);
        h.roundtrip(&mut gcr);
        assert_ne!(gcr.side.touch_down_serial, 0, "a touch after the arm does");
    }

    #[test]
    fn the_keyring_prompt_a_grant_focused_ignores_text_right_after_it_opens() {
        let mut h = Harness::new();
        let (mut gcr, prompt) = granted_prompt(&mut h);
        h.state.type_text("é");
        h.roundtrip(&mut gcr);
        assert_eq!(gcr.side.keys, [], "text typed ahead reaches nothing");
        age_keyring_arm(&mut h, prompt.id, CONSENT_ARM);
        h.state.type_text("é");
        h.roundtrip(&mut gcr);
        assert!(!gcr.side.keys.is_empty(), "text after the arm types");
    }

    #[test]
    fn the_keyring_prompt_a_grant_focused_ignores_a_clipboard_history_paste_right_after_it_opens() {
        let mut h = Harness::new();
        let (mut gcr, prompt) = granted_prompt(&mut h);
        h.state.send_paste();
        h.roundtrip(&mut gcr);
        assert_eq!(gcr.side.keys, [], "a paste right away reaches nothing");
        age_keyring_arm(&mut h, prompt.id, CONSENT_ARM);
        h.state.send_paste();
        h.roundtrip(&mut gcr);
        assert!(!gcr.side.keys.is_empty(), "a paste after the arm types");
    }

    #[test]
    fn the_keyring_prompt_a_grant_focused_ignores_an_input_methods_text_right_after_it_opens() {
        let mut h = Harness::new();
        let (mut gcr, prompt) = granted_prompt(&mut h);
        let mut ime = h.connect();
        ime.input_method();
        h.roundtrip(&mut ime);
        let ti = gcr.text_input();
        h.roundtrip(&mut gcr);
        gcr.side.text_inputs[ti].enable();
        gcr.side.text_inputs[ti].commit();
        h.roundtrip(&mut gcr);
        h.roundtrip(&mut ime);
        assert!(
            ime.side.ims[0].active(),
            "the prompt's entry has the input method"
        );
        ime.im_commit_string(0, "x");
        h.roundtrip(&mut ime);
        h.roundtrip(&mut gcr);
        assert!(
            gcr.side.text_commits.is_empty(),
            "text typed ahead reaches nothing"
        );
        age_keyring_arm(&mut h, prompt.id, CONSENT_ARM);
        ime.im_commit_string(0, "y");
        h.roundtrip(&mut ime);
        h.roundtrip(&mut gcr);
        assert_eq!(gcr.side.text_commits, ["y"], "text after the arm types");
    }

    /// A key pressed as the prompt took the keyboard reaches the input method's grab, which echoes
    /// it through its virtual keyboard.
    #[test]
    fn the_keyring_prompt_a_grant_focused_ignores_an_input_methods_echo_right_after_it_opens() {
        let mut h = Harness::new();
        let (mut gcr, prompt) = granted_prompt(&mut h);
        let mut ime = h.connect();
        ime.input_method();
        h.roundtrip(&mut ime);
        ime.grab_keyboard(0);
        let vk = ime.virtual_keyboard();
        h.roundtrip(&mut ime);
        let echo = |h: &mut Harness, ime: &mut TestClient, gcr: &mut TestClient| {
            for down in [true, false] {
                h.key(KEY_ENTER, down);
                ime.vk_key(vk, KEY_ENTER, down);
                h.roundtrip(ime);
            }
            h.roundtrip(gcr);
        };
        echo(&mut h, &mut ime, &mut gcr);
        assert_eq!(
            gcr.side.keys,
            [],
            "the echo of a key typed ahead reaches nothing"
        );
        age_keyring_arm(&mut h, prompt.id, CONSENT_ARM);
        echo(&mut h, &mut ime, &mut gcr);
        assert_eq!(
            gcr.side.keys,
            [(KEY_ENTER, true), (KEY_ENTER, false)],
            "an echo after the arm types"
        );
    }

    /// A plain window under an input method's keyboard grab: the input method and its virtual
    /// keyboard.
    pub(crate) fn under_input_method(h: &mut Harness) -> (TestClient, usize) {
        h.output("o", 800, 600);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "app", 300, 150);
        let mut ime = h.connect();
        ime.input_method();
        h.roundtrip(&mut ime);
        ime.grab_keyboard(0);
        let vk = ime.virtual_keyboard();
        h.roundtrip(&mut ime);
        (ime, vk)
    }

    fn app_key(h: &mut Harness, down: bool) {
        h.from(InputSource::App, |s| {
            s.handle_key((KEY_A + 8).into(), down, InputTime::now())
        });
    }

    pub(crate) fn consent_prompt(h: &mut Harness) -> TestClient {
        let mut p = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
        h.map_toplevel(&mut p, crate::mapfocus::CONSENT_APP_ID, 300, 150);
        p
    }

    fn echo(h: &mut Harness, ime: &mut TestClient, vk: usize, downs: &[bool]) {
        for &down in downs {
            ime.vk_key(vk, KEY_A, down);
            h.roundtrip(ime);
        }
    }

    #[test]
    fn an_input_methods_echo_of_an_apps_remote_key_never_reaches_a_consent_prompt() {
        for held in [true, false] {
            let mut h = Harness::new();
            let (mut ime, vk) = under_input_method(&mut h);
            app_key(&mut h, true);
            if !held {
                app_key(&mut h, false);
            }
            let mut p = consent_prompt(&mut h);
            echo(&mut h, &mut ime, vk, &[true, false]);
            if held {
                app_key(&mut h, false);
            }
            h.roundtrip(&mut p);
            assert_eq!(p.side.keys, [], "held {held}: the echo of the app's key");
            for down in [true, false] {
                h.key(KEY_A, down);
                ime.vk_key(vk, KEY_A, down);
                h.roundtrip(&mut ime);
            }
            h.roundtrip(&mut p);
            assert_eq!(
                p.side.keys,
                [(KEY_A, true), (KEY_A, false)],
                "held {held}: the echo of the person's key"
            );
        }
    }

    /// An input method repeats a held key by releasing and pressing it again.
    #[test]
    fn an_input_methods_repeat_of_an_apps_held_key_never_reaches_a_consent_prompt() {
        let mut h = Harness::new();
        let (mut ime, vk) = under_input_method(&mut h);
        app_key(&mut h, true);
        let mut p = consent_prompt(&mut h);
        echo(&mut h, &mut ime, vk, &[true, false, true, false, true]);
        app_key(&mut h, false);
        echo(&mut h, &mut ime, vk, &[false]);
        h.roundtrip(&mut p);
        assert_eq!(p.side.keys, []);
    }

    #[test]
    fn the_persons_key_after_an_apps_key_the_input_method_kept_reaches_a_consent_prompt() {
        let mut h = Harness::new();
        let (mut ime, vk) = under_input_method(&mut h);
        app_key(&mut h, true);
        app_key(&mut h, false);
        let mut p = consent_prompt(&mut h);
        for down in [true, false] {
            h.key(KEY_A, down);
            ime.vk_key(vk, KEY_A, down);
            h.roundtrip(&mut ime);
        }
        h.roundtrip(&mut p);
        assert_eq!(p.side.keys, [(KEY_A, true), (KEY_A, false)]);
    }

    #[test]
    fn an_on_screen_keyboards_key_reaches_a_consent_prompt_while_the_input_method_keeps_an_apps_key()
     {
        let mut h = Harness::new();
        let _ime = under_input_method(&mut h);
        app_key(&mut h, true);
        app_key(&mut h, false);
        let mut p = consent_prompt(&mut h);
        let mut osk = h.connect();
        let vk = osk.virtual_keyboard();
        h.roundtrip(&mut osk);
        echo(&mut h, &mut osk, vk, &[true, false]);
        h.roundtrip(&mut p);
        assert_eq!(p.side.keys, [(KEY_A, true), (KEY_A, false)]);
    }

    #[test]
    fn an_input_methods_other_key_for_an_apps_key_never_reaches_a_consent_prompt() {
        let mut h = Harness::new();
        let (mut ime, vk) = under_input_method(&mut h);
        app_key(&mut h, true);
        app_key(&mut h, false);
        let mut p = consent_prompt(&mut h);
        let answer = |h: &mut Harness, ime: &mut TestClient| {
            for down in [true, false] {
                ime.vk_key(vk, KEY_ENTER, down);
                h.roundtrip(ime);
            }
        };
        answer(&mut h, &mut ime);
        h.roundtrip(&mut p);
        assert_eq!(p.side.keys, [], "the answer to the app's key");
        h.key(KEY_A, true);
        h.key(KEY_A, false);
        answer(&mut h, &mut ime);
        h.roundtrip(&mut p);
        assert_eq!(
            p.side.keys,
            [(KEY_ENTER, true), (KEY_ENTER, false)],
            "the answer to the person's key"
        );
    }

    /// An app's key went into the input method's grab, then a consent prompt opened whose field
    /// has the input method. The input method and the prompt's client and text input.
    fn prompt_field_after_an_apps_key(h: &mut Harness) -> (TestClient, TestClient, usize) {
        let (mut ime, _) = under_input_method(h);
        app_key(h, true);
        app_key(h, false);
        let mut p = consent_prompt(h);
        let ti = p.text_input();
        h.roundtrip(&mut p);
        p.side.text_inputs[ti].enable();
        p.side.text_inputs[ti].commit();
        h.roundtrip(&mut p);
        h.roundtrip(&mut ime);
        assert!(
            ime.side.ims[0].active(),
            "the prompt's field has the input method"
        );
        (ime, p, ti)
    }

    fn im_text(h: &mut Harness, ime: &mut TestClient, p: &mut TestClient, t: &str) {
        ime.im_commit_string(0, t);
        h.roundtrip(ime);
        h.roundtrip(p);
    }

    #[test]
    fn an_input_methods_text_for_an_apps_key_never_reaches_a_consent_prompt() {
        let mut h = Harness::new();
        let (mut ime, mut p, _) = prompt_field_after_an_apps_key(&mut h);
        im_text(&mut h, &mut ime, &mut p, "x");
        im_text(&mut h, &mut ime, &mut p, "y");
        assert!(
            p.side.text_commits.is_empty(),
            "the answer to the app's key, in two commits"
        );
        h.key(KEY_A, true);
        h.key(KEY_A, false);
        im_text(&mut h, &mut ime, &mut p, "z");
        assert_eq!(p.side.text_commits, ["z"], "the answer to the person's key");
    }

    #[test]
    fn an_apps_answered_turn_outlives_another_clients_text_input_going_while_a_consent_form_holds_the_keyboard()
     {
        let mut h = Harness::new();
        let (mut ime, _) = under_input_method(&mut h);
        app_key(&mut h, true);
        app_key(&mut h, false);
        open_location_prompt(&mut h);
        ime.im_commit_string(0, "x");
        h.roundtrip(&mut ime);
        assert!(h.state.ime.vk.app_turn());
        let mut other = h.connect();
        let ti = other.text_input();
        h.roundtrip(&mut other);
        other.side.text_inputs[ti].destroy();
        h.roundtrip(&mut other);
        assert!(h.state.ime.vk.app_turn());
    }

    #[test]
    fn an_apps_answered_turn_outlives_a_rearm_of_the_prompt_window() {
        let mut h = Harness::new();
        let (mut ime, mut p, _) = prompt_field_after_an_apps_key(&mut h);
        im_text(&mut h, &mut ime, &mut p, "x");
        h.state.rearm_consent();
        h.roundtrip(&mut p);
        assert!(h.state.ime.vk.app_turn());
    }

    #[test]
    fn an_input_methods_text_after_it_answered_an_apps_key_and_was_deactivated_reaches_a_consent_prompt()
     {
        let mut h = Harness::new();
        let (mut ime, mut p, ti) = prompt_field_after_an_apps_key(&mut h);
        im_text(&mut h, &mut ime, &mut p, "x");
        assert!(p.side.text_commits.is_empty());
        p.side.text_inputs[ti].disable();
        p.side.text_inputs[ti].commit();
        p.side.text_inputs[ti].enable();
        p.side.text_inputs[ti].commit();
        h.roundtrip(&mut p);
        h.roundtrip(&mut ime);
        im_text(&mut h, &mut ime, &mut p, "y");
        assert_eq!(p.side.text_commits, ["y"]);
    }

    /// The app lets go after the grab ended, and the input method's keys arrive before the
    /// record is next pruned. Its first press may be the echo of the app's key.
    #[test]
    fn an_apps_key_let_go_after_the_input_methods_grab_ended_stays_the_apps_once() {
        let mut h = Harness::new();
        let (mut ime, vk) = under_input_method(&mut h);
        app_key(&mut h, true);
        h.key(KEY_ENTER, true);
        h.key(KEY_ENTER, false);
        ime.release_grab(0);
        h.roundtrip(&mut ime);
        let mut p = consent_prompt(&mut h);
        app_key(&mut h, false);
        for down in [true, false, true, false] {
            ime.vk_key(vk, KEY_A, down);
        }
        h.roundtrip(&mut ime);
        h.roundtrip(&mut p);
        assert_eq!(
            p.side.keys,
            [(KEY_A, false), (KEY_A, true), (KEY_A, false)],
            "the app's own release, then the input method's second key"
        );
    }

    /// An input method echoes a key the prompt's arm refuses and swallows the echo's release;
    /// then the arm passes. The prompt's client, the input method and its virtual keyboard.
    fn refused_echo_left(h: &mut Harness) -> (TestClient, TestClient, usize) {
        let (mut gcr, prompt) = granted_prompt(h);
        let mut ime = h.connect();
        ime.input_method();
        h.roundtrip(&mut ime);
        ime.grab_keyboard(0);
        let vk = ime.virtual_keyboard();
        h.roundtrip(&mut ime);
        h.key(KEY_ENTER, true);
        ime.vk_key(vk, KEY_ENTER, true);
        h.roundtrip(&mut ime);
        h.key(KEY_ENTER, false);
        h.roundtrip(&mut gcr);
        assert_eq!(
            gcr.side.keys,
            [],
            "the echo of a key typed ahead reaches nothing"
        );
        assert_eq!(h.state.ime.vk.refused_echoes(), 1);
        age_keyring_arm(h, prompt.id, CONSENT_ARM);
        (gcr, ime, vk)
    }

    #[test]
    fn an_echo_after_a_refused_echo_whose_release_was_swallowed_types_whole() {
        let mut h = Harness::new();
        let (mut gcr, mut ime, vk) = refused_echo_left(&mut h);
        for down in [true, false] {
            h.key(KEY_ENTER, down);
            ime.vk_key(vk, KEY_ENTER, down);
            h.roundtrip(&mut ime);
        }
        h.roundtrip(&mut gcr);
        assert_eq!(gcr.side.keys, [(KEY_ENTER, true), (KEY_ENTER, false)]);
    }

    /// A key the input method types itself, which the seat doesn't hold, settles the refused
    /// echo of that key too.
    #[test]
    fn a_key_the_input_method_types_after_a_refused_echo_clears_it() {
        let mut h = Harness::new();
        let (mut gcr, mut ime, vk) = refused_echo_left(&mut h);
        ime.vk_key(vk, KEY_ENTER, true);
        h.roundtrip(&mut ime);
        assert_eq!(h.state.ime.vk.refused_echoes(), 0);
        ime.vk_key(vk, KEY_ENTER, false);
        h.roundtrip(&mut ime);
        h.roundtrip(&mut gcr);
        assert_eq!(gcr.side.keys, [(KEY_ENTER, true), (KEY_ENTER, false)]);
    }

    /// A drag of text from the network program's window, at a point the prompt leaves bare, held
    /// over the middle of `prompt`, which the press put behind that window and which takes the
    /// keyboard back: its arm `open` or shut.
    fn drag_onto(
        h: &mut Harness,
        (net, chooser): (&mut TestClient, &Toplevel),
        prompt: &Toplevel,
        open: bool,
    ) {
        let p = h.state.win(prompt.id).unwrap().frame_rect();
        let w = h.state.win(chooser.id).unwrap();
        let (x, y) = (w.x + w.geom.client.x + 5, w.y + w.geom.client.y + 5);
        assert!(
            !(p.x..p.x + p.width).contains(&x) || !(p.y..p.y + p.height).contains(&y),
            "the drag starts beside the prompt"
        );
        h.pointer_to(f64::from(x), f64::from(y));
        h.button(crate::input::BTN_LEFT, true);
        h.roundtrip(net);
        net.start_text_drag(chooser.shell);
        h.roundtrip(net);
        assert!(h.state.drag_running(), "the drag started");
        h.state.focus_window(prompt.id);
        if open {
            age_keyring_arm(h, prompt.id, CONSENT_ARM);
        }
        let (cx, cy) = centre(h, prompt);
        h.pointer_to(cx, cy);
        assert!(
            matches!(
                h.state.scene_hit(Point::from((cx, cy))),
                crate::input::Hit::Surface { window: Some(w), .. } if w == prompt.id
            ),
            "the drag is over the prompt"
        );
    }

    #[test]
    fn the_keyring_prompt_a_grant_focused_takes_no_drop_right_after_it_opens() {
        let mut h = Harness::new();
        let ((mut net, chooser), (mut gcr, prompt)) = granted_prompt_over_network(&mut h);
        gcr.side.takes_drags = true;
        gcr.data_device();
        h.roundtrip(&mut gcr);
        drag_onto(&mut h, (&mut net, &chooser), &prompt, false);
        h.roundtrip(&mut gcr);
        h.button(crate::input::BTN_LEFT, false);
        h.roundtrip(&mut gcr);
        assert_eq!(gcr.side.drops, 0, "a drop right away reaches nothing");
        drag_onto(&mut h, (&mut net, &chooser), &prompt, true);
        h.roundtrip(&mut gcr);
        h.button(crate::input::BTN_LEFT, false);
        h.roundtrip(&mut gcr);
        assert_eq!(gcr.side.drops, 1, "a drop after the arm lands");
    }

    #[test]
    fn the_keyring_prompt_takes_no_drop_of_a_drag_resting_on_it_as_it_gets_the_keyboard() {
        let mut h = Harness::new();
        let ((mut net, chooser), (mut gcr, prompt)) = granted_prompt_over_network(&mut h);
        gcr.side.takes_drags = true;
        gcr.data_device();
        h.roundtrip(&mut gcr);
        drag_onto(&mut h, (&mut net, &chooser), &prompt, true);
        h.roundtrip(&mut gcr);
        h.state.focus_window(chooser.id);
        h.state.focus_window(prompt.id);
        h.button(crate::input::BTN_LEFT, false);
        h.roundtrip(&mut gcr);
        assert_eq!(gcr.side.drops, 0, "its arm started again under the drag");
    }

    #[test]
    fn the_keyring_prompt_waits_again_each_time_it_gets_the_keyboard() {
        let mut h = Harness::new();
        let (mut gcr, prompt) = granted_prompt(&mut h);
        age_keyring_arm(&mut h, prompt.id, CONSENT_ARM);
        let mut c = h.connect();
        let editor = h.map_toplevel(&mut c, "editor", 300, 150);
        h.state.focus_window(editor.id);
        h.state.focus_window(prompt.id);
        tap(&mut h, InputSource::Physical, KEY_A);
        h.roundtrip(&mut gcr);
        assert_eq!(gcr.side.keys, [], "back with the keyboard, it waits again");
    }

    #[test]
    fn an_unarmed_keyring_prompt_takes_keys_at_once() {
        let mut h = Harness::new();
        h.output("o", 800, 600);
        let mut gcr = h.connect_as(crate::mapfocus::TEST_PROMPTER_PID);
        let prompt = h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        assert_eq!(h.state.focused, Some(prompt.id));
        assert!(h.state.keyring_grant.arm_ref(prompt.id).is_none());
        tap(&mut h, InputSource::Physical, KEY_A);
        h.roundtrip(&mut gcr);
        assert_eq!(gcr.side.keys, [(KEY_A, true), (KEY_A, false)]);
    }
}
