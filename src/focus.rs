//! Keyboard focus and window stacking: the active window, the surface that
//! holds the seat's keyboard, and each window's scene tree.

use reprisebus::peer::AppIdentity;
use smithay::reexports::wayland_server::{self, protocol::wl_surface::WlSurface};
use smithay::utils::{Logical, Point, SERIAL_COUNTER};

use crate::caret::Editor;
use crate::compositor::State;
use crate::keyroute::KeyRoute;
use crate::mapfocus::{self, Typed};
use crate::window::{Kind, Window, WindowId};
use crate::xwayland::{Managed, menus::is_menu};

/// Welcome's app id.
const WELCOME: &str = "reprise.welcome";

/// Which window of a family that comes up takes the keyboard; a modal dialog covering it does in
/// its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Keys {
    /// The window brought up.
    Itself,
    /// [`State::last_holder`].
    LastHolder,
}

impl State {
    /// Passes over a sticky note that never had the keyboard ([`State::falls_to`]). A next window
    /// that gets it from the user alone leaves it with the session end's open box, else nobody.
    pub fn focus_top(&mut self) {
        if self.dialogs.active {
            return;
        }
        if crate::layer::holds_keyboard(self) {
            if let Some(s) = self.layers_shell.focused.clone() {
                crate::layer::focus_layer(self, &s);
            }
            return;
        }
        let rests = |w| self.focused != Some(w) && crate::sessionend::left_to_user(self, w);
        match self.next_window().filter(|&w| !self.desktop_holds() && !rests(w)) {
            Some(w) => {
                let to = self.waiting_over(w);
                self.focus_window(to);
            }
            None => {
                self.enter_keyboard(None);
                self.restack();
                let end = crate::sessionend::prompt_index(self);
                if let Some(i) = end.filter(|_| !self.desktop_holds()) {
                    self.raise_dialog(i);
                }
            }
        }
    }

    pub(crate) fn next_window(&self) -> Option<WindowId> {
        self.next_in_line(|_| true)
    }

    /// The window next for the keyboard, which nothing has, as that window gets it from the user
    /// alone ([`crate::sessionend::left_to_user`]).
    pub(crate) fn keys_rest_on(&self) -> Option<WindowId> {
        let held = self.focused.is_some()
            || self.layers_shell.focused.is_some()
            || self.reprise_types()
            || self.desktop_holds()
            || self.showing_desktop;
        let next = if held || self.ending.is_none() { None } else { self.next_window() };
        next.filter(|&w| crate::sessionend::left_to_user(self, w))
    }

    /// The focused window, else the one the keyboard rests on.
    pub(crate) fn keyed_window(&self) -> Option<WindowId> {
        self.focused.or_else(|| self.keys_rest_on())
    }

    /// The window among those `fits` takes that the keyboard falls back to: the last in
    /// `focus_order`, one that opened behind the others only where none of them is left.
    pub(crate) fn next_in_line(&self, fits: impl Fn(WindowId) -> bool) -> Option<WindowId> {
        let left =
            || (self.focus_order.iter().rev().copied()).filter(|&w| self.falls_to(w) && fits(w));
        let behind = |w| self.win(w).is_some_and(|x| x.behind);
        left().find(|&w| !behind(w)).or_else(|| left().next())
    }

    /// Whether the keyboard may fall back to `w`: shown here, and not a sticky note, X11 dock or
    /// the like that the user never gave it to.
    fn falls_to(&self, w: WindowId) -> bool {
        let unasked = |x: &Window| x.is_note() || x.opens_keyless();
        self.shown_here(w) && self.win(w).is_some_and(|x| x.keyboard_seq.is_some() || !unasked(x))
    }

    pub(crate) fn shown_here(&self, w: WindowId) -> bool {
        self.win(w).is_some_and(|x| x.mapped)
            && !self.minimized_along_chain(w)
            && self.on_current_desktop(w)
    }

    /// Whether `w` lies over the other windows shown in its layer.
    pub(crate) fn lies_in_front(&self, w: WindowId) -> bool {
        let layer = self.win(w).and_then(|x| self.scene.parent(x.tree));
        let shown = |n| self.windows.iter().find(|x| x.tree.node() == n && self.shown_here(x.id));
        layer
            .and_then(|l| self.scene.children(l).iter().rev().find_map(|&n| shown(n)))
            .is_some_and(|x| x.id == w)
    }

    /// Notes focused `w` leaving ([`mapfocus::Handover`]), once `focus_order` has dropped it: the
    /// keyboard goes where [`State::focus_top`] puts it. An override-redirect window (a splash, a
    /// launcher) hands nothing on.
    pub(crate) fn note_handover(&mut self, w: WindowId) {
        if self.win(w).is_none_or(|x| x.override_redirect) {
            return;
        }
        let heir = match self.dialogs.active || crate::layer::holds_keyboard(self) {
            true => None,
            false => self.next_window(),
        };
        self.focus_handover = self.program_key(w).map(|client| mapfocus::Handover {
            within: mapfocus::HANDOVER,
            ..self.handover_from(heir, client, self.wine_scope(w))
        });
    }

    /// Notes the drop that the program of `target` took: its next window may take the keyboard from
    /// the window that has it now.
    pub(crate) fn note_drop(&mut self, target: &WlSurface) {
        use smithay::reexports::wayland_server::Resource;
        let x11 = (self.window_for_surface(&crate::constraint::root_of(target)))
            .filter(|&w| self.win(w).is_some_and(|x| x.x11().is_some()));
        let client = match x11 {
            Some(w) => self.program_key(w),
            None => target.client().map(|c| client_key(&c)),
        };
        let wine = x11.and_then(|w| self.wine_scope(w));
        self.drop_handover = client.map(|client| self.handover_from(self.focused, client, wine));
    }

    /// For the next window of program `client`, from now until an input.
    fn handover_from(
        &self,
        heir: Option<WindowId>,
        client: usize,
        wine: Option<String>,
    ) -> mapfocus::Handover {
        mapfocus::Handover {
            client,
            wine,
            heir,
            turns: self.turns.count(),
            inputs: Some(self.turns.inputs()),
            at: std::time::Instant::now(),
            within: mapfocus::LAUNCH_GRACE,
        }
    }

    /// Notes a click on an X11 tray icon; false unless its process `pid` runs in Wine, which draws
    /// the icons of all its programs there and does not say whose one is: any may come up.
    pub(crate) fn note_wine_click(&mut self, pid: i32) -> bool {
        let Some(client) = wine_key(pid) else {
            return false;
        };
        self.drop_handover = Some(self.handover_from(self.keyed_window(), client, None));
        true
    }

    /// Notes a press or Enter in `w`: a row of an X11 menu may bring up its program's next window.
    /// The heir is no menu: one may have the keyboard by then, but goes before that window.
    pub(crate) fn note_menu_pick(&mut self, w: WindowId) {
        let past_wm = |w| self.win(w).filter(|x| x.override_redirect);
        let typed = |x: &Window| x.x11().is_some_and(|x| is_menu(x.window_type()));
        // Wine types its menus as dialogs.
        if past_wm(w).is_some_and(|x| x.wants_focus() || typed(x)) {
            let heir = self.next_in_line(|w| past_wm(w).is_none());
            let to = |client| self.handover_from(heir, client, None);
            self.drop_handover = self.program_key(w).map(to);
        }
    }

    /// Notes `w` asked to close from outside it ([`mapfocus::CLOSE_ANSWER`]): its program's answer
    /// may take the keyboard from the focused window, and brings `w` up ([`State::reveal_owners`]).
    pub(crate) fn note_close_asked(&mut self, w: WindowId) {
        let Some(client) = self.program_key(w) else {
            return;
        };
        let now = std::time::Instant::now();
        let asked = mapfocus::Handover {
            inputs: None,
            within: mapfocus::CLOSE_ANSWER,
            ..self.handover_from(self.focused, client, None)
        };
        (self.close_answers).retain(|h| h.client != client && !h.lapsed(now));
        self.close_answers.push(asked.clone());
        if let Some(win) = self.win_mut(w) {
            win.close_asked = Some(asked);
        }
    }

    /// The owners up `w`'s chain, nearest first.
    pub(crate) fn owner_chain(&self, w: WindowId) -> Vec<WindowId> {
        std::iter::successors(self.parent_window(w), |&p| self.parent_window(p))
            .take(self.windows.len())
            .collect()
    }

    /// The newest close asked from outside an owner up `w`'s chain, which `w` mapping answers.
    pub(crate) fn answers_close(&self, w: WindowId) -> Option<mapfocus::Handover> {
        let marks =
            self.owner_chain(w).into_iter().filter_map(|p| self.win(p)?.close_asked.clone());
        marks.max_by_key(|a| a.at)
    }

    /// Box `w` answered the marks up its owner chain: they go, so its owners' later boxes do not
    /// bring them up again and Log Off may ask them once more.
    pub(crate) fn close_answered_by(&mut self, w: WindowId) {
        for p in self.owner_chain(w) {
            if let Some(win) = self.win_mut(p) {
                win.close_asked = None;
                win.may_ask_inside = false;
            }
        }
    }

    /// Brings up the owners `w` would map hidden under: a minimized one is restored behind the
    /// focus, on its own desktop, and a hidden tab selected, unless the keyboard is in its group
    /// and has moved or been used since the close; that tab's button asks for attention instead.
    pub(crate) fn reveal_owners(&mut self, w: WindowId) {
        let now = std::time::Instant::now();
        for p in self.owner_chain(w) {
            if !self.tabs.groups.is_hidden(p) {
                continue;
            }
            let held = (self.focused.map(|f| self.home(f)))
                .is_some_and(|f| self.tabs.groups.members_of(p).contains(&f));
            let handed = (self.win(p).and_then(|x| x.close_asked.as_ref()))
                .is_some_and(|a| a.hands_to(Some(a.client), self.focused, &self.turns, now));
            if held && !handed {
                self.ask_attention(p);
                return;
            }
            self.select_tab(p);
        }
        self.restore_owners(w);
    }

    /// The program a handover ([`mapfocus::Handover`]) is matched by: `w`'s Wayland client, or for
    /// an X11 window, whose client is Xwayland's and shared, its process (X-Resource), as in
    /// `serves_focus`.
    fn program_key(&self, w: WindowId) -> Option<usize> {
        let win = self.win(w)?;
        match win.wl_client() {
            Some(c) => Some(client_key(&c)),
            None => win.x11_pid.map(x11_key),
        }
    }

    /// The app scope of the start through Wine that X11 window `w`'s process runs in; None once
    /// the process ended.
    fn wine_scope(&self, w: WindowId) -> Option<String> {
        let pid = self.win(w)?.x11_live_pid()?;
        let unit = crate::sandbox::app_scope(pid, &self.xwayland.proc)?;
        reprisefs::wine::starts(&reprisebus::peer::scope_app(&unit)?).then_some(unit)
    }

    /// Whether X11 window `w`'s program runs in Wine, wherever it was started.
    pub(crate) fn runs_in_wine(&self, w: WindowId) -> bool {
        let file = || mapfocus::program_file(self.win(w)?.x11_live_pid()?);
        self.wine_scope(w).is_some()
            || file().is_some_and(|(file, _)| reprisefs::wine::is_loader(&file))
    }

    /// Who draws `w`, to know it when its program makes it again ([`mapfocus::Drawer`]).
    pub(crate) fn drawer(&self, w: WindowId) -> Option<mapfocus::Drawer> {
        let win = self.win(w)?;
        match win.wl_client() {
            Some(c) => Some(mapfocus::Drawer::Wayland(client_key(&c))),
            None => {
                (win.x11()).map(|x| mapfocus::Drawer::X11 { xid: x.window_id(), pid: win.x11_pid })
            }
        }
    }

    /// A press on the desktop gives it the keyboard ([`State::desktop_takes_keyboard`]) and is a
    /// turn; the desktop then holds it as a window would ([`State::desktop_pressed`]).
    pub fn focus_desktop(&mut self) {
        if self.desktop_takes_keyboard() {
            self.desktop_pressed = true;
            self.turns.pressed_desktop();
        }
    }

    /// Dialogs and the focused window go inactive and the seat's keyboard clears, so keys reach
    /// the icons (`keyroute`). False when an exclusive layer surface keeps the keyboard.
    pub fn desktop_takes_keyboard(&mut self) -> bool {
        if crate::layer::holds_keyboard(self) {
            return false;
        }
        self.drop_window_focus();
        self.deactivate_dialogs();
        true
    }

    /// The desktop holds the keyboard after a press on it, or with a name box open: no window took
    /// it since.
    pub fn desktop_holds(&self) -> bool {
        (self.desktop_pressed || self.is_renaming()) && self.focused.is_none()
    }

    /// Input went to Reprise itself (a bind, a pad button, a desktop switch, a pick): a turn,
    /// and the end of a press or drop on any client.
    pub fn input_to_reprise(&mut self) {
        self.turns.input_to(None);
        self.last_press.input_to(None);
    }

    /// A press, touch or tap goes to `client` (Reprise for None): a turn when it moves. One into a
    /// client ends the desktop's hold on the keyboard; Reprise's menus, boxes and taskbar keep it.
    pub fn pressed_into(
        &mut self,
        client: Option<&smithay::reexports::wayland_server::Client>,
        at: Point<f64, Logical>,
    ) {
        if client.is_some() {
            self.desktop_pressed = false;
            self.send_owed();
            self.press_again_for_client();
        }
        use smithay::reexports::wayland_server::Resource;
        // A tap on the on-screen keyboard types on.
        let im = self.ime.im.as_ref().and_then(|im| im.client());
        self.keys_nowhere &= client.is_some() && client == im.as_ref();
        let was = self.turns.count();
        self.turns.pressed(at);
        self.turns.input_to(client);
        self.note_password_input(client, was);
        crate::sessionend::used(self, client);
        self.pressed_for_inhibitors();
    }

    /// The focused window goes inactive and leaves the seat's keyboard. An
    /// exclusive layer surface keeps the seat.
    pub fn drop_window_focus(&mut self) {
        if !crate::layer::holds_keyboard(self) {
            self.enter_keyboard(None);
            self.layers_shell.focused = None;
        }
        if self.focused.is_some() {
            self.redraw_changed(|s| {
                s.unfocus();
                s.redraw_taskbars();
                crate::dim::frame(s);
            });
        }
    }

    /// No window is focused any more: the one that was goes inactive and its frame draws so,
    /// since nothing else redraws it while no window takes the focus, and a modal dialog lifted
    /// for the focus drops back ([`State::restack`]).
    pub(crate) fn unfocus(&mut self) {
        self.restored_used(None);
        if let Some(w) = self.focused.take() {
            self.close_answered = None;
            self.toplevels.dirty = true;
            self.set_activated(w, false);
            self.redraw_frame(w);
            self.restack();
        }
    }

    /// The shown fullscreen windows that lie over their screen's taskbar: until that bar or another
    /// window there, not one they own or one over a Reprise dialog, has the keyboard after them.
    fn screen_keepers(&self) -> Vec<WindowId> {
        let bound = self.bind_window();
        let bar = (self.bar_shared.keys).and_then(|k| self.bar(k.bar)).map(|b| &b.output);
        (self.windows.iter())
            .filter(|x| x.fullscreen && self.shown_here(x.id))
            .map(|x| x.id)
            .filter(|&k| bar.is_none() || self.fit_output(k).as_ref() != bar)
            .filter(|&k| bound == Some(k) || self.screen_takers(k).is_empty())
            .collect()
    }

    /// The windows that took their screen from fullscreen `k`, in `focus_order`'s order.
    fn screen_takers(&self, k: WindowId) -> Vec<WindowId> {
        let after = (self.focus_order.iter().position(|&w| w == k)).map_or(0, |i| i + 1);
        (self.focus_order[after..].iter().copied()).filter(|&w| self.takes_screen(w, k)).collect()
    }

    /// Whether `w`, given the keyboard after fullscreen `k`, takes their screen from it.
    fn takes_screen(&self, w: WindowId, k: WindowId) -> bool {
        let Some(win) = self.win(w) else {
            return false;
        };
        win.over_dialog.is_none()
            && (win.consent || !self.is_owner_of(k, w))
            && self.shown_here(w)
            && self.fit_output(w) == self.fit_output(k)
    }

    /// Whether `w` belongs in `layers.fullscreen`: one of the `keepers`, or on a keeper's screen a
    /// window it owns or a menu of its client. A consent prompt stays in `layers.prompts`, where
    /// no window of the asking program covers it.
    fn is_lifted(&self, w: WindowId, keepers: &[WindowId]) -> bool {
        let Some(win) = self.win(w) else {
            return false;
        };
        let goes_with = |k| {
            !win.consent
                && win.over_dialog.is_none()
                && (self.is_owner_of(k, w) || win.override_redirect && self.serves(w, k))
                && self.fit_output(w) == self.fit_output(k)
        };
        keepers.iter().any(|&k| k == w || goes_with(k))
    }

    /// Restacks when a fullscreen window got its screen back or lost it while the keyboard stayed
    /// where it is: a window moved between screens or desktops, went or came back. Whether
    /// anything moved.
    pub(crate) fn refresh_kept_screens(&mut self) -> bool {
        let keepers = self.screen_keepers();
        // One not mapped yet goes to its layer as it maps.
        let stale = self.windows.iter().filter(|x| x.mapped).any(|x| {
            let up = self.scene.parent(x.tree) == Some(self.layers.fullscreen);
            self.is_lifted(x.id, &keepers) != up
        });
        if !stale && self.sunk_takers().is_empty() {
            return false;
        }
        self.redraw_changed(|s| {
            if stale {
                s.restack();
            }
            for w in s.sunk_takers() {
                if let Some(tree) = s.win(w).map(|x| x.tree) {
                    s.scene.raise_to_top(tree);
                }
                s.raise_children(w);
            }
        });
        true
    }

    /// The windows that took a screen and one of which lies under the fullscreen window it took it
    /// from, in the order to raise them. One that had the keyboard before an owner of that window
    /// stays under it, as the owner brings it up.
    fn sunk_takers(&self) -> Vec<WindowId> {
        let place = |w: WindowId| {
            let tree = self.win(w)?.tree;
            let layer = self.scene.parent(tree)?;
            let at = (self.scene.children(layer).iter()).position(|&n| n == tree.node())?;
            Some((layer, at))
        };
        let mut sunk = Vec::new();
        for x in (self.windows.iter()).filter(|x| x.fullscreen && self.shown_here(x.id)) {
            let mut over = self.screen_takers(x.id);
            if let Some(i) = over.iter().rposition(|&w| self.is_owner_of(w, x.id)) {
                over.drain(..=i);
            }
            let under = |w: &WindowId| {
                (place(*w).zip(place(x.id))).is_some_and(|((l, a), (k, b))| l == k && a < b)
            };
            if over.iter().any(under) {
                sunk.extend(over);
            }
        }
        sunk
    }

    /// Puts `chain`, a window taking or giving up the keyboard and its owners outwards, last in
    /// `focus_order`. An owner on another screen than the window goes before the fullscreen window
    /// that keeps that screen: the keyboard did not come there.
    pub(crate) fn queue_chain(&mut self, chain: &[WindowId]) {
        let keepers = self.screen_keepers();
        self.focus_order.retain(|p| !chain.contains(p));
        for &o in chain.iter().rev() {
            self.insert_before(o, &self.kept_over(o, chain, &keepers));
        }
    }

    /// Those of `keepers` that keep the screen of `o`, one of `chain`, while the first of `chain`
    /// has the keyboard on another one.
    fn kept_over(&self, o: WindowId, chain: &[WindowId], keepers: &[WindowId]) -> Vec<WindowId> {
        (keepers.iter().copied())
            .filter(|k| !chain.contains(k))
            .filter(|&k| self.takes_screen(o, k) && !self.takes_screen(chain[0], k))
            .collect()
    }

    /// Whether `w` stays under a fullscreen window while `holder`, which it owns, has the keyboard
    /// on another screen.
    pub(crate) fn stays_under(&self, w: WindowId, holder: WindowId) -> bool {
        !(self.kept_over(w, &self.with_owners(holder), &self.screen_keepers())).is_empty()
    }

    /// Puts `w`, not in `focus_order`, before the first of `before` there, else last.
    fn insert_before(&mut self, w: WindowId, before: &[WindowId]) {
        let order = &mut self.focus_order;
        let at = (order.iter().position(|p| before.contains(p))).unwrap_or(order.len());
        order.insert(at, w);
    }

    /// Puts `w` in `focus_order` before `next` (None: last), and before a fullscreen window that
    /// keeps `w`'s screen, which `w` would take from it. A consent prompt takes it.
    pub(crate) fn queue_focus(&mut self, w: WindowId, next: Option<WindowId>) {
        // Out of the order first: where it stood, it may count as having the screen.
        self.focus_order.retain(|p| *p != w);
        let mut before: Vec<WindowId> = next.into_iter().collect();
        if self.win(w).is_some_and(|x| !x.consent) {
            let keepers = self.screen_keepers();
            before.extend(keepers.iter().filter(|&&k| self.takes_screen(w, k)));
        }
        self.insert_before(w, &before);
    }

    /// Runs before the focused window is raised: a tree lands on top of its new layer, an owned box
    /// over its owner. Walks all windows, as one that just left fullscreen still has to come down.
    pub fn restack(&mut self) {
        let keepers = self.screen_keepers();
        let mut came_up = Vec::new();
        let lifts = [self.focused_modal(), self.focused_answer()];
        let all: Vec<WindowId> = self.windows.iter().map(|w| w.id).collect();
        for w in all {
            let Some(win) = self.win(w) else {
                continue;
            };
            let want = if self.is_lifted(w, &keepers) {
                self.layers.fullscreen
            } else if win.over_dialog.is_some() {
                self.layers.menu
            } else if let Some(layer) = self.prompts_layer(w) {
                layer
            } else if win.override_redirect && self.serves_focus(w) {
                self.layers.popups
            } else if self.stays_on_top(w)
                || (lifts.iter().flatten()).any(|&m| m == w || self.is_owner_of(m, w))
            {
                self.layers.on_top
            } else if win.x11_kind() == Managed::Desktop {
                // Where a press on it brings it over no window.
                self.layers.bottom
            } else {
                self.layers.windows
            };
            let tree = win.tree;
            if self.scene.parent(tree) != Some(want) {
                self.scene.reparent(tree, want);
                came_up.extend(keepers.contains(&w).then_some(w));
                if want == self.layers.windows
                    && let Some(owner) = self.owner(w)
                {
                    self.stack_over_owner(w, owner);
                }
            }
        }
        for k in came_up {
            self.stack_family(k, k);
        }
        self.stack_prompts();
        crate::peek::hoist(self);
        crate::autohideview::poke(self);
        crate::notifyview::suppress_changed(self);
        self.sync_vrr();
    }

    /// Whether `w` is in the focused window's family or from its client: its override-redirect
    /// windows stack over the focused one even when that one is kept on top or a lifted modal.
    fn serves_focus(&self, w: WindowId) -> bool {
        self.focused.is_some_and(|f| self.serves(w, f))
    }

    /// Whether `w` is in `f`'s family or from its client.
    fn serves(&self, w: WindowId, f: WindowId) -> bool {
        if self.home(w) == self.home(f) {
            return true;
        }
        let (Some(a), Some(b)) = (self.win(w), self.win(f)) else {
            return false;
        };
        match (&a.kind, &b.kind) {
            (Kind::Xdg(x), Kind::Xdg(y)) => {
                use smithay::reexports::wayland_server::Resource;
                let x = x.wl_surface().client().map(|c| c.id());
                x.is_some() && x == y.wl_surface().client().map(|c| c.id())
            }
            (Kind::X11(_), Kind::X11(_)) => a.x11_pid.is_some() && a.x11_pid == b.x11_pid,
            _ => false,
        }
    }

    /// The outermost owned modal dialog the focused window is or sits over: while it has the
    /// focus no on-top window hides it.
    pub(crate) fn focused_modal(&self) -> Option<WindowId> {
        let mut at = self.focused?;
        let mut modal = None;
        for _ in 0..=self.windows.len() {
            let owner = self.owner(at);
            if owner.is_some() && self.win(at).is_some_and(|x| x.is_modal()) {
                modal = Some(at);
            }
            match owner {
                Some(o) => at = o,
                None => break,
            }
        }
        modal
    }

    /// The focused window, when a close answer gave it the keyboard ([`State::note_close_asked`]):
    /// it stacks over an on-top asker as a focused modal does, since a program's save box may
    /// have no modal hint.
    fn focused_answer(&self) -> Option<WindowId> {
        self.close_answered.filter(|&w| self.focused == Some(w))
    }

    /// Focus and raise `w`, showing its desktop first. A window a modal dialog covers
    /// ([`State::modal_target`]) brings its family up with the dialog on top, and the dialog
    /// takes the focus. An owned window brings its family up under it the same way. A window
    /// picked from outside it comes up through [`State::pick_window`].
    pub fn focus_window(&mut self, w: WindowId) {
        self.focus_with(w, Keys::Itself);
    }

    /// [`State::focus_window`] with the keyboard going to [`State::last_holder`]. A press inside
    /// `w` takes it from `w`'s own Find box instead.
    pub fn focus_family(&mut self, w: WindowId) {
        self.focus_with(w, Keys::LastHolder);
    }

    /// Brings up `w`, picked from outside it (its task button, a switcher): with the keyboard on
    /// [`State::last_holder`], or on `w` itself while its family has it, which is the way back
    /// from a Find box by key.
    pub(crate) fn pick_window(&mut self, w: WindowId) {
        let home = self.home(w);
        let held = (self.bind_window()).is_some_and(|f| self.home(f) == home);
        self.bring_up_with(w, if held { Keys::Itself } else { Keys::LastHolder });
    }

    /// Brings up `w`, named by its own program, with the keyboard on it: an editor that raises
    /// itself for a file just opened means the document, not its Find box.
    pub(crate) fn bring_up_named(&mut self, w: WindowId) {
        self.bring_up_with(w, Keys::Itself);
    }

    /// Restores minimized `w`, else focuses it. A tab its group hides shows in the group's place.
    pub(crate) fn bring_up_with(&mut self, w: WindowId, keys: Keys) {
        if self.win(w).is_some_and(|x| x.minimized && !x.tab_hidden) {
            self.restore_with(w, keys);
        } else {
            self.focus_with(w, keys);
        }
    }

    /// Puts `w` last in `focus_order` with the window [`State::focus_family`] would give the
    /// keyboard.
    pub(crate) fn queue_family(&mut self, w: WindowId) {
        self.queue_chain(&self.with_owners(self.last_holder(w)));
    }

    /// `w` and the windows that own it, outwards.
    pub(crate) fn with_owners(&self, w: WindowId) -> Vec<WindowId> {
        let mut chain = vec![w];
        while let Some(o) =
            (chain.last().and_then(|&x| self.owner(x))).filter(|o| !chain.contains(o))
        {
            chain.push(o);
        }
        chain
    }

    pub(crate) fn focus_with(&mut self, w: WindowId, keys: Keys) {
        if self.keys_nowhere {
            return self.open_without_keyboard(w, None);
        }
        self.redraw_changed(|s| {
            s.raise_and_focus(w, keys);
            crate::dim::frame(s);
        });
    }

    fn raise_and_focus(&mut self, owner: WindowId, keys: Keys) {
        self.restored_used(Some(owner));
        // A tab its group hides (or a window it owns) shows in the group's place
        // first, coming up with the group if minimized.
        let home = self.home(owner);
        if self.tabs.groups.is_hidden(home) {
            self.select_tab(home);
            if self.win(home).is_some_and(|x| x.minimized) {
                self.restore_with(home, keys);
                return;
            }
        }
        self.restore_owners(owner);
        if let Some(d) = self.desktop_of(owner)
            && d != self.desktops.current
        {
            self.show_desktop(d, true);
        }
        let w = match keys {
            Keys::Itself => self.modal_target(owner),
            // Once `owner` shows, so a fullscreen window over it counts.
            Keys::LastHolder => self.modal_target(self.last_holder(owner)),
        };
        let cleared =
            self.clear_attention(owner) | self.clear_attention(w) | self.clear_attention(home);
        if w != owner || self.owner(w).is_some() {
            if let Some(tree) = self.win(home).map(|x| x.tree) {
                self.scene.raise_to_top(tree);
            }
            self.raise_children(home);
            // Its owners take the keyboard back in turn as it and they close (`focus_top`).
            self.queue_chain(&self.with_owners(w));
        }
        let Some(tree) = self.win(w).map(|x| x.tree) else {
            return;
        };
        self.deactivate_dialogs();
        if self.focused == Some(w) {
            self.scene.raise_to_top(tree);
            self.raise_children(w);
            self.stack_prompts();
            // Already active, but something may have taken the keyboard since; the seat
            // is the source of truth.
            let surface = self.win(w).map(|x| x.wl_surface().clone());
            let held = self.keyboard().current_focus();
            if held != surface {
                self.claim_keyboard(w);
            }
            self.refocus_x11(w);
            if cleared {
                self.redraw_taskbars();
            }
            return;
        }
        // The window taking the focus takes the keyboard from a balloon's reply field, left open.
        crate::notifyview::blur(self);
        // The clock's popup owns every press, so it closes when a window takes the keyboard.
        crate::calendarview::close(self);
        let prev = self.focused;
        self.focused = Some(w);
        self.ping_focused();
        self.desktop_pressed = false;
        if let Some(x) = self.win_mut(w) {
            x.keyboard_seq = Some(crate::taskbar::next_seq());
            x.held = None;
        }
        for x in self.with_owners(w) {
            if let Some(x) = self.win_mut(x) {
                x.behind = false;
            }
        }
        self.end_wait(w);
        self.toplevels.dirty = true;
        self.focus_order.retain(|p| *p != w);
        self.focus_order.push(w);
        // The guard decides the layer, and the keyboard entering below starts it.
        if self.is_listed_box(w) {
            self.keyring_grant.arm_window(w);
        }
        self.restack();
        self.scene.raise_to_top(tree);
        self.raise_children(w);
        self.stack_prompts();
        if let Some(prev) = prev {
            if let Some(p) = self.win_mut(prev) {
                p.launch = None;
            }
            if self.close_answered == Some(prev) {
                self.close_answered = None;
            }
            self.set_activated(prev, false);
            self.redraw_frame(prev);
        }
        self.set_activated(w, true);
        self.claim_keyboard(w);
        // After the claim, which ends a withhold the caption would draw inactive under.
        self.redraw_frame(w);
        self.restore_layout(w);
        self.redraw_taskbars();
    }

    /// Whether `w`'s launch ([`Self::takes_focus_on_map`]) was a user's act, not a start the
    /// session made on its own.
    pub fn launched_by_user(&self, w: WindowId) -> bool {
        (self.win(w).and_then(|x| x.launch.as_ref())).is_some_and(|l| !l.at_login())
    }

    /// Whether the first log on's Welcome has the keyboard: the startup programs' windows open
    /// behind it.
    fn welcome_holds(&self) -> bool {
        (self.focused.and_then(|f| self.win(f))).is_some_and(|x| {
            x.app_id() == WELCOME && x.launch.as_ref().is_some_and(mapfocus::Launch::at_login)
        })
    }

    /// Whether `w`, mapping at `now`, is handed the keyboard: by its program's window that left
    /// with it or a drop its program took, and as the answer to a close asked from outside.
    pub(crate) fn handed(&self, w: WindowId, now: std::time::Instant) -> (bool, bool) {
        let reprise = self.reprise_types() || self.desktop_holds();
        let hands = |h: &mapfocus::Handover| !reprise && self.hands_on(h, w, now);
        // The session end's box leaves the keyboard to a question it waits for.
        let boxed = crate::sessionend::box_has_keys(self);
        let key = self.program_key(w);
        let answers =
            |h: &mapfocus::Handover| hands(h) || boxed && h.hands_to(key, h.heir, &self.turns, now);
        let left = self.focus_handover.as_ref().is_some_and(hands);
        (left || self.dropped_on(w, now), self.close_answers.iter().any(answers))
    }

    /// Whether `h` hands the keyboard to `w` at `now`, whatever box of Reprise's has the keys.
    fn hands_on(&self, h: &mapfocus::Handover, w: WindowId, now: std::time::Instant) -> bool {
        let same_start = h.wine.is_some() && h.wine == self.wine_scope(w);
        let key = if same_start { Some(h.client) } else { self.program_key(w) };
        let to = |key| h.hands_to(key, self.keyed_window(), &self.turns, now);
        // Of the process that draws the icons only tips come.
        let other = self.client_pid(w).filter(|&p| !crate::tray::draws_x11(self, p));
        to(key) || to(other.and_then(wine_key))
    }

    /// Whether the drop that the program of `w` took gives `w` the keyboard.
    pub(crate) fn dropped_on(&self, w: WindowId, now: std::time::Instant) -> bool {
        // A drag off the desktop leaves the keyboard with it. A sticky note, not a box of one,
        // still needs a token.
        let note = self.win(w).is_some_and(|x| x.is_note() && x.parent_handle().is_none());
        !self.reprise_types()
            && !note
            && self.drop_handover.as_ref().is_some_and(|h| self.hands_on(h, w, now))
    }

    /// Whether `w`, mapping, takes the keyboard (`mapfocus::takes_focus`);
    /// `activated` is the trusted activation presented before the map. Uses up its
    /// launch either way; the window holds it until the focus first leaves it, and
    /// hands it back if it withdraws before that (`forget_window`).
    pub fn takes_focus_on_map(&mut self, w: WindowId, activated: bool) -> bool {
        #[cfg(test)]
        WEIGHED.with(|n| n.set(n.get() + 1));
        let new_pid = self.client_pid(w);
        let reprise = self.reprise_types() || self.desktop_holds();
        let (key, now) = (self.program_key(w), std::time::Instant::now());
        let (left, answer) = self.handed(w, now);
        let turns = self.turns.count();
        if left {
            self.focus_handover = None;
            self.drop_handover = None;
        }
        (self.close_answers).retain(|h| !h.lapsed(now) && !(answer && Some(h.client) == key));
        if answer {
            self.close_answered = Some(w);
        }
        let (lineage, session) = new_pid.map(mapfocus::lineage).unwrap_or_default();
        let mark = self.start_mark(w);
        let launch = mapfocus::take_recorded_launch(&lineage, session, mark.as_deref(), turns);
        if let Some(win) = self.win_mut(w) {
            win.launch = launch.clone();
        }
        let started = launch.is_none()
            && (self.app_of(w))
                .is_some_and(|id| mapfocus::take_app_start(&id, turns, self.turns.inputs()));
        let holder = self.holder_over(w);
        let new_prompt = self.prompt_pid(w);
        let keyring = new_prompt.is_some_and(mapfocus::runs_prompter);
        let new = mapfocus::Arrival {
            activated,
            client: self.connection_key(w),
            lineage: &lineage,
            session,
            launched: started || launch.as_ref().is_some_and(|l| self.launch_counts(l)),
            prompt: keyring
                || new_prompt.is_some_and(|pid| {
                    mapfocus::is_prompt_window(pid, self.win(w).is_some_and(|x| x.device_prompt))
                }),
            handed: left || answer,
            note: self.win(w).is_some_and(crate::window::Window::is_note),
            parented: self.win(w).is_some_and(|x| x.parent_handle().is_some()),
        };
        let typed = self.typed(w);
        let takes = mapfocus::takes_focus(&new, holder)
            || !reprise && self.listed_prompt(w, now)
            || typed.is_some()
            || holder
                .and_then(|h| h.pid)
                .is_some_and(|f| mapfocus::serves_multiplexer(&lineage, f));
        typed.into_iter().for_each(Typed::came_up);
        // Minimised, the prompt would leave its program waiting with nothing on screen.
        if keyring && let Some(win) = self.win_mut(w) {
            win.dialog_tag = crate::window::DialogTag::Fixed;
            self.ownership_changed(w);
        }
        if !takes {
            // A launch it did not use is no launch to hand back when it withdraws.
            if let Some(win) = self.win_mut(w) {
                win.launch = None;
            }
            log::info!(
                "window {w:?} ({:?}, pid {new_pid:?}) maps behind the focused one",
                self.win(w).map(|x| x.app_id()).unwrap_or_default()
            );
        }
        takes
    }

    /// Notes the user's Enter, which went to `client`: a command typed in the window in front may
    /// begin now.
    pub(crate) fn note_enter(&mut self, client: Option<&wayland_server::Client>) {
        use wayland_server::Resource;
        let front = self.focused.filter(|&f| {
            let hears = self.win(f).and_then(|x| x.wl_surface().client());
            hears.is_some() && hears.as_ref() == client
        });
        self.turns.enter = front.map(|f| (f, mapfocus::since_boot()));
        if let Some(f) = front {
            self.note_menu_pick(f);
        }
    }

    /// The process of the window in front, where the user's newest input is an Enter into it, and
    /// when that was.
    fn entered(&self) -> Option<(i32, std::time::Duration)> {
        let (w, at) = self.turns.enter?;
        let holds = self.focused == Some(w) && self.layers_shell.focused.is_none();
        Some((self.client_pid(w).filter(|_| holds)?, at))
    }

    /// Whether `pid` runs below the terminal `front` or in its multiplexer. None where nothing
    /// above it tells its terminal.
    fn runs_below(&self, front: i32, pid: i32) -> Option<bool> {
        let lineage = mapfocus::lineage(pid).0;
        // Two terminals share a scope when one started the other.
        match self.drawing_ancestor(&lineage[1..]) {
            Some(terminal) => Some(terminal == front),
            None => mapfocus::serves_multiplexer(&lineage, front).then_some(true),
        }
    }

    /// Whether `pid` is a command that the user started in the terminal `front`: it began `at` the
    /// Enter or after, below it, in its multiplexer, or detached in the scope of it or its tab.
    fn began_in(&self, front: i32, at: std::time::Duration, pid: i32) -> bool {
        let below = |pid| self.runs_below(front, pid);
        let left_in_scope = || {
            let mates = mapfocus::scope_mates(pid);
            mates.contains(&front) || mates.into_iter().any(|p| below(p) == Some(true))
        };
        mapfocus::began(pid).is_some_and(|began| began >= at)
            && below(pid).unwrap_or_else(left_in_scope)
    }

    /// Notes that the program of `data` connects: a command typed in the terminal in front may
    /// hand what it was asked to a running copy ([`State::typed`]).
    pub(crate) fn note_command(&mut self, data: &crate::compositor::ClientState) {
        let Some((front, at)) = self.entered().filter(|_| !data.sandbox.sandboxed()) else {
            return;
        };
        let command = data.peer_pid().filter(|&pid| self.began_in(front, at, pid));
        if let Some(file) = command.and_then(mapfocus::program_file) {
            mapfocus::command_connected(file, self.turns.count(), self.turns.inputs());
        }
    }

    /// How `w` comes up for a command typed in the terminal in front, if it does.
    pub(crate) fn typed(&self, w: WindowId) -> Option<Typed> {
        let ((front, at), pid) = self.entered().zip(self.client_pid(w))?;
        let host = self.win(w).is_some_and(|x| match x.wl_client() {
            Some(c) => !crate::sandbox::client_sandboxed(&c),
            None => crate::sandbox::x11_host(pid, &self.xwayland.proc),
        });
        let young = |began| mapfocus::since_boot() < began + mapfocus::COMMAND_GRACE;
        // `ssh -f` detaches once its session is open.
        let of_terminal =
            |p| self.runs_below(front, p) == Some(true) || self.began_in(front, at, p);
        if !host {
            None
        } else if mapfocus::began(pid).is_some_and(young) && self.began_in(front, at, pid)
            || young(at) && mapfocus::ssh_sessions(pid).into_iter().any(of_terminal)
        {
            Some(Typed::Itself)
        } else {
            let waits = |file: &_| mapfocus::command_waits(file, self.turns.inputs());
            mapfocus::program_file(pid).filter(waits).map(Typed::RunningCopy)
        }
    }

    /// What ties `w` to its start where its process no longer does: an X11 window's startup id, or
    /// the app scope its Wayland client connected from.
    pub(crate) fn start_mark(&self, w: WindowId) -> Option<String> {
        let win = self.win(w)?;
        win.x11_startup.clone().or_else(|| {
            let client = win.wl_client()?;
            client.get_data::<crate::compositor::ClientState>()?.sandbox.scope.clone()
        })
    }

    /// Whether Reprise itself has the keyboard, in a dialog or the taskbar.
    pub(crate) fn reprise_types(&self) -> bool {
        self.dialogs.active || self.bar_shared.keys.is_some()
    }

    /// `w`'s Wayland connection; None for an X11 window, as every one of them is Xwayland's.
    fn connection_key(&self, w: WindowId) -> Option<usize> {
        self.win(w)?.wl_client().map(|c| client_key(&c))
    }

    /// Who holds the keyboard as `w` maps.
    fn holder_over(&self, w: WindowId) -> Option<mapfocus::Holder> {
        self.holder_in(self.focused, w)
    }

    /// Who holds the keyboard over `w` with `front` in front.
    fn holder_in(&self, front: Option<WindowId>, w: WindowId) -> Option<mapfocus::Holder> {
        let window = (front.or_else(|| self.keys_rest_on()))
            .filter(|&f| self.win(f).is_some_and(|f| f.mapped && !f.hidden()))
            .map(|f| mapfocus::Holder {
                client: self.connection_key(f),
                pid: self.client_pid(f),
                owns: self.is_owner_of(f, w),
            });
        mapfocus::holder(self.reprise_types() || self.desktop_holds(), window)
    }

    /// The newest window opened under the lock that takes the keyboard from `front` at the unlock,
    /// as it would have at its map: one of `front`'s program or one that `front` owns.
    pub(crate) fn take_opened_locked(&mut self, front: Option<WindowId>) -> Option<WindowId> {
        let opened: Vec<WindowId> = (self.windows.iter_mut())
            .filter_map(|x| std::mem::take(&mut x.opened_locked).then_some(x.id))
            .collect();
        front?;
        let from_program = |w: WindowId| {
            let (lineage, session) = self.client_pid(w).map(mapfocus::lineage).unwrap_or_default();
            let client = self.connection_key(w);
            let new =
                mapfocus::Arrival { client, lineage: &lineage, session, ..Default::default() };
            mapfocus::takes_focus(&new, self.holder_in(front, w))
        };
        (opened.into_iter())
            .filter(|&w| self.falls_to(w) && !self.x11_shown_unfocused(w))
            .filter(|&w| !self.win(w).is_some_and(Window::refuses_input))
            .filter(|&w| !self.held_under_prompt(w) && from_program(w))
            .max_by_key(|&w| self.win(w).map(|x| x.map_seq))
    }

    /// The focused window, where X11 window `w` is another one of its program: of its process, or
    /// of its family where a process is unknown.
    pub(crate) fn focused_beside(&self, w: WindowId) -> Option<WindowId> {
        let f = self.focused.filter(|&f| f != w)?;
        let (new, front) = (self.win(w)?, self.win(f)?);
        (new.x11()).and(front.x11())?;
        let own = match (new.x11_pid, front.x11_pid) {
            (Some(a), Some(b)) => a == b,
            _ => self.home(w) == self.home(f),
        };
        own.then_some(f)
    }

    /// Whether a press on `w` gives it the keyboard. X11 leaves an override-redirect window to its
    /// program, which grabs the keyboard or moves the X focus itself: one that has no use for the
    /// keyboard, or whose program is in front, moves nothing.
    pub(crate) fn focuses_on_press(&self, w: WindowId) -> bool {
        use smithay::xwayland::xwm::WmInputModel::GloballyActive;
        self.win(w).is_some_and(|x| {
            // Wine activates a window that it hears is active, which closes a completion list
            // before the press comes to it. One that wants the keyboard asks for it then.
            let itself = x.x11().is_some_and(|x| x.input_model() == GloballyActive);
            let waits = itself && x.keyboard_seq.is_none() && self.x11_shown_unfocused(w);
            let programs = x.override_redirect || waits;
            x.wants_focus() && !(programs && self.focused_beside(w).is_some())
        })
    }

    /// Whether override-redirect `w`, mapping, takes the keyboard: as a press would give it, where
    /// a toplevel would take it ([`Self::takes_focus_on_map`]), but for one that only names the
    /// focused window as its parent. A launcher the user started needs it, since Xwayland hears its
    /// grab's keys only while an X11 window has the keyboard. The launch stays for the program's
    /// main window.
    pub(crate) fn override_redirect_takes_focus(&self, w: WindowId) -> bool {
        if self.desktop_locked() || !self.focuses_on_press(w) {
            return false;
        }
        let holder = (self.holder_over(w)).map(|h| mapfocus::Holder { owns: false, ..h });
        self.process_takes_focus(self.client_pid(w), holder)
    }

    /// Whether process `pid` takes the keyboard from `holder` with a window it maps now: the
    /// holder's program started it, or the user did and has not turned since. Its launch stays.
    fn process_takes_focus(&self, pid: Option<i32>, holder: Option<mapfocus::Holder>) -> bool {
        let (lineage, session) = pid.map(mapfocus::lineage).unwrap_or_default();
        let launch = mapfocus::peek_launch(&lineage, session, self.turns.count());
        let new = mapfocus::Arrival {
            lineage: &lineage,
            session,
            launched: launch.is_some_and(|l| self.launch_counts(&l)),
            ..Default::default()
        };
        mapfocus::takes_focus(&new, holder)
            || (holder.and_then(|h| h.pid))
                .is_some_and(|f| mapfocus::serves_multiplexer(&lineage, f))
    }

    /// Whether the user started process `pid`, or picked it in the tray, and has not turned since.
    pub(crate) fn started_by_user(&self, pid: Option<i32>) -> bool {
        self.process_takes_focus(pid, Some(mapfocus::Holder::default()))
    }

    /// Whether box `w`, coming up over `front`, gets no keyboard: the user types into `front`
    /// (docs/security.md).
    pub(crate) fn keys_meant_elsewhere(&self, w: WindowId, front: Option<WindowId>) -> bool {
        self.prompts_elsewhere(w, front) || self.turned_from_join(w, front)
    }

    /// Whether `w`, which its program put up by itself, comes up while a box of Reprise's or a
    /// program's field takes what is typed.
    pub(crate) fn comes_over_field(&self, w: WindowId) -> bool {
        let own = || match self.field_letter_route() {
            KeyRoute::Field(Editor::Rename) => self.desktop_has_keyboard(),
            route => matches!(route, KeyRoute::Field(_)),
        };
        self.win(w).is_some_and(|x| x.unasked) && (own() || self.client_field().is_some())
    }

    /// Whether `w` is the box for the key of a network the user is joining, and they turned to
    /// another program since.
    fn turned_from_join(&self, w: WindowId, front: Option<WindowId>) -> bool {
        self.win(w).is_some_and(|x| x.device_prompt)
            && self.prompt_pid(w).is_some_and(mapfocus::joins_networks)
            && !self.turns.joining()
            && (self.holder_in(front, w))
                .is_some_and(|h| !h.pid.is_some_and(mapfocus::joins_networks))
    }

    /// Whether `w`, coming up over `front` right after input, is a prompt for a program that the
    /// user is not using. A network key's box goes by [`State::turned_from_join`].
    fn prompts_elsewhere(&self, w: WindowId, front: Option<WindowId>) -> bool {
        let Some((own, x)) = self.prompt_pid(w).zip(self.win(w)) else {
            return false;
        };
        let now = std::time::Instant::now();
        if !mapfocus::is_prompt_window(own, x.device_prompt)
            || mapfocus::joins_networks(own)
            || !self.turns.input_within(mapfocus::JUST_TYPED, now)
        {
            return false;
        }
        let Some(holder) = self.holder_in(front, w) else {
            return false;
        };
        let asker = x.asked_by.as_ref();
        let pid = asker.and_then(|a| a.pid).and_then(|p| i32::try_from(p).ok());
        let app = asker.and_then(|a| a.app_id.as_deref());
        // Reprise itself asks for the password of a restart, say.
        let reprise =
            self.turns.last_to() == Some(None) && pid == i32::try_from(std::process::id()).ok();
        if reprise || pid.is_some_and(mapfocus::mounts_for_others) && self.turns.just_pressed(now) {
            return false;
        }
        let last = self.turns.last_pid();
        if x.app_id() == crate::keymonitor::ADMIN_PROMPT {
            let in_use = |pid| {
                let (lineage, session) = mapfocus::lineage(pid);
                let started = mapfocus::peek_launch(&lineage, session, self.turns.count())
                    .is_some_and(|l| !l.closed && self.launch_counts(&l));
                let picked = (self.layers_shell.picked)
                    .is_some_and(|(p, n)| lineage.contains(&p) && n == self.turns.count());
                // Started from the terminal in front, it is another program once it draws windows.
                let itself = app.is_none()
                    && (self.drawing_ancestor(&lineage)).is_none_or(|d| holder.pid == Some(d));
                let new = mapfocus::Arrival { lineage: &lineage, session, ..Default::default() };
                let in_front = mapfocus::takes_focus(&new, Some(holder))
                    || holder.pid.is_some_and(|f| mapfocus::serves_multiplexer(&lineage, f));
                // The mount after an unlock, whose passphrase box closed.
                let goes_on = mapfocus::is_drives(pid)
                    && last.is_some_and(|l| l == own || l == pid)
                    && self.password_typed_at(pid).is_some();
                started || picked || itself && in_front || goes_on
            };
            return !(pid.is_some_and(in_use)
                || app.is_some_and(|app| self.shows_app(front, app, false)));
        }
        let used = |pid| self.process_takes_focus(Some(pid), Some(holder)) || last == Some(pid);
        // The pid of a Flatpak's request is its bus proxy's, which hears no input. The question
        // about the background has none, as no program asks it.
        let heard = |app| {
            let last = self.turns.last_to().flatten().filter(|_| pid.is_some());
            last.is_some_and(|c| self.program_of(c).runs_as(None, Some(app)))
        };
        !([Some(own), pid].into_iter().flatten().any(used)
            || app.is_some_and(|app| self.shows_app(front, app, true) || heard(app)))
    }

    /// The first process of `lineage` with an X11 window or a Wayland connection, which stays when
    /// its windows close.
    fn drawing_ancestor(&self, lineage: &[i32]) -> Option<i32> {
        let mut clients = Vec::new();
        self.dh.backend_handle().with_all_clients(|c| clients.push(c));
        let x11 = self.windows.iter().filter_map(Window::x11_live_pid);
        let drawing: Vec<i32> =
            clients.iter().filter_map(|c| self.pid_of_client(c)).chain(x11).collect();
        lineage.iter().copied().find(|p| drawing.contains(p))
    }

    /// Whether the location prompt for `app` gets no keyboard: the user types into another program.
    pub(crate) fn locates_elsewhere(&self, app: &str) -> bool {
        let held = self.focused.is_some() || self.reprise_types() || self.desktop_holds();
        held && self.turns.input_within(mapfocus::JUST_TYPED, std::time::Instant::now())
            && !self.shows_app(self.focused, app, true)
    }

    /// Whether `front`, no dialog over it, is of the program xdg-desktop-portal calls `app`: its
    /// sandbox's app, or with `by_entry` outside one the desktop entry its app id names.
    fn shows_app(&self, front: Option<WindowId>, app: &str, by_entry: bool) -> bool {
        if self.reprise_types() || self.desktop_holds() {
            return false;
        }
        let Some(front) = front.and_then(|f| self.win(f)) else {
            return false;
        };
        if let Ok(Some(own)) = crate::sandbox::window_app(front, &self.xwayland.proc) {
            return own == app;
        }
        by_entry
            && (self.desktop_id_of(app)).is_some_and(|id| {
                self.desktop_id_of(&front.app_id()).as_ref() == Some(&id)
                    && crate::sandbox::may_claim(front, &id)
            })
    }

    /// `Some(on top)` where `w`, mapping, gets no keyboard, as its program asks: what would have
    /// given it that stays for its program's next window. None weighs it as any other.
    pub(crate) fn opens_unfocused(&self, w: WindowId, activated: bool, kept: bool) -> Option<bool> {
        if self.win(w)?.opens_keyless() {
            return Some(true);
        }
        let front = (self.focused.filter(|&f| f != w).and_then(|f| self.win(f)))
            .filter(|f| f.mapped && !f.hidden());
        front.filter(|_| self.x11_shown_unfocused(w))?;
        if self.focused_beside(w).is_some() {
            return Some(true);
        }
        if kept {
            return None;
        }
        let pid = self.client_pid(w);
        let (lineage, session) = pid.map(mapfocus::lineage).unwrap_or_default();
        let startup = self.win(w).and_then(|x| x.x11_startup.as_deref());
        let turns = self.turns.count();
        let launch = mapfocus::take_recorded_launch(&lineage, session, startup, turns);
        let (left, answer) = self.handed(w, std::time::Instant::now());
        let new = mapfocus::Arrival {
            activated,
            lineage: &lineage,
            session,
            launched: launch.as_ref().is_some_and(|l| self.launch_counts(l)),
            handed: left || answer,
            ..Default::default()
        };
        let holder = self.holder_over(w);
        let takes = mapfocus::takes_focus(&new, holder)
            || (holder.and_then(|h| h.pid))
                .is_some_and(|f| mapfocus::serves_multiplexer(&lineage, f))
            || self.typed(w).is_some();
        match (launch, pid) {
            (Some(l), _) => mapfocus::give_back(l.left_by(&lineage, session), turns),
            (None, Some(pid)) if activated => mapfocus::grant(pid, turns),
            _ => {}
        }
        Some(takes)
    }

    /// Brings mapped `w`, whose start (`activated`: by a token) is heard only now, up as it would
    /// have opened, where its program asks that it not be given the keyboard. False for any other
    /// window ([`Self::opens_unfocused`]).
    pub(crate) fn raise_unfocused(&mut self, w: WindowId, activated: bool) -> bool {
        let Some(on_top) = self.opens_unfocused(w, activated, false) else {
            return false;
        };
        if on_top && self.shown_here(w) && !self.desktop_locked() {
            self.redraw_changed(|s| {
                s.clear_attention(w);
                s.map_on_top_unfocused(w);
                s.redraw_taskbars();
            });
        }
        true
    }

    /// Puts `w`, mapped on top without the keyboard, over the focused window and next after it in
    /// `focus_order`.
    pub(crate) fn map_on_top_unfocused(&mut self, w: WindowId) {
        self.queue_focus(w, self.focused);
        self.raise_over_focus(w);
    }

    /// Puts `w` over the focused window. One that a fullscreen window still covers asks for
    /// attention.
    pub(crate) fn raise_over_focus(&mut self, w: WindowId) {
        let Some(tree) = self.win(w).map(|x| x.tree) else {
            return;
        };
        self.scene.raise_to_top(tree);
        self.raise_children(w);
        let lifted = self.focused_modal().or(self.focused_answer());
        if lifted.is_some() && self.scene.parent(tree) == Some(self.layers.on_top) {
            self.stack_behind_focus(w);
        }
        if self.held_under_prompt(w) {
            self.raise_front_prompt();
        }
        if (self.screen_keepers().iter()).any(|&k| self.takes_screen(w, k)) {
            self.ask_attention(w);
        }
    }

    /// Whether launch `l` may focus a window: not a start of the first log on's behind Welcome.
    fn launch_counts(&self, l: &mapfocus::Launch) -> bool {
        !(l.at_login() && self.welcome_holds())
    }

    /// Mapped X11 window `w` told startup id `id` only now: it takes the launch `id` names, and
    /// the keyboard with it, as [`Self::takes_focus_on_map`] would have given it.
    pub fn take_launch_late(&mut self, w: WindowId, id: &str) {
        if self.raise_unfocused(w, false) {
            return;
        }
        let turns = self.turns.count();
        let Some(launch) = mapfocus::take_recorded_launch(&[], None, Some(id), turns) else {
            return;
        };
        if self.focused != Some(w) && !self.desktop_locked() {
            match self.held_under_prompt(w) {
                true => self.place_under_prompt(w),
                false => self.focus_window(w),
            }
        }
        if let Some(win) = self.win_mut(w).filter(|x| x.launch.is_none()) {
            win.launch = Some(launch);
        }
    }

    /// Whether `w` is a modal xdg-dialog box of a `[focus] prompts` program.
    fn is_listed_box(&self, w: WindowId) -> bool {
        let modal =
            self.win(w).is_some_and(|x| matches!(x.kind, crate::window::Kind::Xdg(_)) && x.modal);
        modal
            && (self.prompt_pid(w))
                .is_some_and(|pid| mapfocus::runs_listed_prompt(pid, &self.config.focus.prompts))
    }

    /// Whether `w`, mapping at `now`, is such a box soon after the user's press or key into a
    /// program, or before their first turn since log on, as the session's own starts count.
    pub(crate) fn listed_prompt(&self, w: WindowId, now: std::time::Instant) -> bool {
        let untouched =
            self.turns.count() == crate::activation::LOGIN_TURNS && !self.welcome_holds();
        (untouched || self.turns.client_input_within(mapfocus::PROMPT_INPUT, now))
            && self.is_listed_box(w)
    }

    /// Notes `w`, mapping, where it is the keyring's prompt, before anything decides where it goes,
    /// so a window mapping while locked or on another desktop counts too.
    pub fn keyring_on_map(&mut self, w: WindowId) {
        if !self.prompt_pid(w).is_some_and(mapfocus::runs_prompter) {
            return;
        }
        if let Some(serial) = self.keyring_grant.map(w, std::time::Instant::now()) {
            log::info!("window {w:?} is the keyring's armed prompt {serial}");
        }
    }

    /// Carries out reprise-netagent's `call` on the keyring prompt's slot
    /// ([`mapfocus::KeyringGrant`]): the serial of an `Arm`, 0 for the rest.
    pub fn keyring_call(&mut self, call: crate::tray::KeyringCall) -> u64 {
        use crate::tray::KeyringCall;
        match call {
            KeyringCall::Arm => {
                let serial = self.keyring_grant.arm(std::time::Instant::now());
                log::info!("the keyring's next prompt window is the network agent's ({serial})");
                return serial;
            }
            KeyringCall::Disarm(serial) => {
                if self.keyring_grant.disarm(serial) {
                    log::info!(
                        "the keyring's prompt {serial} is over before a window took the keyboard"
                    );
                }
            }
            KeyringCall::Close(serial) => {
                if let Some(w) = self.keyring_grant.close(serial) {
                    log::info!("closing the keyring's withdrawn prompt {serial} {w:?}");
                    self.close(w);
                }
            }
        }
        0
    }

    /// A trusted token for a window opened for the process `lineage` and `session` describe while
    /// it holds the keyboard ([`State::holds_keyboard`]). It raises a window only until the user
    /// turns to another program.
    pub fn token_for_focus_holder(
        &mut self,
        lineage: &[i32],
        session: Option<i32>,
    ) -> Option<String> {
        (self.holds_keyboard(lineage, session)).then(|| self.new_activation_token())
    }

    /// [`State::token_for_focus_holder`] for a sandboxed program, process `pid` of Flatpak app
    /// `app`: also the user's newest input went to it just now ([`crate::activation::Turns`]).
    pub fn token_for_picked_sandboxed(&mut self, pid: i32, app: Option<&str>) -> Option<String> {
        let surface = self.keyboard().current_focus()?;
        let client = self.keyboard_client()?;
        let picked = self.program_of_surface(&surface)?.runs_as(Some(pid), app)
            && self.turns.just_used(&client, std::time::Instant::now());
        picked.then(|| self.new_activation_token())
    }

    /// Whether the process `lineage` and `session` describe holds the keyboard
    /// ([`crate::mapfocus::holds_focus`]) or runs in a multiplexer pane its terminal serves
    /// ([`crate::mapfocus::serves_multiplexer`]); never under the lock.
    pub fn holds_keyboard(&self, lineage: &[i32], session: Option<i32>) -> bool {
        let reprise = self.dialogs.active || self.bar_shared.keys.is_some();
        let window = (self.focused)
            .filter(|&f| self.win(f).is_some_and(|f| f.mapped && !f.hidden()))
            .map(|f| crate::mapfocus::Holder { pid: self.client_pid(f), ..Default::default() });
        let holder = crate::mapfocus::holder(reprise, window);
        !self.desktop_locked()
            && (crate::mapfocus::holds_focus(lineage, session, holder)
                || (holder.and_then(|h| h.pid))
                    .is_some_and(|f| crate::mapfocus::serves_multiplexer(lineage, f)))
    }

    /// [`State::holds_keyboard`], or the asker itself (first in `lineage`, not an ancestor such as
    /// a dock) heard the last press or key, as when its box closed as it asked.
    pub fn kept_keyboard(&self, lineage: &[i32], session: Option<i32>) -> bool {
        let heard = self.turns.last_pid().is_some_and(|p| lineage.first() == Some(&p));
        self.holds_keyboard(lineage, session) || !self.desktop_locked() && heard
    }

    /// Stack `w` under the focused window's family and next after it in `focus_order`
    /// ([`State::queue_focus`]). With none focused, `w` goes last in `focus_order`; while the
    /// desktop holds, first and lowest.
    pub fn place_behind_focus(&mut self, w: WindowId) {
        let Some(f) = self.keyed_window() else {
            if self.desktop_holds() {
                self.focus_order.retain(|p| *p != w);
                self.focus_order.insert(0, w);
                if let Some(owner) = self.owner(w) {
                    self.stack_over_owner(w, owner);
                } else if let Some(tree) = self.win(w).map(|x| x.tree) {
                    self.scene.lower_to_bottom(tree);
                }
            } else if !self.focus_order.contains(&w) {
                self.queue_focus(w, None);
            }
            return;
        };
        self.stack_behind_focus(w);
        self.queue_focus(w, Some(f));
        // One that opens on another desktop is what the user finds there. The program that an
        // installer starts before its own window goes is next after it.
        let start = self.wine_scope(w);
        let behind = self.shown_here(w) && (start.is_none() || start != self.wine_scope(f));
        if let Some(x) = self.win_mut(w) {
            x.behind = behind;
        }
    }

    /// Puts `w` over `owner`, which keeps its place, and under what covers `w` in their family.
    fn stack_over_owner(&mut self, w: WindowId, owner: WindowId) {
        if let Some((x, owner)) = self.win(w).zip(self.win(owner)) {
            self.scene.place_above(x.tree, owner.tree);
        }
        self.stack_family(self.home(w), w);
    }

    /// Puts `w` with what it owns under the windows of the focused one's family that lie in its
    /// layer, as a modal dialog lifted over the on-top windows does ([`State::restack`]).
    pub(crate) fn stack_behind_focus(&mut self, w: WindowId) {
        let home = self.keyed_window().map(|f| self.home(f)).filter(|&h| h != self.home(w));
        let Some((home, tree)) = home.zip(self.win(w).map(|x| x.tree)) else {
            return;
        };
        let family =
            |n| (self.windows.iter()).any(|x| x.tree.node() == n && self.home(x.id) == home);
        let below = (self.scene.parent(tree))
            .and_then(|l| self.scene.children(l).iter().copied().find(|&n| family(n)));
        for k in self.with_chain_below(w) {
            if let Some((below, tree)) = below.zip(self.win(k).map(|x| x.tree)) {
                self.scene.place_below(tree, below);
            }
        }
    }

    /// Move the seat's keyboard to `w`. An exclusive layer surface keeps it
    /// instead, and the window's frame draws inactive until it goes.
    pub fn claim_keyboard(&mut self, w: WindowId) {
        if self.desktop_locked() || crate::layer::holds_keyboard(self) {
            return;
        }
        let surface = self.win(w).map(|x| x.wl_surface().clone());
        if surface.is_some() {
            self.layers_shell.focused = None;
            self.enter_keyboard(surface);
        }
    }

    pub(crate) fn is_x11(
        &self,
        surface: &smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
    ) -> bool {
        let w = self.window_for_surface(surface).and_then(|w| self.win(w));
        w.is_some_and(|w| w.x11().is_some())
    }

    /// Send the seat's keyboard focus to `surface`, or take it from every surface
    /// with None. While the desktop is locked, every surface but the locker's own is ignored, and
    /// None leaves a locker's surface its keyboard; a rolled-up window's surface gets None.
    pub fn enter_keyboard(
        &mut self,
        surface: Option<smithay::reexports::wayland_server::protocol::wl_surface::WlSurface>,
    ) {
        if self.desktop_locked() {
            let refused = match &surface {
                Some(s) => !crate::sessionlock::is_lock_surface(self, s),
                None => (self.keyboard().current_focus())
                    .is_some_and(|f| crate::sessionlock::is_lock_surface(self, &f)),
            };
            if refused {
                return;
            }
        }
        let surface =
            surface.filter(|s| !(self.windows.iter()).any(|w| w.shaded && w.wl_surface() == s));
        // Whoever takes the keyboard takes it from the taskbar.
        if surface.is_some() {
            self.end_bar_keys();
        }
        let keyboard = self.keyboard();
        if keyboard.current_focus() != surface {
            self.vk_restore();
            let to_x11 = surface.as_ref().map(|s| self.is_x11(s));
            if crate::xwayland::menus::keyboard_move_closes(to_x11) {
                self.handle.insert_idle(crate::xwayland::menus::dismiss);
            }
        }
        self.flush_motion();
        // Smithay reports no focus change to nothing.
        if surface.is_none() {
            self.ime.paste = None;
            self.keyboard_turn.left();
            if keyboard.current_focus().is_some() {
                self.ime.vk.im_deactivated();
            }
        }
        crate::popupgrab::keyboard_moves(self, surface.as_ref());
        keyboard.set_focus(self, surface, SERIAL_COUNTER.next_serial());
        // A surface taking the keyboard while Reprise holds the keys waits for them.
        self.follow_client_keyboard();
        self.follow_field_keyboard();
        // Which tree has the focus follows the keyboard (`access::focus_of`).
        crate::access::touch(self);
    }
}

/// A program as a number `mapfocus` compares.
fn key(of: impl std::hash::Hash) -> usize {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    BuildHasherDefault::<DefaultHasher>::default().hash_one(of) as usize
}

/// A client's connection as a [`key`].
fn client_key(c: &wayland_server::Client) -> usize {
    key(c.id())
}

/// An X11 program's process as a [`key`].
fn x11_key(pid: i32) -> usize {
    key(("x11", pid))
}

/// All programs in Wine beside process `pid` as a [`key`]: outside every sandbox or in the same
/// sandboxed app. None for one not in Wine or that cannot be placed.
fn wine_key(pid: i32) -> Option<usize> {
    mapfocus::program_file(pid).filter(|(file, _)| reprisefs::wine::is_loader(file))?;
    match crate::sandbox::x11_identity(pid.try_into().ok()?, std::path::Path::new("/proc")) {
        AppIdentity::Host { .. } => Some(key("wine")),
        AppIdentity::Sandboxed { app_id } => Some(key(("wine", app_id))),
        AppIdentity::Unknown => None,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::harness::keys::*;

    #[test]
    fn a_box_a_panel_and_a_pressed_desktop_keep_the_keyboard_from_the_next_window() {
        use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;
        for holder in ["a box", "a panel", "the desktop"] {
            let (mut h, mut c, _) =
                crate::harness::Harness::new().screen_and_window("test.next", 300, 200);
            let top = h.map_toplevel(&mut c, "test.top", 300, 200);
            match holder {
                "a box" => h.state.open_dialog(crate::dialog::Dialog::run(&[])),
                "a panel" => _ = h.map_exclusive_layer(&mut c, Layer::Top),
                _ => h.click(900.0, 600.0),
            }
            let hearing = h.state.client_hearing_keys();
            assert_eq!(hearing.is_some(), holder == "a panel");
            c.destroy(top);
            h.roundtrip(&mut c);
            h.state.set_desktop_count(3);
            assert_eq!(h.state.focused, None, "{holder}");
            assert_eq!(h.state.dialogs.active, holder == "a box");
            assert_eq!(h.state.client_hearing_keys(), hearing, "{holder}");
        }
    }

    #[test]
    fn a_token_for_the_focus_holder_raises_another_programs_window_until_the_user_moves_on() {
        let (mut h, mut c, explorer) =
            crate::harness::Harness::new().screen_and_window("explorer", 300, 200);
        let browser = h.map_toplevel(&mut c, "browser", 300, 200);
        assert_eq!(h.state.focused, Some(browser.id));
        let ask = |h: &mut crate::harness::Harness, pid: i32| {
            h.state.token_for_focus_holder(&[pid], None)
        };
        assert_eq!(ask(&mut h, i32::MAX - 637), None, "a stranger gets none");
        let own = i32::try_from(std::process::id()).unwrap();
        let token = ask(&mut h, own).expect("the focused program's process gets one");
        c.activate(&token, explorer);
        h.roundtrip(&mut c);
        assert_eq!(h.state.focused, Some(explorer.id));

        let token = ask(&mut h, own).unwrap();
        let mut d = h.connect_as(i32::MAX - 640);
        let notes = h.map_toplevel(&mut d, "notes", 300, 200);
        assert_eq!(h.state.focused, Some(explorer.id), "notes maps behind");
        let w = h.state.win(notes.id).expect("notes");
        let r = w.geom.client;
        let (x, y) = (w.x + r.x + r.width - 8, w.y + r.y + r.height - 8);
        h.click(f64::from(x), f64::from(y));
        h.roundtrip(&mut d);
        assert_eq!(h.state.focused, Some(notes.id));
        c.activate(&token, browser);
        h.roundtrip(&mut c);
        assert_eq!(
            h.state.focused,
            Some(notes.id),
            "a token asked before the user moved on raises nothing"
        );
    }

    #[test]
    fn a_sandboxed_program_gets_a_token_only_in_front_and_after_input_to_it() {
        let (mut h, _host, _) =
            crate::harness::Harness::new().screen_and_window("editor", 300, 200);
        let (pid, proxy) = (i32::MAX - 640, i32::MAX - 641);
        let mut c = h.connect_in_flatpak_as("org.example.Browser", pid);
        let browser = h.map_toplevel(&mut c, "browser", 300, 200);
        h.state.focus_window(browser.id);
        let ask = |h: &mut crate::harness::Harness, pid: i32, app: Option<&str>| {
            h.state.token_for_picked_sandboxed(pid, app).is_some()
        };
        let own = Some("org.example.Browser");
        assert!(!ask(&mut h, pid, own), "in front, with no input to it");
        h.tap_key(KEY_A);
        assert!(ask(&mut h, pid, None), "its process");
        assert!(ask(&mut h, proxy, own), "its bus proxy");
        assert!(!ask(&mut h, proxy, Some("org.example.Other")), "another app");
        assert!(!ask(&mut h, proxy, None), "another process");
        h.state.turns.age_client_input(crate::activation::PICK_GRACE);
        assert!(!ask(&mut h, pid, own), "long after the input");
        h.tap_key(KEY_A);
        crate::lockview::lock(&mut h.state);
        assert!(!ask(&mut h, pid, own), "locked");
    }

    #[test]
    fn a_window_closing_under_start_leaves_the_desktop_the_keyboard() {
        for style in ["classic", "glass"] {
            let toml = format!("startmenu_style = \"{style}\"\n");
            let (mut h, mut c, _) =
                crate::harness::Harness::with_toml(&toml).screen_and_window("test.a", 300, 200);
            let b = h.map_toplevel(&mut c, "test.b", 300, 200);
            h.click(900.0, 600.0);
            assert_eq!(h.state.focused, None, "{style:?}: the desktop has it");
            h.state.toggle_start_from_keys();
            let open = |s: &State| !s.menus.is_empty() || s.start_panel.is_some();
            assert!(open(&h.state), "{style:?}: Start is open");
            c.destroy(b);
            h.roundtrip(&mut c);
            assert!(open(&h.state), "{style:?}: Start stays open");
            h.tap_key(KEY_ESC);
            assert!(!open(&h.state), "{style:?}: Escape closes Start");
            assert_eq!(h.state.focused, None, "{style:?}: the desktop keeps it");
        }
    }

    /// Fullscreen "show" on the first of two outputs and "work" on the second, with the keyboard.
    struct TwoScreens {
        h: crate::harness::Harness,
        c: crate::harness::TestClient,
        show: crate::harness::Toplevel,
        work: crate::harness::Toplevel,
        outputs: [smithay::output::Output; 2],
    }

    impl TwoScreens {
        fn new() -> TwoScreens {
            TwoScreens::with("")
        }

        fn with(config: &str) -> TwoScreens {
            let mut h = crate::harness::Harness::with_toml(config);
            let outputs = ["TEST-1", "TEST-2"].map(|name| h.output(name, 1024, 768));
            let (mut c, show) = h.client("show", 300, 200);
            h.state.move_to_output(show.id, &outputs[0]);
            h.state.set_fullscreen(show.id, true);
            h.roundtrip(&mut c);
            let mut two = TwoScreens { h, c, show, work: show, outputs };
            two.work = two.open_on(1);
            assert_eq!(two.h.state.focused, Some(two.work.id));
            two
        }

        /// A window that takes the keyboard on output `i`.
        fn open_on(&mut self, i: usize) -> crate::harness::Toplevel {
            let t = self.h.map_toplevel(&mut self.c, "test.app", 300, 200);
            self.h.state.move_to_output(t.id, &self.outputs[i]);
            self.h.state.focus_window(t.id);
            self.h.roundtrip(&mut self.c);
            assert_eq!(self.h.state.fit_output(t.id).as_ref(), Some(&self.outputs[i]));
            t
        }

        fn layer(&self, w: WindowId) -> Option<reprisescene::TreeId> {
            let s = &self.h.state;
            s.scene.parent(s.win(w).expect("the window").tree)
        }

        fn set_owner(&mut self, child: crate::harness::Toplevel, owner: crate::harness::Toplevel) {
            let owner = self.c.side.shells[owner.shell].toplevel.clone();
            let child = &self.c.side.shells[child.shell].toplevel;
            child.set_parent(Some(&owner));
            self.h.roundtrip(&mut self.c);
        }

        /// The window a press in the middle of `w` reaches.
        fn hit_at(&self, w: WindowId) -> Option<WindowId> {
            let s = &self.h.state;
            let r = s.win(w).expect("the window").frame_rect();
            let (x, y) = (r.x + r.width / 2, r.y + r.height / 2);
            match s.scene_hit((f64::from(x), f64::from(y)).into()) {
                crate::input::Hit::Surface { window, .. } => window,
                _ => None,
            }
        }

        /// Whether a press on each output's taskbar reaches it.
        fn bars_reached(&self) -> [bool; 2] {
            let s = &self.h.state;
            self.outputs.each_ref().map(|o| {
                let r = s.bar_drawn(o).shown;
                let (x, y) = (r.x + r.width / 2, r.y + r.height / 2);
                let hit = s.scene_hit((f64::from(x), f64::from(y)).into());
                matches!(hit, crate::input::Hit::Taskbar { .. })
            })
        }
    }

    #[test]
    fn a_fullscreen_window_keeps_its_screen_while_another_screen_has_the_keyboard() {
        let mut two = TwoScreens::new();
        assert_eq!(two.bars_reached(), [false, true]);
        let at = reprisescene::output_rect(&two.outputs[1]).loc;
        two.h.click(f64::from(at.x + 900), f64::from(at.y + 600));
        assert_eq!(two.h.state.focused, None, "the desktop took it");
        assert_eq!(two.bars_reached(), [false, true], "the desktop there has it");
        two.h.state.focus_window(two.show.id);
        assert_eq!(two.bars_reached(), [false, true], "it has it itself");
        two.h.state.run_action(&crate::config::Action::Run, 0);
        assert!(two.h.state.dialog_has_keyboard());
        assert_eq!(two.bars_reached(), [false, true], "the Run box has it");
        two.h.state.dismiss_dialog();
        two.h.state.set_fullscreen(two.show.id, false);
        two.h.roundtrip(&mut two.c);
        assert_eq!(two.bars_reached(), [true, true]);
    }

    #[test]
    fn what_a_resting_pointer_brought_up_on_a_taskbar_goes_as_a_fullscreen_window_covers_it() {
        for (on, strip, stays) in
            [(1, false, false), (1, true, false), (0, false, true), (0, true, true)]
        {
            let mut two = TwoScreens::with("[appearance]\ninterface = \"glass\"\n");
            two.h.state.set_fullscreen(two.show.id, false);
            two.h.roundtrip(&mut two.c);
            let s = &two.h.state;
            let bar = s.bar_for(&two.outputs[on]).expect("its taskbar");
            let l = &bar.layout;
            let cell = if strip { l.show_desktop.expect("the strip") } else { l.tasks[0] };
            let r = s.bar_drawn(&bar.output).cell(cell);
            let up = |s: &State| s.peek.active() || s.task_preview.is_shown();
            two.h.pointer_to(f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
            two.h.until("it comes up", up);
            two.h.state.set_fullscreen(two.work.id, true);
            two.h.resize_self(&mut two.c, two.work, 1024, 768);
            assert_eq!(up(&two.h.state), stays, "on screen {on}, the strip: {strip}");
        }
    }

    #[test]
    fn two_fullscreen_windows_each_keep_their_screen() {
        let mut two = TwoScreens::new();
        two.h.state.set_fullscreen(two.work.id, true);
        two.h.roundtrip(&mut two.c);
        assert_eq!(two.bars_reached(), [false, false]);
        two.h.state.focus_window(two.show.id);
        assert_eq!(two.bars_reached(), [false, false]);
    }

    #[test]
    fn a_window_with_the_keyboard_on_its_screen_takes_it_from_a_fullscreen_one_until_it_goes() {
        let mut two = TwoScreens::new();
        let over = two.open_on(0);
        assert_eq!(two.bars_reached(), [true, true]);
        two.h.state.focus_window(two.work.id);
        assert_eq!(two.bars_reached(), [true, true], "it still covers the other");
        two.h.state.set_minimized(over.id, true);
        two.h.roundtrip(&mut two.c);
        assert_eq!(two.h.state.focused, Some(two.work.id));
        assert_eq!(two.bars_reached(), [false, true], "minimized");
        two.h.state.restore_unfocused(over.id);
        two.h.roundtrip(&mut two.c);
        assert_eq!(two.bars_reached(), [false, true], "restored behind");
        two.h.state.focus_window(over.id);
        assert_eq!(two.bars_reached(), [true, true]);
        two.h.state.focus_window(two.work.id);
        two.c.destroy(over);
        two.h.roundtrip(&mut two.c);
        assert_eq!(two.bars_reached(), [false, true], "closed");
    }

    #[test]
    fn a_window_moved_onto_a_fullscreen_windows_screen_comes_up_over_it() {
        let mut two = TwoScreens::new();
        two.h.state.move_to_output(two.work.id, &two.outputs[0]);
        assert_eq!(two.bars_reached(), [true, true]);
        assert_eq!(two.hit_at(two.work.id), Some(two.work.id));
        two.h.state.move_to_output(two.work.id, &two.outputs[1]);
        assert_eq!(two.bars_reached(), [false, true], "and back");
    }

    #[test]
    fn a_window_opening_without_the_keyboard_leaves_a_fullscreen_one_its_screen() {
        let mut two = TwoScreens::new();
        let new = two.open_on(1);
        two.h.state.focus_window(two.work.id);
        two.h.state.move_to_output(new.id, &two.outputs[0]);
        two.h.state.place_behind_focus(new.id);
        two.h.roundtrip(&mut two.c);
        assert_eq!(two.bars_reached(), [false, true]);
        assert_eq!(two.layer(new.id), Some(two.h.state.layers.windows));
    }

    #[test]
    fn a_picked_window_comes_up_from_under_a_fullscreen_one_with_its_box_on_another_screen() {
        for elsewhere in [false, true] {
            let mut two = TwoScreens::new();
            two.h.state.set_desktop_count(2);
            let editor = two.open_on(0);
            let find = two.open_on(1);
            two.set_owner(find, editor);
            for w in [two.show, find, two.work] {
                two.h.state.focus_window(w.id);
            }
            if elsewhere {
                two.h.state.move_to_desktop(&[two.show.id, editor.id, find.id], 1);
            } else {
                assert_eq!(two.hit_at(editor.id), Some(two.show.id), "it lies under");
            }
            two.h.state.activate_listed(editor.id);
            assert_eq!(two.h.state.focused, Some(editor.id), "from another desktop: {elsewhere}");
            assert_eq!(two.hit_at(editor.id), Some(editor.id), "it comes up");
        }
    }

    #[test]
    fn a_fullscreen_window_picked_hands_the_keyboard_to_its_box_on_another_screen() {
        let mut two = TwoScreens::new();
        let notes = two.open_on(1);
        two.set_owner(notes, two.show);
        for w in [two.show, notes, two.work] {
            two.h.state.focus_window(w.id);
        }
        two.h.state.activate_listed(two.show.id);
        assert_eq!(two.h.state.focused, Some(notes.id));
        assert_eq!(two.hit_at(two.show.id), Some(two.show.id));
    }

    #[test]
    fn a_fullscreen_windows_own_box_opens_over_it_and_leaves_the_taskbar_covered() {
        let mut two = TwoScreens::new();
        let own = two.h.map_modal(&mut two.c, "show", two.show, (200, 100));
        assert_eq!(two.h.state.focused, Some(own.id));
        assert_eq!(two.bars_reached(), [false, true]);
        for focused in [own, two.work] {
            two.h.state.focus_window(focused.id);
            assert_eq!(two.hit_at(own.id), Some(own.id));
        }
        assert_eq!(two.bars_reached(), [false, true]);
    }

    #[test]
    fn a_fullscreen_windows_owner_with_the_keyboard_brings_the_taskbar_up() {
        let mut two = TwoScreens::new();
        let main = two.open_on(0);
        two.set_owner(two.show, main);
        two.h.state.focus_window(two.show.id);
        assert_eq!(two.bars_reached(), [false, true]);
        two.h.state.focus_window(main.id);
        two.h.roundtrip(&mut two.c);
        assert_eq!(two.bars_reached(), [true, true]);
        assert_eq!(two.hit_at(main.id), Some(two.show.id), "still over it");
    }

    #[test]
    fn closing_a_box_on_another_screen_leaves_its_owners_screen_to_a_fullscreen_window() {
        for owns_show in [false, true] {
            let mut two = TwoScreens::new();
            let main = two.open_on(0);
            two.set_owner(two.work, main);
            if owns_show {
                two.set_owner(two.show, main);
            }
            two.h.state.focus_window(two.show.id);
            two.h.state.focus_window(two.work.id);
            two.h.roundtrip(&mut two.c);
            assert_eq!(two.h.state.focused, Some(two.work.id), "{owns_show}");
            assert_eq!(two.bars_reached(), [false, true], "{owns_show}: the box is up");
            two.c.destroy(two.work);
            two.h.roundtrip(&mut two.c);
            assert_eq!(two.h.state.focused, Some(two.show.id), "{owns_show}");
            assert_eq!(two.bars_reached(), [false, true], "{owns_show}");
        }
    }

    #[test]
    fn closing_a_box_on_another_screen_goes_back_to_its_owner_over_a_fullscreen_window() {
        let mut two = TwoScreens::new();
        let main = two.open_on(0);
        two.set_owner(two.work, main);
        two.h.state.focus_window(two.work.id);
        assert_eq!(two.bars_reached(), [true, true]);
        two.c.destroy(two.work);
        two.h.roundtrip(&mut two.c);
        assert_eq!(two.h.state.focused, Some(main.id));
        assert_eq!(two.bars_reached(), [true, true]);
    }

    #[test]
    fn a_window_sent_to_a_fullscreen_windows_desktop_after_it_lies_over_it() {
        let mut two = TwoScreens::with("[workspaces]\ncount = 2\n");
        two.h.state.win_mut(two.work.id).unwrap().sticky = true;
        two.h.state.switch_desktop(1);
        let sent = two.open_on(0);
        two.h.state.focus_window(two.work.id);
        // Back and forth, so the fullscreen window's tree is moved after the other was raised.
        for (desktop, bars) in [(0, [false, true]), (1, [true, true])] {
            two.h.state.switch_desktop(desktop);
            two.h.roundtrip(&mut two.c);
            assert_eq!(two.bars_reached(), bars, "desktop {desktop}");
        }
        two.h.state.move_to_desktop(&[sent.id], 0);
        two.h.state.switch_desktop(0);
        two.h.roundtrip(&mut two.c);
        assert_eq!(two.h.state.focused, Some(two.work.id));
        assert_eq!(two.bars_reached(), [true, true]);
        assert_eq!(two.hit_at(sent.id), Some(sent.id));
    }

    #[test]
    fn a_consent_prompt_on_its_screen_comes_up_over_a_fullscreen_window_that_owns_it() {
        let mut two = TwoScreens::new();
        let own = two.h.map_modal(&mut two.c, "show", two.show, (200, 100));
        two.h.state.win_mut(own.id).unwrap().consent = true;
        two.h.state.restack();
        assert_eq!(two.layer(own.id), Some(two.h.state.layers.prompts));
        assert_eq!(two.layer(two.show.id), Some(two.h.state.layers.windows));
    }

    #[test]
    fn an_x11_menu_opens_over_the_fullscreen_window_of_its_program() {
        use smithay::wayland::xwayland_shell::XWaylandShellHandler as _;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let show = h.map_x11(&x, "show", 400, 300);
        h.state.set_fullscreen(show, true);
        let menu = h.map_x11_override(&x, 120, 80, Some("_NET_WM_WINDOW_TYPE_POPUP_MENU"));
        let v = h.state.win(menu).unwrap().frame_rect();
        let hit = h.state.scene_hit((f64::from(v.x + 60), f64::from(v.y + 40)).into());
        assert!(
            matches!(hit, crate::input::Hit::Surface { window: Some(w), .. } if w == menu),
            "{hit:?}"
        );
        // Xwayland may tie the next one to its surface a turn before the first buffer comes.
        let tied = h.state.win(menu).and_then(Window::x11).cloned().expect("the menu");
        let xwm = h.state.xwayland.wm_id().expect("a window manager");
        let mut c = h.connect();
        let bare = h.bare_surface(&mut c);
        h.state.destroy_window(menu);
        h.dispatch();
        h.state.surface_associated(xwm, bare, tied);
        h.dispatch();
        assert!(h.state.windows.iter().any(|w| w.override_redirect && !w.mapped));
    }

    #[test]
    fn the_taskbar_keys_leave_the_keyboard_when_a_fullscreen_window_elsewhere_covers_the_bar() {
        let text =
            "[taskbar]\nall_displays = false\n[[outputs]]\nname = \"TEST-1\"\nprimary = true\n";
        let mut two = TwoScreens::with(text);
        assert_eq!(two.h.state.bars.len(), 1);
        for tray in [false, true] {
            two.h.state.focus_taskbar(tray);
            assert!(two.h.state.bar_shared.keys.is_none());
            assert_eq!(two.h.state.focused, Some(two.work.id));
        }
        two.h.state.focus_window(two.show.id);
        two.h.state.focus_taskbar(false);
        assert!(two.h.state.bar_shared.keys.is_some(), "its own bar");
    }

    #[test]
    fn start_and_the_history_open_beside_the_keyboard_while_a_fullscreen_window_covers_the_bar() {
        for style in ["classic", "blue", "glass"] {
            let mut two = TwoScreens::with(&format!(
                "startmenu_style = \"{style}\"\n[taskbar]\nall_displays = false\n\
                 [[outputs]]\nname = \"TEST-1\"\nprimary = true\n"
            ));
            for (typed_in, at) in [(two.work.id, 1), (two.show.id, 0)] {
                two.h.state.focus_window(typed_in);
                two.h.state.toggle_start_from_keys();
                let s = &two.h.state;
                assert_eq!(s.menu_output().as_ref(), Some(&two.outputs[at]), "{style}");
                let tree = (s.menus.first().map(|m| m.tree))
                    .or(s.start_panel.as_ref().map(|v| v.tree))
                    .unwrap();
                let shown = reprisescene::output_rect(&two.outputs[at]);
                let corner = s.scene.position(tree).expect("placed");
                assert!(shown.contains(corner), "{style}: {corner:?} on {shown:?}");
                two.h.state.close_start();
                crate::notifycenter::toggle_answering(&mut two.h.state);
                let history = crate::notifycenter::open_on(&two.h.state);
                assert_eq!(history.as_ref(), Some(&two.outputs[at]), "the history");
                crate::notifycenter::close(&mut two.h.state);
            }
        }
    }

    #[test]
    fn the_taskbar_shows_over_a_fullscreen_window_while_it_has_the_keyboard() {
        let mut two = TwoScreens::new();
        for leave in [State::leave_bar_keys, State::end_bar_keys] {
            two.h.state.focus_window(two.show.id);
            assert_eq!(two.bars_reached(), [false, true]);
            two.h.state.focus_taskbar(false);
            two.h.roundtrip(&mut two.c);
            assert!(two.h.state.bar_shared.keys.is_some());
            assert_eq!(two.bars_reached(), [true, true]);
            leave(&mut two.h.state);
            two.h.roundtrip(&mut two.c);
            assert_eq!(two.bars_reached(), [false, true]);
        }
    }

    /// Pids no process has, so neither program descends from the other.
    const TERMINAL: i32 = i32::MAX - 701;
    const JOB: i32 = i32::MAX - 702;
    const OTHER: i32 = i32::MAX - 703;
    const LAUNCHED: i32 = i32::MAX - 1704;

    #[test]
    fn a_box_mapping_as_its_programs_answered_box_leaves_takes_the_keyboard_back() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut term = h.connect_as(TERMINAL);
        let terminal = h.map_toplevel(&mut term, "foot", 400, 300);
        let mut job = h.connect_as(JOB);
        let first = h.map_dialog(&mut job, "explorer", None, FIXED_DIALOG_TAG, (200, 100));
        assert_eq!(h.state.focused, Some(terminal.id), "a background box maps behind");
        h.state.focus_window(first.id);
        job.destroy(first);
        h.roundtrip(&mut job);
        assert_eq!(h.state.focused, Some(terminal.id));
        let next = h.map_dialog(&mut job, "explorer", None, FIXED_DIALOG_TAG, (200, 100));
        assert_eq!(h.state.focused, Some(next.id));
    }

    #[test]
    fn a_sticky_note_has_the_keyboard_only_once_the_user_gives_it() {
        const NOTES: i32 = i32::MAX - 704;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut notes = h.connect_as(NOTES);
        let note = h.map_toplevel(&mut notes, crate::mapfocus::NOTE_APP_ID, 200, 180);
        assert_eq!(h.state.focused, None, "a restored note leaves the keyboard");
        assert!(
            h.state.win(note.id).is_some_and(|x| x.attention.is_none()),
            "its button does not flash"
        );
        assert!(h.state.switchable_windows().contains(&note.id), "Alt+Tab lists it");
        let mut term = h.connect_as(TERMINAL);
        let terminal = h.map_toplevel(&mut term, "foot", 400, 300);
        assert_eq!(h.state.focused, Some(terminal.id), "a tokenless window");
        let second = h.map_toplevel(&mut notes, crate::mapfocus::NOTE_APP_ID, 200, 180);
        assert_eq!(h.state.focused, Some(terminal.id), "a note restored behind");
        term.destroy(terminal);
        h.roundtrip(&mut term);
        assert_eq!(h.state.focused, None, "the keyboard passes over the notes");

        h.state.focus_window(second.id);
        let mut other = h.connect_as(OTHER);
        let editor = h.map_toplevel(&mut other, "other", 400, 300);
        assert_eq!(h.state.focused, Some(second.id), "a note the user picked");
        h.state.focus_window(editor.id);
        other.destroy(editor);
        h.roundtrip(&mut other);
        assert_eq!(h.state.focused, Some(second.id), "the keyboard goes back to it");
    }

    #[test]
    fn a_note_read_late_maps_behind_the_note_being_typed_and_its_plus_takes_the_keyboard() {
        use crate::mapfocus::NOTE_APP_ID;
        const NOTES: i32 = i32::MAX - 704;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut notes = h.connect_as(NOTES);
        let typing = h.map_toplevel(&mut notes, NOTE_APP_ID, 200, 180);
        h.state.focus_window(typing.id);
        h.roundtrip(&mut notes);
        let w = h.state.win(typing.id).expect("the note");
        let (x, y) = (w.x + w.geom.client.x + 10, w.y + w.geom.client.y + 10);
        h.click(f64::from(x), f64::from(y));
        h.roundtrip(&mut notes);
        let click = notes.side.button_serial;

        let late = h.map_toplevel(&mut notes, NOTE_APP_ID, 200, 180);
        assert_eq!(h.state.focused, Some(typing.id));
        assert!(h.state.win(late.id).is_some_and(|x| !x.minimized));
        let order = h.state.scene.children(h.state.layers.windows);
        let at = |id| {
            let tree = h.state.win(id).map(|w| w.tree.node());
            order.iter().position(|&t| Some(t) == tree)
        };
        assert!(at(late.id) < at(typing.id), "behind the note being typed");

        let raised = h.map_toplevel(&mut notes, NOTE_APP_ID, 200, 180);
        assert_eq!(h.state.focused, Some(typing.id), "behind until its token");
        notes.token_on(click, typing);
        h.roundtrip(&mut notes);
        let token = notes.side.tokens.last().expect("a token").clone();
        notes.activate(&token, raised);
        h.roundtrip(&mut notes);
        assert_eq!(h.state.focused, Some(raised.id), "a + whose token comes after its map");

        let plus = h.map_toplevel_after(&mut notes, NOTE_APP_ID, 200, 180, |h, c, t| {
            c.token_on(click, typing);
            h.roundtrip(c);
            let token = c.side.tokens.last().expect("a token").clone();
            c.activate(&token, t);
            h.roundtrip(c);
        });
        assert_eq!(h.state.focused, Some(plus.id), "its + takes the keyboard");
        let confirm = h.map_dialog(
            &mut notes,
            NOTE_APP_ID,
            Some(plus),
            crate::window::FIXED_DIALOG_TAG,
            (120, 80),
        );
        assert_eq!(h.state.focused, Some(confirm.id), "a box over the note");
    }

    #[test]
    fn a_window_mapping_under_the_lock_is_listed_and_leaves_the_keyboard_after_unlock() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut term = h.connect_as(TERMINAL);
        let terminal = h.map_toplevel(&mut term, "foot", 400, 300);
        crate::lockview::lock(&mut h.state);
        h.dispatch();
        let mut other = h.connect_as(OTHER);
        let late = h.map_toplevel(&mut other, "other", 400, 300);
        assert!(h.state.switchable_windows().contains(&late.id), "Alt+Tab lists it");
        crate::lockview::unlock(&mut h.state);
        h.dispatch();
        assert_eq!(h.state.focused, Some(terminal.id));
        term.destroy(terminal);
        h.roundtrip(&mut term);
        assert_eq!(h.state.focused, Some(late.id), "the keyboard falls to it");
    }

    #[test]
    fn after_the_lock_the_newest_window_of_the_program_in_front_has_the_keyboard() {
        use crate::harness::{Harness, TestClient, Toplevel};
        // Its last two: the program's main window and the one with the keyboard.
        type Under = fn(&mut Harness, &mut TestClient, Toplevel, Toplevel) -> WindowId;
        fn open(h: &mut Harness, c: &mut TestClient, owner: Option<Toplevel>) -> Toplevel {
            h.map_dialog(c, "editor", owner, "", (200, 100))
        }
        fn close(h: &mut Harness, c: &mut TestClient, t: Toplevel) {
            c.destroy(t);
            h.roundtrip(c);
        }
        let rows: [(&str, bool, Under); 9] = [
            ("its box", false, |h, c, a, _| open(h, c, Some(a)).id),
            ("a window of its own", false, |h, c, _, _| open(h, c, None).id),
            ("two", false, |h, c, a, _| {
                open(h, c, Some(a));
                open(h, c, None).id
            }),
            ("a modal box, then another", false, |h, c, a, _| {
                let modal = h.map_modal(c, "editor", a, (100, 60));
                open(h, c, Some(a));
                modal.id
            }),
            ("two, the newer minimized", false, |h, c, a, _| {
                let (b, n) = (open(h, c, Some(a)), open(h, c, None));
                h.state.set_minimized(n.id, true);
                b.id
            }),
            ("two, the newer on another desktop", false, |h, c, a, _| {
                let (b, n) = (open(h, c, Some(a)), open(h, c, None));
                h.state.move_to_desktop(&[n.id], 1);
                b.id
            }),
            ("its box and another program's window", false, |h, c, a, _| {
                let b = open(h, c, Some(a));
                let mut other = h.connect_as(OTHER);
                h.map_toplevel(&mut other, "other", 400, 300);
                b.id
            }),
            ("a box after the one with the keyboard closed", true, |h, c, a, had| {
                close(h, c, had);
                open(h, c, Some(a)).id
            }),
            ("a box before the one with the keyboard closed", true, |h, c, a, had| {
                let b = open(h, c, Some(a));
                close(h, c, had);
                b.id
            }),
        ];
        for (what, box_had, under) in rows {
            let mut h = Harness::new();
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect_as(TERMINAL);
            let front = h.map_toplevel(&mut c, "editor", 400, 300);
            let had = if box_had { open(&mut h, &mut c, Some(front)) } else { front };
            assert_eq!(h.state.focused, Some(had.id), "{what}");
            crate::lockview::lock(&mut h.state);
            let want = under(&mut h, &mut c, front, had);
            assert!(h.state.keyboard().current_focus().is_none(), "{what}, locked");
            crate::lockview::unlock(&mut h.state);
            assert_eq!(h.state.focused, Some(want), "{what}");
            h.state.focus_window(front.id);
            let held = h.state.focused;
            crate::lockview::lock(&mut h.state);
            crate::lockview::unlock(&mut h.state);
            assert_eq!(h.state.focused, held, "{what}, locked again");
        }
    }

    #[test]
    fn after_the_lock_an_x11_program_s_newest_window_has_the_keyboard_unless_it_wants_none() {
        type Mark = fn(&mut crate::harness::Harness, &X11Client, WindowId);
        const SHOWN: (&str, &[u32]) = ("_NET_WM_USER_TIME", &[1]);
        let none: Mark = |_, _, _| {};
        let refuses: Mark = |h, x, w| {
            x.refuse_input(h.x11_id(w));
            h.until("it refuses input", |s| s.win(w).is_some_and(Window::refuses_input));
        };
        for (what, owned, mark, comes) in [
            ("a box", Some(SHOWN), none, true),
            ("a box whose owner is hidden", None, none, true),
            ("shown unfocused", Some(UNFOCUSED), none, false),
            ("takes no input", Some(SHOWN), refuses, false),
            ("of another process", None, |h, _, w| set_x11_pid(h, w, Some(OTHER)), false),
        ] {
            let mut h = crate::harness::Harness::new();
            h.output("TEST-1", 1024, 768);
            let x = h.connect_x11();
            let front = h.map_x11(&x, "editor", 400, 300);
            h.state.focus_window(front);
            crate::lockview::lock(&mut h.state);
            let (class, size, owner) = ("editor", (200, 100), h.x11_id(front));
            let new = match owned {
                Some(prop) => h.map_x11_owned_set(&x, class, size, owner, prop),
                None => h.map_x11(&x, class, size.0, size.1),
            };
            mark(&mut h, &x, new);
            h.x11_settle(new);
            crate::lockview::unlock(&mut h.state);
            assert_eq!(h.state.focused, Some(if comes { new } else { front }), "{what}");
        }
    }

    #[test]
    fn a_box_mapping_late_or_after_the_user_moved_on_maps_behind() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut term = h.connect_as(TERMINAL);
        let terminal = h.map_toplevel(&mut term, "foot", 400, 300);
        let mut job = h.connect_as(JOB);
        let answered = |h: &mut crate::harness::Harness, job: &mut crate::harness::TestClient| {
            let b = h.map_dialog(job, "explorer", None, FIXED_DIALOG_TAG, (200, 100));
            h.state.focus_window(b.id);
            job.destroy(b);
            h.roundtrip(job);
        };
        answered(&mut h, &mut job);
        if let Some(handover) = &mut h.state.focus_handover {
            handover.at -= crate::mapfocus::HANDOVER;
        }
        h.map_dialog(&mut job, "explorer", None, FIXED_DIALOG_TAG, (200, 100));
        assert_eq!(h.state.focused, Some(terminal.id), "a box a moment late");

        answered(&mut h, &mut job);
        let editor = h.map_toplevel(&mut term, "foot", 400, 300);
        assert_eq!(h.state.focused, Some(editor.id), "the user turned to another window");
        h.map_dialog(&mut job, "explorer", None, FIXED_DIALOG_TAG, (200, 100));
        assert_eq!(h.state.focused, Some(editor.id), "which keeps the keyboard");

        answered(&mut h, &mut job);
        let mut other = h.connect_as(OTHER);
        h.map_dialog(&mut other, "other", None, FIXED_DIALOG_TAG, (200, 100));
        assert_eq!(h.state.focused, Some(editor.id), "another program's box maps behind");
    }

    /// The user clicks in a box of `x`'s program and it closes, the keyboard back on `heir`.
    /// `pid` is the box's process, when not the one its next window has. Its class is its own, so
    /// that window is not the box made again ([`mapfocus::Departure`]).
    fn click_x11_box_away(
        h: &mut crate::harness::Harness,
        x: &crate::harness::x11::X11Client,
        heir: WindowId,
        pid: Option<i32>,
    ) {
        let first = h.map_x11(x, "language", 200, 100);
        h.state.focus_window(first);
        click_middle(h, first);
        if pid.is_some() {
            h.state.win_mut(first).expect("the box").x11_pid = pid;
        }
        h.hide_x11(x, first);
        assert_eq!(h.state.focused, Some(heir), "the keyboard falls");
    }

    fn click_middle(h: &mut crate::harness::Harness, w: WindowId) {
        let (x, y) = h.centre(w);
        h.click(x, y);
        assert_eq!(h.state.focused, Some(w), "the click lands on the window");
    }

    /// A desk with an X11 client and a window of another program, X11 or Wayland, that has the
    /// keyboard.
    fn beside_x11(
        x11_heir: bool,
    ) -> (
        crate::harness::Harness,
        crate::harness::x11::X11Client,
        crate::harness::TestClient,
        WindowId,
    ) {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let mut term = h.connect_as(TERMINAL);
        let mut heir = h.map_toplevel(&mut term, "foot", 400, 300).id;
        if x11_heir {
            heir = h.map_x11(&x, "editor", 400, 300);
            h.state.win_mut(heir).expect("the editor").x11_pid = Some(OTHER);
            h.state.focus_window(heir);
        }
        (h, x, term, heir)
    }

    #[test]
    fn the_next_window_of_an_x11_program_takes_the_place_of_its_closed_one() {
        for x11_heir in [false, true] {
            let (mut h, x, _term, heir) = beside_x11(x11_heir);
            click_x11_box_away(&mut h, &x, heir, None);
            let next = h.map_x11(&x, "setup.exe", 500, 360);
            assert_eq!(h.state.focused, Some(next), "over an X11 one: {x11_heir}");
            h.state.focus_window(heir);
            h.map_x11(&x, "setup.exe", 200, 100);
            assert_eq!(h.state.focused, Some(heir), "only the first one");
        }
    }

    #[test]
    fn a_program_that_an_installer_starts_under_wine_gets_the_keyboard_after_it() {
        let wine = "app-reprise-reprise\\x2dwine-1ax2.scope";
        for (what, installer, program, comes) in [
            ("one start", wine, wine, true),
            ("two starts", wine, "app-reprise-reprise\\x2dwine-1ax3.scope", false),
            ("a terminal's", "app-reprise-foot-1ax2.scope", "app-reprise-foot-1ax2.scope", false),
        ] {
            let (mut h, x, _term, heir) = beside_x11(false);
            let proc = crate::sandbox::test_proc(program, None);
            let of = |pid: u32| proc.join(format!("{pid}/cgroup"));
            let cgroup = std::fs::read_to_string(of(std::process::id())).expect("its cgroup");
            std::fs::create_dir(proc.join(JOB.to_string())).expect("a folder");
            std::fs::write(of(JOB as u32), cgroup.replace(program, installer)).expect("a cgroup");
            h.state.xwayland.proc = proc;
            click_x11_box_away(&mut h, &x, heir, Some(JOB));
            let next = h.map_x11(&x, "notepad++.exe", 500, 360);
            assert_eq!(h.state.focused, Some(if comes { next } else { heir }), "{what}");
            h.state.focus_window(heir);
            let setup = h.map_x11(&x, "setup.exe", 200, 100);
            h.state.win_mut(setup).expect("the installer").x11_pid = Some(JOB);
            h.state.focus_window(setup);
            let early = h.map_x11(&x, "notepad++.exe", 500, 360);
            assert_eq!(h.state.focused, Some(setup), "{what}: it takes nothing by itself");
            h.hide_x11(&x, setup);
            let after = if comes { early } else { heir };
            assert_eq!(h.state.focused, Some(after), "{what}, open before the installer goes");

            let list = h.map_x11(&x, "7zfm.exe", 200, 100);
            h.state.win_mut(list).expect("the list").x11_pid = Some(JOB);
            h.state.focus_window(heir);
            let list = h.state.win(list).expect("the list").wl_surface().clone();
            h.state.note_drop(&list);
            let asks = h.map_x11(&x, "7zg.exe", 200, 100);
            let front = if comes { asks } else { heir };
            assert_eq!(h.state.focused, Some(front), "{what}: a drop on another program of it");
        }
    }

    #[test]
    fn a_closed_override_redirect_window_hands_the_keyboard_to_no_next_one() {
        let (mut h, x, _term, heir) = beside_x11(false);
        let splash = h.map_x11_override(&x, 200, 100, None);
        h.state.focus_window(splash);
        h.hide_x11(&x, splash);
        assert_eq!(h.state.focused, Some(heir));
        h.map_x11(&x, "setup.exe", 300, 200);
        assert_eq!(h.state.focused, Some(heir));
    }

    /// Presses in the middle of `popup`, and what has the keyboard then.
    fn press_popup(h: &mut crate::harness::Harness, popup: WindowId) -> Option<WindowId> {
        let (x, y) = h.centre(popup);
        let hit = h.state.scene_hit((x, y).into());
        assert!(matches!(hit, crate::input::Hit::Surface { window: Some(w), .. } if w == popup));
        h.click(x, y);
        h.state.focused
    }

    #[test]
    fn an_override_redirect_window_leaves_the_keyboard_with_its_programs_window() {
        let (mut h, x, _term, _) = beside_x11(false);
        let own = h.map_x11(&x, "editor", 400, 300);
        h.state.focus_window(own);
        for kind in [None, Some("_NET_WM_WINDOW_TYPE_DIALOG")] {
            let popup = h.map_x11_override(&x, 120, 80, kind);
            assert_eq!(h.state.focused, Some(own), "as it maps: {kind:?}");
            assert_eq!(press_popup(&mut h, popup), Some(own), "clicked: {kind:?}");
            h.hide_x11(&x, popup);
        }
    }

    #[test]
    fn another_programs_override_redirect_window_takes_the_keyboard_only_at_a_press() {
        for x11_heir in [false, true] {
            let (mut h, x, _term, heir) = beside_x11(x11_heir);
            let deaf = h.map_x11_override_deaf(&x, 120, 80);
            assert_eq!(h.state.focused, Some(heir), "over an X11 one: {x11_heir}");
            assert_eq!(press_popup(&mut h, deaf), Some(heir), "it refuses input");
            h.hide_x11(&x, deaf);
            let mut splash = h.map_x11_override(&x, 120, 80, None);
            assert_eq!(h.state.focused, Some(heir), "over an X11 one: {x11_heir}");
            if x11_heir {
                // It names the window in front as its parent.
                let xid = h.hide_x11(&x, splash);
                let parent = [h.x11_id(heir)];
                let (kind, window) = (AtomEnum::WM_TRANSIENT_FOR, AtomEnum::WINDOW);
                (x.conn())
                    .change_property32(PropMode::REPLACE, xid, kind, window, &parent)
                    .expect("WM_TRANSIENT_FOR");
                splash = h.show_x11(&x, xid);
                assert!(h.state.is_owner_of(heir, splash));
                assert_eq!(h.state.focused, Some(heir), "a parent it names itself");
            }
            assert_eq!(press_popup(&mut h, splash), Some(splash));
        }
    }

    #[test]
    fn a_row_picked_in_an_x11_menu_lets_its_programs_next_window_take_the_keyboard() {
        type Act = fn(&mut crate::harness::Harness, WindowId);
        fn key(h: &mut crate::harness::Harness, menu: WindowId, code: u32) {
            h.state.focus_window(menu);
            h.tap_key(code);
        }
        let press: Act = |h, menu| _ = press_popup(h, menu);
        let tap: Act = |h, menu| {
            let (x, y) = h.centre(menu);
            h.tap(x, y);
        };
        let (wine, gtk) = ("_NET_WM_WINDOW_TYPE_DIALOG", "_NET_WM_WINDOW_TYPE_POPUP_MENU");
        let cases: [(&str, &str, Act, bool); 9] = [
            ("a press", wine, press, true),
            ("a finger", wine, tap, true),
            ("a press in a submenu", wine, |h, m| (0..2).for_each(|_| _ = press_popup(h, m)), true),
            ("a press in a menu that never has the keyboard", gtk, press, true),
            ("Enter", wine, |h, m| key(h, m, KEY_ENTER), true),
            ("Esc", wine, |h, m| key(h, m, KEY_ESC), false),
            ("a press in a notification", "_NET_WM_WINDOW_TYPE_NOTIFICATION", press, false),
            ("typed on since", gtk, |h, m| (press_popup(h, m), h.tap_key(KEY_A)).1, false),
            (
                "another program's menu",
                wine,
                |h, m| {
                    h.state.win_mut(m).expect("the menu").x11_pid = Some(JOB);
                    press_popup(h, m);
                },
                false,
            ),
        ];
        for x11_heir in [false, true] {
            let (mut h, x, _term, heir) = beside_x11(x11_heir);
            h.add_touchscreen();
            for (what, kind, act, comes) in cases {
                let menu = h.map_x11_override(&x, 120, 80, Some(kind));
                act(&mut h, menu);
                h.hide_x11(&x, menu);
                assert_eq!(h.state.focused, Some(heir), "{what}: the menu goes");
                let next = h.map_x11(&x, "vault", 300, 200);
                assert_eq!(h.state.focused, Some(if comes { next } else { heir }), "{what}");
                h.state.focus_window(heir);
                let other = h.map_x11(&x, "vault", 200, 100);
                assert_eq!(h.state.focused, Some(heir), "{what}: only the first one");
                h.hide_x11(&x, next);
                h.hide_x11(&x, other);
            }
            let mut polkit = h.connect_as(mapfocus::TEST_PROMPT_PID);
            let prompt = h.map_toplevel(&mut polkit, "reprise.polkit", 200, 100).id;
            h.state.focus_window(prompt);
            let menu = h.map_x11_override(&x, 120, 80, Some(gtk));
            press_popup(&mut h, menu);
            h.hide_x11(&x, menu);
            h.map_x11(&x, "vault", 300, 200);
            assert_eq!(h.state.focused, Some(prompt), "a password box keeps the keyboard");
        }
    }

    #[test]
    fn a_launcher_reprise_started_takes_the_keyboard_and_leaves_the_launch() {
        let (mut h, x, _term, heir) = beside_x11(false);
        let launcher = h.map_x11_override(&x, 300, 20, None);
        assert_eq!(h.state.focused, Some(heir));
        h.state.win_mut(launcher).expect("the launcher").x11_pid = Some(LAUNCHED);
        assert!(!h.state.override_redirect_takes_focus(launcher));
        // As a shortcut and a click on a tray icon record it.
        let turns = h.state.turns.count();
        mapfocus::grant(LAUNCHED, turns);
        assert!(h.state.override_redirect_takes_focus(launcher));
        assert!(mapfocus::waiting_launch(LAUNCHED, turns).is_some());
        h.state.input_to_reprise();
        click_middle(&mut h, heir);
        assert_ne!(h.state.turns.count(), turns);
        assert!(!h.state.override_redirect_takes_focus(launcher), "turned");
    }

    #[test]
    fn a_launcher_run_from_the_terminal_in_front_takes_the_keyboard() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        // The X11 windows are this test process's.
        let shell = i32::try_from(std::process::id()).expect("a pid");
        let mut term = h.connect_as(shell);
        h.map_toplevel(&mut term, "foot", 400, 300);
        let deaf = h.map_x11_override_deaf(&x, 120, 80);
        assert_ne!(h.state.focused, Some(deaf), "it refuses input");
        let launcher = h.map_x11_override(&x, 300, 20, None);
        assert_eq!(h.state.focused, Some(launcher));
    }

    /// What a program sets on an X11 window it shows without the keyboard.
    const UNFOCUSED: (&str, &[u32]) = ("_NET_WM_USER_TIME", &[0]);

    /// Whether window `a` stacks over window `b`.
    fn stacks_over(h: &crate::harness::Harness, a: WindowId, b: WindowId) -> bool {
        let tree = |w| h.state.win(w).expect("the window").tree;
        let layer = h.state.scene.parent(tree(a)).expect("a layer");
        assert_eq!(h.state.scene.parent(tree(b)), Some(layer), "one layer");
        let order = h.state.scene.children(layer);
        let at = |w| order.iter().position(|&n| n == tree(w).node());
        at(a) > at(b)
    }

    fn asks_attention(h: &crate::harness::Harness, w: WindowId) -> bool {
        h.state.win(w).expect("the window").attention.is_some()
    }

    #[test]
    fn an_x11_command_typed_in_front_raises_its_window() {
        let (mut h, x, _term, heir) = beside_x11(false);
        let w = h.map_x11(&x, "setup.exe", 300, 200);
        let xid = h.x11_id(w);
        h.tap_key(KEY_ENTER);
        // Left by the shell that started it, as Wine does.
        let shell = ["-c", "sleep 30 >/dev/null 2>&1 & echo $!"];
        let said = std::process::Command::new("sh").args(shell).output().expect("sh").stdout;
        let pid: i32 = String::from_utf8_lossy(&said).trim().parse().expect("a pid");
        h.state.win_mut(w).expect("its window").x11_pid = Some(pid);
        for (scope, front) in [(vec![pid], heir), (vec![pid, TERMINAL], w)] {
            mapfocus::TEST_SCOPE.set(scope);
            ask_active(&mut h, &x, xid);
            assert_eq!(h.state.focused, Some(front));
        }
        // SAFETY: a signal to the process that this test started.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }

    #[test]
    fn a_running_x11_copy_of_a_command_typed_in_front_opens_over_the_terminal() {
        let (mut h, x, _term, heir) = beside_x11(false);
        h.tap_key(KEY_ENTER);
        // The X11 windows are this test process's.
        let me = i32::try_from(std::process::id()).expect("a pid");
        let file = mapfocus::program_file(me).expect("its file");
        mapfocus::command_connected(file, h.state.turns.count(), h.state.turns.inputs());
        let quiet = h.map_x11_set(&x, "editor", (120, 80), UNFOCUSED);
        assert_eq!(h.state.focused, Some(heir));
        assert!(stacks_over(&h, quiet, heir), "without the keyboard, as it asks");
        let flatpak = Some("[Application]\nname=org.example.App\n");
        let boxed = crate::sandbox::test_proc("app-flatpak-org.example.App-1.scope", flatpak);
        let host = std::mem::replace(&mut h.state.xwayland.proc, boxed);
        h.map_x11(&x, "editor", 300, 200);
        assert_eq!(h.state.focused, Some(heir), "a sandboxed one");
        h.state.xwayland.proc = host;
        let next = h.map_x11(&x, "editor", 300, 200);
        assert_eq!(h.state.focused, Some(next));
    }

    #[test]
    fn an_x11_window_shown_unfocused_opens_over_its_programs_window_without_the_keyboard() {
        let (mut h, x, _term, _) = beside_x11(false);
        let editor = h.map_x11(&x, "editor", 400, 300);
        h.state.focus_window(editor);
        let owner = h.x11_id(editor);
        let list = h.map_x11_owned_set(&x, "editor", (120, 80), owner, UNFOCUSED);
        let palette = h.map_x11_set(&x, "editor", (120, 80), UNFOCUSED);
        for w in [list, palette] {
            assert_eq!(h.state.focused, Some(editor));
            assert!(stacks_over(&h, w, editor));
            assert!(!asks_attention(&h, w));
        }
        click_middle(&mut h, palette);
        let active = ("_NET_WM_USER_TIME", &[1][..]);
        let find = h.map_x11_owned_set(&x, "editor", (120, 80), owner, active);
        assert_eq!(h.state.focused, Some(find));
    }

    #[test]
    fn a_press_leaves_the_keyboard_to_a_window_shown_unfocused_that_takes_it_by_itself() {
        let (mut h, x, _term, heir) = beside_x11(false);
        let editor = h.map_x11(&x, "editor", 400, 300);
        let owner = h.x11_id(editor);
        let list = h.map_x11_owned_set(&x, "editor", (120, 80), owner, UNFOCUSED);
        let xid = h.hide_x11(&x, list);
        h.x11_only_asks_for_focus(&x, xid);
        h.state.focus_window(editor);
        let list = h.show_x11(&x, xid);
        assert_eq!(press_popup(&mut h, list), Some(editor));
        x.ask(xid, "_NET_ACTIVE_WINDOW", [2, 0, 0, 0, 0]);
        h.until("its program takes the keyboard", |s| s.focused == Some(list));
        h.state.focus_window(editor);
        assert_eq!(press_popup(&mut h, list), Some(list), "it had the keyboard");

        let list = h.hide_x11(&x, list);
        h.state.focus_window(heir);
        let list = h.show_x11(&x, list);
        assert!(h.state.focuses_on_press(list), "its program is not in front");
    }

    #[test]
    fn the_window_an_x11_window_names_for_its_user_time_is_read_as_it_maps() {
        let (mut h, x, _term, _) = beside_x11(false);
        let editor = h.map_x11(&x, "editor", 400, 300);
        h.state.focus_window(editor);
        let list = h.map_x11(&x, "list", 120, 80);
        let xid = h.hide_x11(&x, list);
        let named = h.x11_id(editor);
        let set = |window: u32, name: &str, kind: AtomEnum, value: u32| {
            let atom = x.atom(name);
            (x.conn())
                .change_property32(PropMode::REPLACE, window, atom, kind, &[value])
                .expect("the property");
        };
        set(xid, "_NET_WM_USER_TIME_WINDOW", AtomEnum::WINDOW, named);
        for (time, keeps) in [(0, true), (1, false)] {
            set(named, "_NET_WM_USER_TIME", AtomEnum::CARDINAL, time);
            h.state.focus_window(editor);
            let list = h.show_x11(&x, xid);
            assert_eq!(h.state.focused == Some(editor), keeps, "time {time}");
            h.hide_x11(&x, list);
        }
        x.conn().flush().expect("X flush");
    }

    #[test]
    fn a_programs_only_window_shown_unfocused_has_the_keyboard_once_nothing_else_does() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let only = h.map_x11_set(&x, "player", (300, 200), UNFOCUSED);
        assert_eq!(h.state.focused, Some(only), "no window is in front");
        h.hide_x11(&x, only);

        let mut term = h.connect_as(TERMINAL);
        let terminal = h.map_toplevel(&mut term, "foot", 400, 300);
        let behind = h.map_x11_set(&x, "player", (300, 200), UNFOCUSED);
        assert_eq!(h.state.focused, Some(terminal.id));
        assert!(stacks_over(&h, terminal.id, behind), "no one started it");
        assert!(asks_attention(&h, behind));
        h.state.focus_window(behind);
        assert_eq!(h.state.focused, Some(behind), "picked on the taskbar");
        h.hide_x11(&x, behind);
        assert_eq!(h.state.focused, Some(terminal.id));
    }

    #[test]
    fn a_window_reprise_started_and_shown_unfocused_opens_on_top_and_leaves_the_launch() {
        // A pid no other test grants: the recorded launches are shared.
        const SPLASH: i32 = i32::MAX - 705;
        let (mut h, x, _term, heir) = beside_x11(false);
        let splash = h.map_x11_set(&x, "splash", (120, 80), UNFOCUSED);
        h.state.win_mut(splash).expect("the splash").x11_pid = Some(SPLASH);
        assert_eq!(h.state.opens_unfocused(splash, false, false), Some(false));
        let turns = h.state.turns.count();
        mapfocus::grant(SPLASH, turns);
        assert_eq!(h.state.opens_unfocused(splash, false, false), Some(true));
        assert!(mapfocus::waiting_launch(SPLASH, turns).is_some());
        assert_eq!(
            h.state.opens_unfocused(splash, false, true),
            None,
            "one made again in the place of a window that had the keyboard is weighed as any other"
        );
        h.state.input_to_reprise();
        click_middle(&mut h, heir);
        assert_eq!(h.state.opens_unfocused(splash, false, false), Some(false));
    }

    #[test]
    fn a_window_called_back_and_made_again_has_the_keyboard_though_it_asks_for_none() {
        type Meanwhile = fn(&mut crate::harness::Harness);
        let none: Meanwhile = |_| {};
        let late: Meanwhile = |h| h.state.departures[0].frame.at -= mapfocus::HANDOVER;
        let (mut h, x, _term, other) = beside_x11(false);
        // The X11 windows are this test process's.
        let parent = i32::try_from(std::os::unix::process::parent_id()).expect("a pid");
        let mut shell = h.connect_as(parent);
        let starter = h.map_toplevel(&mut shell, "foot", 400, 300).id;
        let mut vault = h.map_x11(&x, "vault", 300, 200);
        let client = h.state.program_key(vault).expect("its program");
        let call = |h: &mut crate::harness::Harness, front: WindowId, called: bool| {
            h.state.focus_window(front);
            let right = h.state.handover_from(Some(front), client, None);
            h.state.drop_handover = called.then_some(right);
        };
        for (what, front, called, meanwhile, comes) in [
            ("called", other, true, none, true),
            ("by itself", starter, false, none, false),
            ("typed elsewhere since", starter, true, |h| h.tap_key(KEY_A), false),
            ("made again late", other, true, late, false),
        ] {
            h.state.set_minimized(vault, true);
            call(&mut h, front, called);
            let xid = h.hide_x11(&x, vault);
            // Wine's WM_HINTS undo what minimizing set; here it is taken back.
            x.set_atoms(xid, "_NET_WM_STATE", &[]);
            x.set_property(xid, UNFOCUSED.0, UNFOCUSED.1);
            meanwhile(&mut h);
            vault = h.show_x11(&x, xid);
            assert_eq!(h.state.focused, Some(if comes { vault } else { front }), "{what}");
        }
        call(&mut h, other, true);
        h.map_x11_set(&x, "vault", (120, 80), UNFOCUSED);
        assert_eq!(h.state.focused, Some(other), "a new window of it");
    }

    #[test]
    fn a_token_used_up_by_a_window_shown_unfocused_counts_for_its_programs_next_one() {
        // A pid no other test grants: the recorded launches are shared.
        const VIEWER: i32 = i32::MAX - 707;
        let (mut h, x, _term, heir) = beside_x11(false);
        let splash = h.map_x11_set(&x, "splash", (120, 80), UNFOCUSED);
        let main = h.map_x11(&x, "viewer", 300, 200);
        for w in [splash, main] {
            h.state.win_mut(w).expect("a window").x11_pid = Some(VIEWER);
        }
        assert_eq!(h.state.focused, Some(heir));
        assert_eq!(h.state.opens_unfocused(splash, true, false), Some(true));
        assert!(h.state.takes_focus_on_map(main, false));
        h.state.win_mut(main).expect("the viewer").launch = None;
        assert!(!h.state.takes_focus_on_map(main, false));
    }

    #[test]
    fn a_window_shown_unfocused_as_its_programs_one_closes_opens_on_top_and_leaves_the_handover() {
        for asked_to_close in [false, true] {
            let (mut h, x, term, heir) = beside_x11(false);
            if asked_to_close {
                let tool = h.map_x11(&x, "setup.exe", 200, 100);
                h.state.note_close_asked(tool);
            } else {
                click_x11_box_away(&mut h, &x, heir, None);
            }
            let splash = h.map_x11_set(&x, "splash", (120, 80), UNFOCUSED);
            assert_eq!(h.state.focused, Some(heir));
            let asked = format!("asked to close: {asked_to_close}");
            assert!(stacks_over(&h, splash, heir), "{asked}");
            assert!(!asks_attention(&h, splash), "{asked}");
            let next = h.map_x11(&x, "wizard", 300, 200);
            assert_eq!(h.state.focused, Some(next), "{asked}");
            h.hide_x11(&x, next);
            h.state.focus_window(heir);
            drop(term);
            h.until("the window in front closes", |s| s.win(heir).is_none());
            assert_eq!(h.state.focused, Some(splash), "{asked}");
        }
    }

    #[test]
    fn an_x11_window_shown_unfocused_under_a_fullscreen_one_asks_for_attention() {
        let (mut h, x, _term, _) = beside_x11(false);
        let show = h.map_x11(&x, "show", 400, 300);
        h.state.focus_window(show);
        h.state.set_fullscreen(show, true);
        let owner = h.x11_id(show);
        let own = h.map_x11_owned_set(&x, "show", (120, 80), owner, UNFOCUSED);
        assert!(stacks_over(&h, own, show));
        assert!(!asks_attention(&h, own));
        let covered = h.map_x11_set(&x, "show", (120, 80), UNFOCUSED);
        assert_eq!(h.state.focused, Some(show));
        assert!(asks_attention(&h, covered));
    }

    /// `x` asks for its X window `window` to be active.
    fn send_ask(x: &X11Client, window: u32) {
        x.ask(window, "_NET_ACTIVE_WINDOW", [2, 0, 0, 0, 0]);
    }

    /// `x` hears from here on when `_NET_ACTIVE_WINDOW` is written ([`tells_active`]).
    fn hear_active(x: &X11Client) {
        use x11rb::protocol::xproto::{ChangeWindowAttributesAux, EventMask};
        let events = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
        x.conn().change_window_attributes(x.root(), &events).expect("events");
        x.conn().flush().expect("X flush");
    }

    fn tells_active(c: &x11rb::rust_connection::RustConnection, e: &Event) -> bool {
        let active = |atom| atom == crate::harness::x11::x_atom(c, "_NET_ACTIVE_WINDOW");
        matches!(e, Event::PropertyNotify(e) if active(e.atom))
    }

    /// Whether X was told which window is active since the last call.
    fn told_active(h: &mut crate::harness::Harness, x: &X11Client) -> bool {
        h.run_for(SETTLED_MS);
        x_once(h, x, |c| {
            let events = std::iter::from_fn(|| c.poll_for_event().expect("an event"));
            events.fold(false, |told, e| told | tells_active(c, &e))
        })
    }

    #[test]
    fn an_x11_program_that_asked_before_its_window_opens_behind_hears_who_is_active() {
        let (mut h, x, _term, terminal) = beside_x11(false);
        let window = h.map_x11_set(&x, "editor", (200, 100), UNFOCUSED);
        let xid = h.hide_x11(&x, window);
        hear_active(&x);
        for asks in [false, true] {
            told_active(&mut h, &x);
            x.conn().map_window(xid).expect("map_window");
            if asks {
                send_ask(&x, xid);
            }
            let window = h.show_x11(&x, xid);
            assert_eq!(h.state.focused, Some(terminal));
            assert_eq!(told_active(&mut h, &x), asks);
            h.hide_x11(&x, window);
        }
    }

    /// [`send_ask`], and Reprise has heard it.
    pub(crate) fn ask_active(h: &mut crate::harness::Harness, x: &X11Client, window: u32) {
        send_ask(x, window);
        // The window manager hears a client's requests in order, so the title comes after the ask.
        static ASKS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let nth = ASKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let title = format!("ask {nth}");
        let (name, kind) = (AtomEnum::WM_NAME, AtomEnum::STRING);
        (x.conn())
            .change_property8(PropMode::REPLACE, window, name, kind, title.as_bytes())
            .expect("WM_NAME");
        x11rb::connection::Connection::flush(x.conn()).expect("X flush");
        h.until("the ask is heard", |s| {
            let titled = |x: &crate::window::Window| x.x11().is_some_and(|x| x.title() == title);
            s.windows.iter().any(titled)
        });
    }

    /// A desk with an X11 program's window in front and one it shows unfocused, which never had
    /// the keyboard. The terminal is another program's.
    fn shown_unfocused()
    -> (crate::harness::Harness, X11Client, crate::harness::TestClient, [WindowId; 3]) {
        let (mut h, x, term, terminal) = beside_x11(false);
        let editor = h.map_x11(&x, "editor", 400, 300);
        h.state.focus_window(editor);
        let dialog = h.map_x11_set(&x, "editor", (120, 80), UNFOCUSED);
        assert_eq!(h.state.focused, Some(editor));
        (h, x, term, [terminal, editor, dialog])
    }

    #[test]
    fn an_x11_window_shown_unfocused_that_asks_to_be_active_takes_the_keyboard_from_its_program() {
        let (mut h, x, _term, [_, editor, dialog]) = shown_unfocused();
        let xid = h.x11_id(dialog);
        ask_active(&mut h, &x, xid);
        assert_eq!(h.state.focused, Some(dialog));
        h.hide_x11(&x, dialog);
        h.state.focus_window(editor);
        x.conn().map_window(xid).expect("map_window");
        send_ask(&x, xid);
        let dialog = h.show_x11(&x, xid);
        h.until("it has it asked before it shows", |s| s.focused == Some(dialog));
    }

    #[test]
    fn an_x11_program_that_asks_for_its_minimized_window_gets_it_back() {
        type Before = fn(&mut crate::harness::Harness);
        let pid = std::process::id() as i32;
        let picked: Before = |h| _ = h.state.grant_raise(None, Some(std::process::id() as i32));
        let snapped: Before = |h| {
            let snap = "snap.giraffe.giraffe-0b7a2c1e-5d3f-4a8b-9c6d-1e2f3a4b5c6d.scope";
            h.state.xwayland.proc = crate::sandbox::test_proc(snap, None);
            _ = h.state.grant_raise(None, Some(std::process::id() as i32));
        };
        let locked: Before = |h| crate::lockview::lock(&mut h.state);
        let stands = crate::xwayland::MINIMIZE_STANDS;
        for (what, own_front, before, after, back, focused) in [
            ("its program is in front", true, (|_| {}) as Before, stands, true, true),
            ("another one is in front", false, |_| {}, stands, true, false),
            ("picked in the tray", false, picked, stands, true, true),
            ("a sandboxed one picked in the tray", false, snapped, stands, true, false),
            ("the desktop is locked", true, locked, stands, true, false),
            ("just minimized", true, |_| {}, stands / 2, false, false),
        ] {
            let (mut h, x, _term, terminal) = beside_x11(false);
            h.state.xwayland.proc = crate::sandbox::test_proc("app-reprise-tool-1.scope", None);
            let [editor, other] = [(); 2].map(|()| h.map_x11(&x, "editor", 400, 300));
            assert_eq!(h.state.client_pid(editor), Some(pid));
            h.state.focus_window(editor);
            h.state.set_minimized(editor, true);
            let front = if own_front { other } else { terminal };
            h.state.focus_window(front);
            before(&mut h);
            crate::harness::clock::advance(after);
            let xid = h.x11_id(editor);
            ask_active(&mut h, &x, xid);
            assert_eq!(h.state.win(editor).unwrap().minimized, !back, "{what}");
            let holder = if focused { editor } else { front };
            assert_eq!(h.state.focused, Some(holder), "{what}");
            assert_eq!(asks_attention(&h, editor), back && !focused, "{what}");
            assert!(focused || !back || stacks_over(&h, front, editor), "{what}");
        }
    }

    #[test]
    fn an_ask_to_be_active_counts_once_as_it_arrives() {
        // A pid no other test grants: the recorded launches are shared.
        const STARTED: i32 = i32::MAX - 710;
        let (mut h, x, _term, [terminal, _, dialog]) = shown_unfocused();
        let xid = h.x11_id(dialog);
        h.state.focus_window(terminal);
        ask_active(&mut h, &x, xid);
        assert_eq!(h.state.focused, Some(terminal), "another program in front");
        h.state.win_mut(dialog).expect("the dialog").x11_pid = Some(STARTED);
        mapfocus::grant(STARTED, h.state.turns.count());
        ask_active(&mut h, &x, xid);
        assert_eq!(h.state.focused, Some(terminal), "a second ask");
    }

    #[test]
    fn an_x11_program_brings_its_open_window_to_the_front_only_from_there_or_after_a_pick() {
        type Before = fn(&mut crate::harness::Harness, &X11Client, [WindowId; 3]);
        const TYPE: &str = "_NET_WM_WINDOW_TYPE";
        let normal = "_NET_WM_WINDOW_TYPE_NORMAL";
        let none: Before = |_, _, _| {};
        let picked: Before = |h, _, [t, ..]| {
            h.state.focus_window(t);
            _ = h.state.grant_raise(None, Some(std::process::id() as i32));
        };
        fn panel(h: &mut crate::harness::Harness, _: &X11Client, [_, f, _]: [WindowId; 3]) {
            h.state.layers_shell.focused = h.state.win(f).map(|x| x.wl_surface().clone());
        }
        fn own_box(h: &mut crate::harness::Harness, x: &X11Client, ids: [WindowId; 3]) {
            let [_, f, w] = ids;
            let (xid, owner) = (h.x11_id(w), [h.x11_id(f)]);
            let (kind, window) = (AtomEnum::WM_TRANSIENT_FOR, AtomEnum::WINDOW);
            (x.conn())
                .change_property32(PropMode::REPLACE, xid, kind, window, &owner)
                .expect("WM_TRANSIENT_FOR");
            x11rb::connection::Connection::flush(x.conn()).expect("X flush");
            h.until("it is its box", |s| s.is_owner_of(f, w));
            panel(h, x, ids);
        }
        // `told`: who is active, which a change of the focus tells too.
        for (what, kind, before, comes, told) in [
            ("it is in front", normal, |h, _, [_, _, w]| h.state.focus_window(w), true, false),
            ("its program is in front", normal, none, true, true),
            ("picked in the tray", normal, picked, true, true),
            (
                "picked in the tray, on another desktop",
                normal,
                |h, _, [t, _, w]| {
                    h.state.move_to_desktop(&[w], 1);
                    h.state.focus_window(t);
                    _ = h.state.grant_raise(None, Some(std::process::id() as i32));
                },
                true,
                true,
            ),
            (
                "a sandboxed one picked in the tray",
                normal,
                |h, _, [t, ..]| {
                    let snap = "snap.giraffe.giraffe-0b7a2c1e-5d3f-4a8b-9c6d-1e2f3a4b5c6d.scope";
                    h.state.xwayland.proc = crate::sandbox::test_proc(snap, None);
                    h.state.focus_window(t);
                    _ = h.state.grant_raise(None, Some(std::process::id() as i32));
                },
                false,
                true,
            ),
            ("a dock", "_NET_WM_WINDOW_TYPE_DOCK", none, false, true),
            ("a Wayland program", normal, |h, _, [t, ..]| h.state.focus_window(t), false, true),
            (
                "another X11 program",
                normal,
                |h, _, [_, f, _]| set_x11_pid(h, f, Some(OTHER)),
                false,
                true,
            ),
            (
                "nobody knows the processes",
                normal,
                |h, _, [_, f, w]| {
                    set_x11_pid(h, f, None);
                    set_x11_pid(h, w, None);
                },
                false,
                true,
            ),
            ("the desktop", normal, |h, _, _| h.click(1000.0, 700.0), false, true),
            ("a panel", normal, panel, false, true),
            ("a panel, with a box of the window in front", normal, own_box, false, false),
            (
                "a panel, with such a box and its window on another desktop",
                normal,
                |h, x, ids| {
                    own_box(h, x, ids);
                    h.state.move_to_desktop(&[ids[2]], 1);
                },
                false,
                true,
            ),
            (
                "the Run box",
                normal,
                |h, _, _| {
                    h.state.run_action(&crate::config::Action::Run, 0);
                },
                false,
                true,
            ),
        ] as [(&str, &str, Before, bool, bool); 14]
        {
            let (mut h, x, _term, terminal) = beside_x11(false);
            h.state.xwayland.proc = crate::sandbox::test_proc("app-reprise-tool-1.scope", None);
            let window = h.map_x11_atoms(&x, "editor", (200, 100), &[(TYPE, &[kind])]);
            let front = h.map_x11(&x, "editor", 400, 300);
            h.state.focus_window(front);
            before(&mut h, &x, [terminal, front, window]);
            let held = h.state.focused;
            let xid = h.x11_id(window);
            hear_active(&x);
            told_active(&mut h, &x);
            ask_active(&mut h, &x, xid);
            assert_eq!(h.state.focused, if comes { Some(window) } else { held }, "{what}");
            assert_eq!(told_active(&mut h, &x), told, "{what}: told who is active");
            assert!(!comes || stacks_over(&h, window, front), "{what}");
        }
        let (mut h, x, _term, _) = beside_x11(false);
        let front = h.map_x11(&x, "editor", 400, 300);
        let deaf = h.map_x11_override_deaf(&x, 120, 80);
        h.state.focus_window(front);
        let xid = h.x11_id(deaf);
        ask_active(&mut h, &x, xid);
        assert_eq!(h.state.focused, Some(front), "a window that refuses input");
    }

    fn set_x11_pid(h: &mut crate::harness::Harness, w: WindowId, pid: Option<i32>) {
        h.state.win_mut(w).expect("the window").x11_pid = pid;
    }

    #[test]
    fn an_ask_to_be_active_under_the_lock_or_from_another_desktop_is_ignored() {
        // A pid no other test grants: the recorded launches are shared.
        const STARTED: i32 = i32::MAX - 708;
        for locked in [true, false] {
            let (mut h, x, _term, [_, editor, dialog]) = shown_unfocused();
            let xid = h.x11_id(dialog);
            match locked {
                true => crate::lockview::lock(&mut h.state),
                false => h.state.move_to_desktop(&[dialog], 1),
            }
            h.dispatch();
            // Started by Reprise, it would take the keyboard from any window.
            h.state.win_mut(dialog).expect("the dialog").x11_pid = Some(STARTED);
            mapfocus::grant(STARTED, h.state.turns.count());
            let on = h.state.desktops.current;
            ask_active(&mut h, &x, xid);
            assert_eq!(h.state.focused, Some(editor), "locked: {locked}");
            if locked {
                crate::lockview::unlock(&mut h.state);
                h.dispatch();
            }
            assert_eq!(h.state.focused, Some(editor), "afterwards, locked: {locked}");
            assert_eq!(h.state.desktops.current, on);
        }
    }

    #[test]
    fn an_ask_to_be_active_under_a_prompt_gets_the_keyboard_once_that_closes() {
        // A pid no other test grants: the recorded launches are shared.
        const STARTED: i32 = i32::MAX - 709;
        for restores_itself in [false, true] {
            let (mut h, x, _term, [_, editor, dialog]) = shown_unfocused();
            let mut asker = h.connect_as(mapfocus::TEST_PROMPT_PID);
            let prompt = h.map_toplevel(&mut asker, "reprise.polkit", 300, 200);
            assert_eq!(h.state.focused, Some(prompt.id));
            h.state.win_mut(dialog).expect("the dialog").x11_pid = Some(STARTED);
            mapfocus::grant(STARTED, h.state.turns.count());
            let xid = h.x11_id(dialog);
            ask_active(&mut h, &x, xid);
            assert_eq!(h.state.focused, Some(prompt.id));
            if restores_itself {
                h.state.set_minimized(dialog, true);
                crate::harness::clock::advance(crate::xwayland::MINIMIZE_STANDS);
                ask_active(&mut h, &x, xid);
                assert!(!h.state.win(dialog).unwrap().minimized);
                assert_eq!(h.state.focused, Some(prompt.id), "back under it");
            }
            asker.destroy(prompt);
            h.roundtrip(&mut asker);
            let next = if restores_itself { editor } else { dialog };
            assert_eq!(h.state.focused, Some(next), "restores itself: {restores_itself}");
        }
    }

    #[test]
    fn an_override_redirect_window_mapping_under_the_lock_has_no_keyboard_after_it() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        crate::lockview::lock(&mut h.state);
        h.dispatch();
        h.map_x11_override(&x, 120, 80, None);
        crate::lockview::unlock(&mut h.state);
        h.dispatch();
        assert_eq!(h.state.focused, None);
    }

    use crate::harness::x11::{X11Client, x_answer, x_once};
    use crate::window::FIXED_DIALOG_TAG;
    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, InputFocus, PropMode};
    use x11rb::wrapper::ConnectionExt as _;

    /// `x` moves the X input focus to `window`, as XSetInputFocus does.
    fn move_x_focus(x: &X11Client, window: u32) {
        (x.conn())
            .set_input_focus(InputFocus::NONE, window, x11rb::CURRENT_TIME)
            .expect("set_input_focus");
        x.conn().flush().expect("X flush");
    }

    fn x_focus(c: &x11rb::rust_connection::RustConnection) -> u32 {
        let asked = c.get_input_focus().expect("get_input_focus");
        asked.reply().expect("the X focus").focus
    }

    /// Longer than the X focus takes to go back.
    const SETTLED_MS: u64 = 300;

    #[test]
    fn the_x_focus_goes_back_when_another_program_moves_it() {
        let (mut h, x, _term, editor) = beside_x11(true);
        let editor_xid = h.x11_id(editor);
        let thief = h.map_x11(&x, "thief", 200, 100);
        assert_eq!(h.state.focused, Some(editor), "it opens behind");
        let thief_xid = h.x11_id(thief);
        assert_eq!(x_answer(&mut h, &x, &editor_xid, x_focus), editor_xid);
        for (to, what) in [
            (thief_xid, "another program's window"),
            (x11rb::NONE, "none"),
            (x.root(), "the root window"),
            (thief_xid, "another program's window again"),
        ] {
            move_x_focus(&x, to);
            let at = x_answer(&mut h, &x, &editor_xid, x_focus);
            assert_eq!(at, editor_xid, "after a move to {what}");
        }
        move_x_focus(&x, thief_xid);
        h.hide_x11(&x, thief);
        let at = x_answer(&mut h, &x, &editor_xid, x_focus);
        assert_eq!(at, editor_xid, "the other program's window closed with it");
    }

    #[test]
    fn a_program_that_takes_the_x_focus_again_each_time_is_answered_at_a_slow_rate() {
        use x11rb::protocol::xproto;
        const FOR: std::time::Duration = std::time::Duration::from_millis(500);
        type Again = fn(&X11Client, u32);
        type Heard = fn(&x11rb::rust_connection::RustConnection, &Event) -> bool;
        let lost_it: Heard = |_, e| matches!(e, Event::FocusOut(_));
        for (what, again, heard) in [
            ("takes it", move_x_focus as Again, lost_it),
            ("asks to be active", send_ask, tells_active),
        ] {
            let (mut h, x, _term, _) = beside_x11(true);
            let thief = h.map_x11(&x, "thief", 200, 100);
            let thief = h.x11_id(thief);
            h.run_for(SETTLED_MS);
            let lost = x_once(&mut h, &x, |c| {
                let events = xproto::ChangeWindowAttributesAux::new()
                    .event_mask(xproto::EventMask::FOCUS_CHANGE);
                c.change_window_attributes(thief, &events).expect("events");
                hear_active(&x);
                let end = std::time::Instant::now() + FOR;
                let mut lost = 0;
                again(&x, thief);
                while std::time::Instant::now() < end {
                    let e = c.poll_for_event().expect("an event");
                    if e.is_some_and(|e| heard(c, &e)) {
                        lost += 1;
                        again(&x, thief);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                lost
            });
            assert!((1..=19).contains(&lost), "{what}: {lost} times in {FOR:?}");
        }
    }

    /// An X11 window of another program that takes the X focus only by itself.
    fn map_asker(h: &mut crate::harness::Harness, x: &X11Client) -> WindowId {
        use smithay::xwayland::xwm::WmInputModel;
        let asker = h.map_x11(x, "asker", 400, 300);
        let xid = h.x11_id(asker);
        h.x11_only_asks_for_focus(x, xid);
        h.until("the window's input model", |s| {
            let x11 = s.win(asker).and_then(crate::window::Window::x11);
            x11.is_some_and(|x| x.input_model() == WmInputModel::GloballyActive)
        });
        h.state.win_mut(asker).expect("the asker").x11_pid = Some(OTHER);
        asker
    }

    #[test]
    fn a_window_that_only_asks_for_the_x_focus_loses_it_to_no_other_program() {
        let (mut h, x, _term, heir) = beside_x11(false);
        let asker = map_asker(&mut h, &x);
        let asker_xid = h.x11_id(asker);
        let thief = h.map_x11(&x, "thief", 200, 100);
        let thief_xid = h.x11_id(thief);
        h.state.focus_window(heir);
        move_x_focus(&x, thief_xid);

        h.state.focus_window(asker);
        let none = x11rb::NONE;
        let at = x_answer(&mut h, &x, &none, x_focus);
        assert_eq!(at, none);
        move_x_focus(&x, thief_xid);
        let at = x_answer(&mut h, &x, &none, x_focus);
        assert_eq!(at, none, "taken before it answers");
        let asked = x_once(&mut h, &x, |c| {
            let events = std::iter::from_fn(|| c.poll_for_event().expect("an event"));
            let times = events.filter_map(|e| match e {
                Event::ClientMessage(m) if m.window == asker_xid => Some(m.data.as_data32()[1]),
                _ => None,
            });
            times.last()
        });
        let time = asked.filter(|t| *t != x11rb::CURRENT_TIME).expect("asked at a time");
        (x.conn()).set_input_focus(InputFocus::NONE, asker_xid, time).expect("set_input_focus");
        x.conn().flush().expect("X flush");
        h.run_for(SETTLED_MS);
        assert_eq!(x_once(&mut h, &x, x_focus), asker_xid, "its answer");
    }

    #[test]
    fn a_window_that_loses_the_x_focus_soon_after_taking_it_is_asked_again() {
        let (mut h, x, _term, heir) = beside_x11(false);
        let asker = map_asker(&mut h, &x);
        let asker_xid = h.x11_id(asker);
        h.state.focus_window(heir);
        h.run_for(SETTLED_MS);
        let asked = |c: &x11rb::rust_connection::RustConnection| {
            let events = std::iter::from_fn(|| c.poll_for_event().expect("an event"));
            events.fold(false, |asked, e| {
                asked | matches!(e, Event::ClientMessage(m) if m.window == asker_xid)
            })
        };
        x_once(&mut h, &x, asked);
        h.state.focus_window(asker);
        assert!(x_answer(&mut h, &x, &true, asked), "asked");
        move_x_focus(&x, asker_xid);
        move_x_focus(&x, x11rb::NONE);
        assert!(x_answer(&mut h, &x, &true, asked), "asked again");
        h.run_for(SETTLED_MS);
        assert!(!x_once(&mut h, &x, asked), "once");
    }

    #[test]
    fn the_active_x11_window_is_the_window_managers_own_while_none_has_the_focus() {
        let (mut h, x, _term, foot) = beside_x11(false);
        let editor = h.map_x11(&x, "editor", 400, 300);
        let asker = map_asker(&mut h, &x);
        let [editor_xid, asker_xid] = [editor, asker].map(|w| h.x11_id(w));
        let root = x.root();
        let named = move |c: &x11rb::rust_connection::RustConnection, property| {
            crate::harness::x11::x_prop32(c, root, property).first().copied().unwrap_or(0)
        };
        let nobody = x_once(&mut h, &x, |c| named(c, "_NET_SUPPORTING_WM_CHECK"));
        type Step<'a> = (&'a str, &'a dyn Fn(&mut crate::harness::Harness), u32);
        let left_at_once = |h: &mut crate::harness::Harness| {
            h.state.focus_window(editor);
            h.state.focus_window(foot);
            h.state.turn_end();
        };
        let active = |c: &_| named(c, "_NET_ACTIVE_WINDOW");
        let takes_focus = |h: &mut crate::harness::Harness| {
            assert_eq!(x_answer(h, &x, &x11rb::NONE, x_focus), x11rb::NONE);
            move_x_focus(&x, asker_xid);
            assert_eq!(x_answer(h, &x, &asker_xid, x_focus), asker_xid);
        };
        let comes_back = |h: &mut crate::harness::Harness| {
            h.state.set_minimized(asker, true);
            h.state.set_minimized(asker, false);
            takes_focus(h);
        };
        let named_within = |h: &mut crate::harness::Harness, ms, since: std::time::Instant| {
            x_answer(h, &x, &asker_xid, active);
            assert!(since.elapsed() < std::time::Duration::from_millis(ms), "before its time");
        };
        let asks = |h: &mut crate::harness::Harness| {
            let asked = std::time::Instant::now();
            x.ask(asker_xid, "_NET_ACTIVE_WINDOW", [2, 0, 0, 0, 0]);
            named_within(h, 500, asked);
        };
        let behind_then_picked = |h: &mut crate::harness::Harness| {
            h.state.set_minimized(asker, true);
            h.state.restore_unfocused(asker);
            h.wait_out(1000);
            let picked = std::time::Instant::now();
            h.state.focus_window(asker);
            takes_focus(h);
            named_within(h, 1000, picked);
        };
        let away_again = |h: &mut crate::harness::Harness| {
            comes_back(h);
            h.state.set_minimized(asker, true);
            h.wait_out(1000);
        };
        let gone_again = |h: &mut crate::harness::Harness| {
            comes_back(h);
            h.hide_x11(&x, asker);
            h.wait_out(1000);
        };
        let steps: [Step; 18] = [
            ("none so far", &|_| {}, nobody),
            ("the editor", &|h| h.state.focus_window(editor), editor_xid),
            ("a Wayland window", &|h| h.state.focus_window(foot), nobody),
            ("the editor, left in the same turn", &left_at_once, nobody),
            ("asked", &|h| h.state.focus_window(asker), nobody),
            ("asked, without an answer", &|_| {}, asker_xid),
            ("the desktop", &|h| h.state.focus_desktop(), nobody),
            ("the editor again", &|h| h.state.focus_window(editor), editor_xid),
            ("back from minimized, and minimized again", &away_again, editor_xid),
            ("back, and it takes the focus", &comes_back, nobody),
            ("its program asks", &asks, asker_xid),
            ("the editor once more", &|h| h.state.focus_window(editor), editor_xid),
            ("back once more", &comes_back, nobody),
            ("its program does not ask", &|_| {}, asker_xid),
            ("back behind the editor, and picked later", &behind_then_picked, asker_xid),
            ("the editor at last", &|h| h.state.focus_window(editor), editor_xid),
            ("it goes", &|h| _ = h.hide_x11(&x, editor), asker_xid),
            ("the last one goes as it comes back", &gone_again, nobody),
        ];
        for (what, step, want) in steps {
            step(&mut h);
            h.run_for(SETTLED_MS);
            assert_eq!(x_answer(&mut h, &x, &want, active), want, "{what}");
        }
    }

    #[test]
    fn the_x_focus_goes_from_one_x11_window_to_the_next_with_no_moment_between() {
        use x11rb::protocol::xproto::{ChangeWindowAttributesAux, EventMask, NotifyDetail};
        let (mut h, x, _term, foot) = beside_x11(false);
        let [editor, tools] = ["editor", "tools"].map(|name| h.map_x11(&x, name, 400, 300));
        let root = x.root();
        let events = ChangeWindowAttributesAux::new().event_mask(EventMask::FOCUS_CHANGE);
        x.conn().change_window_attributes(root, &events).expect("events");
        x.conn().flush().expect("X flush");
        let lost = |c: &x11rb::rust_connection::RustConnection| {
            let events = std::iter::from_fn(|| c.poll_for_event().expect("an event"));
            events.fold(false, |lost, e| {
                let none = NotifyDetail::NONE;
                lost | matches!(e, Event::FocusIn(e) if e.event == root && e.detail == none)
            })
        };
        h.state.focus_window(editor);
        h.run_for(SETTLED_MS);
        x_once(&mut h, &x, lost);
        for (to, nobody) in [(tools, false), (editor, false), (foot, true)] {
            h.state.focus_window(to);
            h.run_for(SETTLED_MS);
            assert_eq!(x_once(&mut h, &x, lost), nobody);
        }
    }

    #[test]
    fn a_program_moves_the_x_focus_among_its_own_windows() {
        let (mut h, x, _term, _) = beside_x11(false);
        let main = h.map_x11(&x, "editor", 400, 300);
        let tools = h.map_x11(&x, "tools", 200, 100);
        let popup = h.map_x11_override(&x, 120, 80, None);
        let [main_xid, tools_xid, popup_xid] = [main, tools, popup].map(|w| h.x11_id(w));
        h.state.focus_window(main);
        // The moves come over another connection, which the X server may serve first.
        assert_eq!(x_answer(&mut h, &x, &main_xid, x_focus), main_xid);
        for (to, picked) in [(tools_xid, main_xid), (popup_xid, popup_xid)] {
            move_x_focus(&x, to);
            h.run_for(SETTLED_MS);
            assert_eq!(x_once(&mut h, &x, x_focus), to, "it stays");
            h.state.focus_window(main);
            h.run_for(SETTLED_MS);
            assert_eq!(x_once(&mut h, &x, x_focus), picked, "the window picked");
        }

        // A window of another process embedded in the focused one.
        h.state.win_mut(main).expect("the editor").x11_pid = Some(OTHER);
        h.state.focus_window(tools);
        assert_eq!(x_answer(&mut h, &x, &tools_xid, x_focus), tools_xid);
        h.state.focus_window(main);
        assert_eq!(x_answer(&mut h, &x, &main_xid, x_focus), main_xid);
        let plug = x.conn().generate_id().expect("an X id");
        (x.conn())
            .create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                plug,
                main_xid,
                0,
                0,
                50,
                50,
                0,
                x11rb::protocol::xproto::WindowClass::INPUT_OUTPUT,
                x11rb::COPY_FROM_PARENT,
                &Default::default(),
            )
            .expect("create_window");
        x.conn().map_window(plug).expect("map_window");
        move_x_focus(&x, plug);
        h.run_for(SETTLED_MS);
        assert_eq!(x_once(&mut h, &x, x_focus), plug, "it stays");
    }

    #[test]
    fn an_x11_programs_next_window_maps_behind_late_after_input_or_for_another_program() {
        type Between = fn(&mut crate::harness::Harness, WindowId);
        let cases: [(&str, Option<i32>, Between); 5] = [
            ("another program's box closed", Some(JOB), |_, _| {}),
            ("a key into the heir", None, |h, _| {
                h.tap_key(KEY_A);
            }),
            ("a click into the heir", None, click_middle),
            ("input to Reprise", None, |h, _| h.state.input_to_reprise()),
            ("a moment late", None, |h, _| {
                let handover = h.state.focus_handover.as_mut().expect("a handover");
                handover.at -= mapfocus::HANDOVER;
            }),
        ];
        for x11_heir in [false, true] {
            let (mut h, x, _term, heir) = beside_x11(x11_heir);
            for (why, pid, between) in cases {
                click_x11_box_away(&mut h, &x, heir, pid);
                between(&mut h, heir);
                let next = h.map_x11(&x, "setup.exe", 300, 200);
                assert_eq!(h.state.focused, Some(heir), "{why}, over an X11 one: {x11_heir}");
                h.hide_x11(&x, next);
            }
            let first = h.map_x11(&x, "splash", 200, 100);
            assert_eq!(h.state.focused, Some(heir), "it opens behind");
            h.hide_x11(&x, first);
            h.map_x11(&x, "setup.exe", 300, 200);
            assert_eq!(h.state.focused, Some(heir), "the one that closed had no keyboard");
        }
    }

    #[test]
    fn the_box_a_drop_brings_up_takes_the_keyboard_and_raises_its_window() {
        let (mut h, _a, mut b, target) = crate::harness::drop_from_a_onto_b();
        let source = h.state.focused;
        let mut other = h.connect_as(OTHER);
        h.map_toplevel(&mut other, "other.app", 300, 200);
        assert_eq!(h.state.focused, source, "another program's window maps behind");
        let warning = h.map_modal(&mut b, "target.app", target, (200, 100));
        assert_eq!(h.state.focused, Some(warning.id));
        assert!(
            (h.state.focus_order).ends_with(&[target.id, warning.id]),
            "the box comes up with the window it was dropped on: {:?}",
            h.state.focus_order
        );
    }

    #[test]
    fn a_drops_box_maps_behind_after_a_turn_a_key_elsewhere_or_the_grace() {
        let behind =
            |moved_on: &dyn Fn(&mut crate::harness::Harness, &mut crate::harness::TestClient),
             why: &str| {
                let (mut h, mut a, mut b, target) = crate::harness::drop_from_a_onto_b();
                let source = h.state.focused;
                moved_on(&mut h, &mut a);
                assert_eq!(h.state.focused, source, "the keyboard stays: {why}");
                h.map_modal(&mut b, "target.app", target, (200, 100));
                assert_eq!(h.state.focused, source, "the box maps behind: {why}");
            };
        behind(&|h, _| h.state.turns.input_to(None), "a turn");
        behind(
            &|h, a| {
                h.tap_key(KEY_A);
                h.roundtrip(a);
            },
            "typing on into the source",
        );
        behind(
            &|h, a| {
                let w = (h.state.focused).and_then(|id| h.state.win(id)).expect("the source");
                let c = w.geom.client;
                let (x, y) = (w.x + c.x + c.width / 2, w.y + c.y + c.height / 2);
                h.click(f64::from(x), f64::from(y));
                h.roundtrip(a);
            },
            "a click into the source",
        );
        behind(
            &|h, _| {
                h.state.drop_handover.as_mut().expect("a drop").at -= mapfocus::LAUNCH_GRACE;
            },
            "past the drop's grace",
        );
        let (mut h, _a, mut b, target) = crate::harness::drop_from_a_onto_b();
        let mut other = h.connect_as(OTHER);
        let front = h.map_toplevel(&mut other, "other.app", 300, 200);
        h.state.focus_window(front.id);
        h.map_modal(&mut b, "target.app", target, (200, 100));
        assert_eq!(h.state.focused, Some(front.id), "another window came up since");
    }

    #[test]
    fn an_unanswered_drop_or_a_note_takes_no_keyboard() {
        // One desktop at a time: two of them side by side overflow a test thread's stack.
        for how in ["never answered", "declined"] {
            let (mut h, _a, mut b, target) = match how {
                "declined" => crate::harness::drop_from_a_onto_b_declined(),
                _ => crate::harness::drop_from_a_onto_b_taking(false),
            };
            let source = h.state.focused;
            h.map_modal(&mut b, "target.app", target, (200, 100));
            assert_eq!(h.state.focused, source, "{how}");
        }

        let (mut h, _a, mut b, _target) = crate::harness::drop_from_a_onto_b();
        let source = h.state.focused;
        h.map_toplevel(&mut b, crate::mapfocus::NOTE_APP_ID, 200, 180);
        assert_eq!(h.state.focused, source, "a note needs a token");
    }
}

#[cfg(test)]
thread_local! {
    /// Maps this test thread weighed in [`State::takes_focus_on_map`].
    pub(crate) static WEIGHED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
