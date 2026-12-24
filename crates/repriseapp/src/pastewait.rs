//! A paste reads as if it were synchronous: while its source has not answered, the program's user
//! input waits here for at most [`PASTE_HOLD`] and then goes on in the order it came. Drawing,
//! timers, focus and drags go on; a drop re-checks the modal gate when its data arrives.
//!
//! A key or commit typed ahead for a window that a box opened by replayed input now gates goes to
//! that box; pointer input keeps its window, and the gate.
//!
//! Key repeats are dropped and a motion replaces the one before it, so a slow source cannot flood
//! the queue.

use crate::{Event, PointerInput, WinId};
use reprisekit::access::Request;
use std::collections::VecDeque;
use std::time::Duration;
use zeroize::Zeroize;

/// From the ask.
pub const PASTE_HOLD: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PasteId(u64);

#[derive(Debug, PartialEq)]
pub enum Held {
    Event(Event),
    Reader(Request),
}

struct Out {
    id: PasteId,
    win: WinId,
    /// [`PASTE_HOLD`] has not passed since the ask.
    holds: bool,
}

#[derive(Default)]
pub struct PasteWait {
    out: Vec<Out>,
    landed: Vec<(PasteId, WinId, Event)>,
    held: VecDeque<(WinId, Held)>,
    next: u64,
    /// The boxes input replayed in this wait opened, still open.
    boxes: Vec<WinId>,
    /// The keysyms [`PasteWait::aim`] sent down to a box, and that box, until they come up.
    downs: Vec<(u32, WinId)>,
    /// What [`PasteWait::pop`] last handed on was held input, not a landed paste.
    replayed: bool,
}

impl PasteWait {
    /// The host calls [`PasteWait::release`] [`PASTE_HOLD`] later.
    pub fn begin(&mut self, win: WinId) -> PasteId {
        self.next += 1;
        let id = PasteId(self.next);
        self.out.push(Out {
            id,
            win,
            holds: true,
        });
        id
    }

    /// [`PASTE_HOLD`] passed since the ask; true when input waited on this paste.
    pub fn release(&mut self, id: PasteId) -> bool {
        let o = self.out.iter_mut().find(|o| o.id == id && o.holds);
        o.map(|o| o.holds = false).is_some()
    }

    /// `ev` is None when the read failed. Dropped when the paste is no longer out.
    pub fn land(&mut self, id: PasteId, ev: Option<Event>) {
        let Some(i) = self.out.iter().position(|o| o.id == id) else {
            if let Some(ev) = ev {
                wipe(ev);
            }
            return;
        };
        let o = self.out.remove(i);
        if let Some(ev) = ev {
            self.landed.push((id, o.win, ev));
        }
    }

    /// Drops the pastes for windows `open` says are gone; true when any was.
    pub fn close(&mut self, open: impl Fn(WinId) -> bool) -> bool {
        let before = self.out.len();
        self.out.retain(|o| open(o.win));
        let (gone, kept) = std::mem::take(&mut self.landed)
            .into_iter()
            .partition(|l| !open(l.1));
        self.landed = kept;
        gone.into_iter()
            .for_each(|(_, _, ev): (_, _, Event)| wipe(ev));
        self.out.len() != before
    }

    /// Drops every paste and the input that waited ([`crate::Reply::drop_pastes`]). Releases stay,
    /// so a key or button the program saw go down still comes up.
    pub fn forget(&mut self) {
        self.out.clear();
        self.landed.drain(..).for_each(|(_, _, ev)| wipe(ev));
        let release = |h: &Held| {
            matches!(
                h,
                Held::Event(Event::KeyUp(_) | Event::Pointer(PointerInput::Release { .. }))
            )
        };
        self.held.retain(|(_, h)| release(h));
    }

    /// Whether input waits: a paste holds it, or something that waited has not all gone on yet.
    pub fn holding(&self) -> bool {
        self.out.iter().any(|o| o.holds) || !self.landed.is_empty() || !self.held.is_empty()
    }

    /// `Some` goes on now; `None` was kept behind a paste.
    pub fn hold(&mut self, win: WinId, ev: Event) -> Option<Event> {
        let motion = |ev: &Event| matches!(ev, Event::Pointer(PointerInput::Motion { .. }));
        if !self.holding() {
            return Some(ev);
        }
        match self.held.back_mut() {
            Some((w, Held::Event(last))) if motion(&ev) && *w == win && motion(last) => *last = ev,
            _ => self.held.push_back((win, Held::Event(ev))),
        }
        None
    }

    pub fn hold_reader(&mut self, win: WinId, req: Request) -> Option<Request> {
        if !self.holding() {
            return Some(req);
        }
        self.held.push_back((win, Held::Reader(req)));
        None
    }

    /// Where `ev` goes on, `gate` being the box that gates `win` (None for input that did not
    /// wait). A key's release goes where its press went, also once the wait is over.
    pub fn aim(&mut self, win: WinId, ev: &Event, gate: Option<WinId>) -> WinId {
        match ev {
            Event::Key(k) | Event::SuperKey(k) => match gate.filter(|g| self.boxes.contains(g)) {
                Some(b) => {
                    if k.sym != 0 {
                        self.downs.push((k.sym, b));
                    }
                    b
                }
                None => win,
            },
            Event::KeyUp(k) => match self.downs.iter().position(|d| d.0 == k.sym) {
                Some(i) => self.downs.remove(i).1,
                None => win,
            },
            _ => win,
        }
    }

    /// A press that is no repeat: a release still owed to a box for an earlier one never comes.
    pub fn pressed(&mut self, sym: u32) {
        self.downs.retain(|d| d.0 != sym);
    }

    /// A box that replayed input opened takes the keys typed ahead ([`PasteWait::aim`]). A box that
    /// a landed paste opens does not: those keys were typed before it was asked for.
    pub fn opened(&mut self, before: &[WinId], after: &[WinId]) {
        self.boxes.retain(|b| after.contains(b));
        if self.replayed {
            let new = after.iter().filter(|b| !before.contains(b));
            self.boxes.extend(new);
        }
    }

    /// A landed paste waits for every earlier one that still holds input; held input goes last.
    pub fn pop(&mut self) -> Option<(WinId, Held)> {
        let holder = self.out.iter().filter(|o| o.holds).map(|o| o.id).min();
        let first = (self.landed.iter().enumerate())
            .filter(|(_, l)| holder.is_none_or(|h| l.0 < h))
            .min_by_key(|(_, l)| l.0)
            .map(|(i, _)| i);
        if let Some(i) = first {
            let (_, win, ev) = self.landed.remove(i);
            self.replayed = false;
            return Some((win, Held::Event(ev)));
        }
        let next = match holder {
            None => self.held.pop_front(),
            Some(_) => None,
        };
        self.replayed = next.is_some();
        if next.is_none() && !self.holding() {
            self.boxes.clear();
        }
        next
    }
}

fn wipe(ev: Event) {
    if let Event::Pasted(mut t) | Event::PastedPrimary(mut t) = ev {
        t.zeroize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{KeyInput, MAIN, Mods};
    use reprisekit::access::{Act, ROOT};
    use reprisekit::textedit::{EditKey, keysym};

    const BOX: WinId = WinId::named("box");

    fn key(ch: char, ctrl: bool) -> KeyInput {
        let edit = (ctrl && ch == 'v').then_some(EditKey::Paste);
        KeyInput {
            sym: ch as u32,
            utf8: (!ctrl).then(|| ch.to_string()),
            mods: Mods {
                ctrl,
                ..Mods::default()
            },
            edit,
        }
    }

    fn escape() -> KeyInput {
        KeyInput {
            sym: keysym::ESCAPE,
            utf8: None,
            mods: Mods::default(),
            edit: None,
        }
    }

    fn name(k: &KeyInput) -> String {
        match k.sym {
            keysym::ESCAPE => "Escape".into(),
            keysym::RETURN => "Enter".into(),
            sym => char::from_u32(sym).map_or("?".into(), String::from),
        }
    }

    /// Ctrl+V asks for the clipboard, Ctrl+O raises a box, Ctrl+S or a paste of "clash" opens a
    /// modal BOX over MAIN that Escape closes.
    #[derive(Default)]
    struct Prog {
        handled: Vec<String>,
        box_up: bool,
        modal: bool,
        closed: bool,
    }

    impl Prog {
        /// `input` for `win`; true when it asks for the clipboard.
        fn input(&mut self, win: WinId, input: Held) -> bool {
            let note = match &input {
                Held::Reader(_) => "reader".to_string(),
                Held::Event(Event::Key(k)) if k.edit == Some(EditKey::Paste) => "Ctrl+V".into(),
                Held::Event(Event::Key(k)) if k.mods.ctrl && k.sym == 'o' as u32 => {
                    self.box_up = true;
                    "Ctrl+O".into()
                }
                Held::Event(Event::Key(k)) if k.mods.ctrl && k.sym == 's' as u32 => {
                    self.modal = true;
                    "Ctrl+S".into()
                }
                Held::Event(Event::Key(k)) if win == BOX && k.sym == keysym::ESCAPE => {
                    self.modal = false;
                    self.closed = true;
                    "Escape".into()
                }
                Held::Event(Event::Key(k)) => name(k),
                Held::Event(Event::SuperKey(k)) => format!("Super+{}", name(k)),
                Held::Event(Event::KeyUp(k)) => format!("{} up", name(k)),
                Held::Event(Event::Pasted(t)) if t == "clash" => {
                    self.modal = true;
                    "clash opens the box".into()
                }
                Held::Event(Event::Pasted(t)) if self.box_up => format!("{t} under the box"),
                Held::Event(Event::Pasted(t)) => t.clone(),
                Held::Event(other) => format!("{other:?}"),
            };
            let win = if win == MAIN { "MAIN" } else { "BOX" };
            self.handled.push(format!("{win} {note}"));
            matches!(input, Held::Event(Event::Key(k)) if k.edit == Some(EditKey::Paste))
        }
    }

    /// The host's part.
    struct Seat {
        wait: PasteWait,
        prog: Prog,
        asked: Vec<PasteId>,
    }

    impl Seat {
        fn new() -> Seat {
            Seat {
                wait: PasteWait::default(),
                prog: Prog::default(),
                asked: Vec::new(),
            }
        }

        fn send(&mut self, win: WinId, input: Held) {
            if self.prog.input(win, input) {
                self.asked.push(self.wait.begin(win));
            }
        }

        fn gate(&self, win: WinId) -> Option<WinId> {
            (win == MAIN && self.prog.modal).then_some(BOX)
        }

        fn boxes(&self) -> Vec<WinId> {
            self.gate(MAIN).into_iter().collect()
        }

        fn deliver(&mut self, win: WinId, input: Held) {
            let key = matches!(
                input,
                Held::Event(Event::Key(_) | Event::SuperKey(_) | Event::KeyUp(_))
            );
            if key && (self.gate(win).is_some() || (win == BOX && self.prog.closed)) {
                return;
            }
            self.send(win, input);
        }

        /// As the host takes it: a press clears a release owed to a box.
        fn input(&mut self, win: WinId, ev: Event) {
            if let Event::Key(k) | Event::SuperKey(k) = &ev {
                self.wait.pressed(k.sym);
            }
            if let Some(ev) = self.wait.hold(win, ev) {
                let to = self.wait.aim(win, &ev, None);
                self.deliver(to, Held::Event(ev));
            }
        }

        fn key(&mut self, win: WinId, k: KeyInput) {
            self.input(win, Event::Key(k));
        }

        fn tap(&mut self, win: WinId, k: KeyInput) {
            self.input(win, Event::Key(k.clone()));
            self.input(win, Event::KeyUp(k));
        }

        fn go_on(&mut self) {
            while let Some((win, input)) = self.wait.pop() {
                let before = self.boxes();
                let to = match &input {
                    Held::Event(ev) => self.wait.aim(win, ev, self.gate(win)),
                    Held::Reader(_) => win,
                };
                self.deliver(to, input);
                self.wait.opened(&before, &self.boxes());
            }
        }

        fn answer(&mut self, n: usize, text: &str) {
            self.wait
                .land(self.asked[n], Some(Event::Pasted(text.into())));
            self.go_on();
        }

        fn hold_passes(&mut self, n: usize) {
            if self.wait.release(self.asked[n]) {
                self.go_on();
            }
        }

        fn handled(&self) -> Vec<&str> {
            self.prog.handled.iter().map(|s| s.as_str()).collect()
        }
    }

    #[test]
    fn a_key_typed_after_ctrl_v_is_handled_after_the_paste_lands() {
        let mut s = Seat::new();
        s.key(MAIN, key('v', true));
        s.key(MAIN, key('o', true));
        assert_eq!(s.handled(), ["MAIN Ctrl+V"], "Ctrl+O waits for the paste");
        s.answer(0, "pasted");
        assert_eq!(s.handled(), ["MAIN Ctrl+V", "MAIN pasted", "MAIN Ctrl+O"]);
        assert!(!s.wait.holding());
        assert!(
            !s.wait.release(s.asked[0]),
            "its hold has nothing to let go"
        );
    }

    #[test]
    fn a_second_ctrl_v_waits_for_the_first_paste_and_the_keys_after_it_for_the_second() {
        let mut s = Seat::new();
        s.key(MAIN, key('v', true));
        s.key(MAIN, key('v', true));
        s.key(MAIN, key('x', false));
        s.answer(0, "one");
        assert_eq!(s.handled(), ["MAIN Ctrl+V", "MAIN one", "MAIN Ctrl+V"]);
        s.key(MAIN, key('y', false));
        s.answer(1, "two");
        assert_eq!(
            s.handled(),
            [
                "MAIN Ctrl+V",
                "MAIN one",
                "MAIN Ctrl+V",
                "MAIN two",
                "MAIN x",
                "MAIN y"
            ]
        );
    }

    #[test]
    fn input_goes_on_once_the_hold_passes_and_the_paste_still_lands_after_it() {
        let mut s = Seat::new();
        s.key(MAIN, key('v', true));
        s.key(MAIN, key('o', true));
        s.hold_passes(0);
        assert_eq!(s.handled(), ["MAIN Ctrl+V", "MAIN Ctrl+O"]);
        s.key(MAIN, key('a', false));
        assert_eq!(
            s.handled().last(),
            Some(&"MAIN a"),
            "input goes straight on"
        );
        s.answer(0, "late");
        assert_eq!(
            s.handled(),
            [
                "MAIN Ctrl+V",
                "MAIN Ctrl+O",
                "MAIN a",
                "MAIN late under the box"
            ]
        );
    }

    #[test]
    fn a_paste_past_its_hold_lands_ahead_of_the_input_held_for_a_later_paste() {
        let mut s = Seat::new();
        s.key(MAIN, key('v', true));
        s.key(MAIN, key('v', true));
        s.key(MAIN, key('x', false));
        s.hold_passes(0);
        assert_eq!(
            s.handled(),
            ["MAIN Ctrl+V", "MAIN Ctrl+V"],
            "x waits on the second"
        );
        s.answer(0, "one");
        assert_eq!(s.handled().last(), Some(&"MAIN one"));
        s.answer(1, "two");
        assert_eq!(
            s.handled(),
            [
                "MAIN Ctrl+V",
                "MAIN Ctrl+V",
                "MAIN one",
                "MAIN two",
                "MAIN x"
            ]
        );
    }

    #[test]
    fn a_forgotten_paste_never_arrives_and_only_releases_of_its_held_input_go_on() {
        let mut s = Seat::new();
        s.key(MAIN, key('v', true));
        s.key(MAIN, key('a', false));
        assert!(s.wait.hold(MAIN, Event::KeyUp(key('a', false))).is_none());
        s.key(MAIN, escape());
        s.wait.forget();
        s.go_on();
        assert_eq!(s.handled(), ["MAIN Ctrl+V", "MAIN a up"]);
        s.answer(0, "hunter2");
        assert_eq!(s.handled(), ["MAIN Ctrl+V", "MAIN a up"]);
        assert!(!s.wait.holding());
    }

    #[test]
    fn a_later_paste_landing_first_waits_for_the_earlier_one_and_held_input_for_both() {
        let mut w = PasteWait::default();
        let a = w.begin(MAIN);
        let b = w.begin(BOX);
        assert!(w.hold(MAIN, Event::Key(key('x', false))).is_none());
        w.land(b, Some(Event::Pasted("b".into())));
        assert_eq!(w.pop(), None, "b waits for a");
        w.land(a, Some(Event::Pasted("a".into())));
        let replayed: Vec<_> = std::iter::from_fn(|| w.pop()).collect();
        assert_eq!(
            replayed,
            [
                (MAIN, Held::Event(Event::Pasted("a".into()))),
                (BOX, Held::Event(Event::Pasted("b".into()))),
                (MAIN, Held::Event(Event::Key(key('x', false)))),
            ]
        );
    }

    #[test]
    fn a_screen_readers_request_waits_with_the_keys() {
        let mut s = Seat::new();
        let req = Request {
            node: ROOT,
            act: Act::Focus,
        };
        s.key(MAIN, key('v', true));
        assert_eq!(s.wait.hold_reader(MAIN, req), None);
        s.key(MAIN, key('x', false));
        s.answer(0, "pasted");
        assert_eq!(
            s.handled(),
            ["MAIN Ctrl+V", "MAIN pasted", "MAIN reader", "MAIN x"]
        );
        assert_eq!(s.wait.hold_reader(MAIN, req), Some(req), "nothing out");
    }

    #[test]
    fn motion_while_input_waits_keeps_only_the_newest_between_presses() {
        let mut w = PasteWait::default();
        let id = w.begin(MAIN);
        let motion = |x| Event::Pointer(PointerInput::Motion { x, y: 0 });
        let press = Event::Pointer(PointerInput::Press {
            x: 2,
            y: 0,
            button: crate::BTN_LEFT,
            time: 0,
            mods: Mods::default(),
        });
        for ev in [motion(1), motion(2), press.clone(), motion(3), motion(4)] {
            assert!(w.hold(MAIN, ev).is_none());
        }
        assert!(w.hold(BOX, motion(5)).is_none(), "another window's motion");
        w.land(id, None);
        let replayed: Vec<_> = std::iter::from_fn(|| w.pop()).collect();
        let held = |win, ev| (win, Held::Event(ev));
        assert_eq!(
            replayed,
            [
                held(MAIN, motion(2)),
                held(MAIN, press),
                held(MAIN, motion(4)),
                held(BOX, motion(5))
            ]
        );
    }

    #[test]
    fn a_closed_windows_paste_is_dropped_and_input_aimed_elsewhere_goes_on() {
        let mut s = Seat::new();
        s.key(BOX, key('v', true));
        s.key(MAIN, key('a', false));
        assert!(!s.wait.close(|_| true), "both windows open");
        assert!(s.wait.close(|w| w != BOX));
        s.go_on();
        assert_eq!(s.handled(), ["BOX Ctrl+V", "MAIN a"]);
        s.answer(0, "late");
        assert_eq!(
            s.handled(),
            ["BOX Ctrl+V", "MAIN a"],
            "the paste is not delivered"
        );
    }

    fn enter() -> KeyInput {
        KeyInput {
            sym: keysym::RETURN,
            utf8: None,
            mods: Mods::default(),
            edit: None,
        }
    }

    #[test]
    fn keys_typed_ahead_of_a_box_a_replayed_key_opens_go_to_that_box() {
        let mut s = Seat::new();
        s.tap(MAIN, key('v', true));
        s.tap(MAIN, key('s', true));
        for ch in ['n', 'a'] {
            s.tap(MAIN, key(ch, false));
        }
        s.tap(MAIN, enter());
        s.answer(0, "pasted");
        assert_eq!(
            s.handled(),
            [
                "MAIN Ctrl+V",
                "MAIN pasted",
                "MAIN v up",
                "MAIN Ctrl+S",
                "BOX n",
                "BOX n up",
                "BOX a",
                "BOX a up",
                "BOX Enter",
                "BOX Enter up"
            ],
            "the release of the key that opened the box stays behind its gate"
        );
        assert!(!s.wait.holding());
    }

    #[test]
    fn a_super_chord_typed_ahead_of_a_box_a_replayed_key_opens_goes_to_that_box() {
        let mut s = Seat::new();
        s.tap(MAIN, key('v', true));
        s.tap(MAIN, key('s', true));
        let f = key('f', false);
        s.input(MAIN, Event::SuperKey(f.clone()));
        s.input(MAIN, Event::KeyUp(f));
        s.answer(0, "pasted");
        assert_eq!(
            s.handled(),
            [
                "MAIN Ctrl+V",
                "MAIN pasted",
                "MAIN v up",
                "MAIN Ctrl+S",
                "BOX Super+f",
                "BOX f up"
            ]
        );
    }

    #[test]
    fn keys_after_a_paste_the_box_asks_for_still_go_to_the_box() {
        let mut s = Seat::new();
        s.key(MAIN, key('v', true));
        s.key(MAIN, key('s', true));
        s.key(MAIN, key('v', true));
        s.key(MAIN, key('n', false));
        s.answer(0, "one");
        s.answer(1, "two");
        assert_eq!(
            s.handled(),
            [
                "MAIN Ctrl+V",
                "MAIN one",
                "MAIN Ctrl+S",
                "BOX Ctrl+V",
                "BOX two",
                "BOX n"
            ]
        );
    }

    #[test]
    fn a_held_escape_closes_the_box_and_the_keys_after_it_go_to_the_window_again() {
        let mut s = Seat::new();
        s.tap(MAIN, key('v', true));
        s.tap(MAIN, key('s', true));
        s.key(MAIN, key('x', false));
        s.tap(MAIN, escape());
        s.input(MAIN, Event::KeyUp(key('x', false)));
        s.key(MAIN, key('y', false));
        s.answer(0, "pasted");
        assert_eq!(
            s.handled(),
            [
                "MAIN Ctrl+V",
                "MAIN pasted",
                "MAIN v up",
                "MAIN Ctrl+S",
                "BOX x",
                "BOX Escape",
                "MAIN y"
            ],
            "a release follows its press to the closed box, not to MAIN"
        );
    }

    #[test]
    fn keys_live_or_held_behind_a_box_no_replayed_key_opened_are_dropped() {
        let mut s = Seat::new();
        s.tap(MAIN, key('v', true));
        s.key(MAIN, key('a', false));
        s.prog.modal = true;
        s.answer(0, "pasted");
        s.tap(MAIN, key('s', true));
        s.prog.modal = false;
        s.key(MAIN, key('v', true));
        s.key(MAIN, key('s', true));
        s.answer(1, "two");
        s.key(MAIN, key('b', false));
        assert_eq!(
            s.handled(),
            [
                "MAIN Ctrl+V",
                "MAIN pasted",
                "MAIN Ctrl+V",
                "MAIN two",
                "MAIN Ctrl+S"
            ],
            "a box opened by something else, and live typing behind a box, keep the gate"
        );
    }

    #[test]
    fn keys_held_behind_a_box_a_landed_paste_opens_are_dropped() {
        let mut s = Seat::new();
        s.tap(MAIN, key('v', true));
        s.tap(MAIN, enter());
        s.answer(0, "clash");
        assert_eq!(
            s.handled(),
            ["MAIN Ctrl+V", "MAIN clash opens the box"],
            "Enter, typed before the box was asked for, does not answer it"
        );
    }

    #[test]
    fn a_box_one_wait_noted_takes_no_keys_held_in_the_next() {
        let mut s = Seat::new();
        s.key(MAIN, key('v', true));
        s.key(MAIN, key('s', true));
        s.answer(0, "one");
        s.key(BOX, key('v', true));
        s.key(MAIN, key('k', false));
        s.answer(1, "two");
        assert_eq!(
            s.handled(),
            [
                "MAIN Ctrl+V",
                "MAIN one",
                "MAIN Ctrl+S",
                "BOX Ctrl+V",
                "BOX two"
            ],
            "k, typed at MAIN behind the box, is dropped"
        );
    }

    #[test]
    fn a_release_after_the_wait_follows_its_press_to_the_box_until_the_key_goes_down_again() {
        let mut s = Seat::new();
        s.tap(MAIN, key('v', true));
        s.tap(MAIN, key('s', true));
        s.key(MAIN, key('n', false));
        s.key(MAIN, key('a', false));
        s.answer(0, "pasted");
        s.input(MAIN, Event::KeyUp(key('n', false)));
        s.tap(BOX, escape());
        s.tap(MAIN, key('a', false));
        assert_eq!(
            s.handled(),
            [
                "MAIN Ctrl+V",
                "MAIN pasted",
                "MAIN v up",
                "MAIN Ctrl+S",
                "BOX n",
                "BOX a",
                "BOX n up",
                "BOX Escape",
                "MAIN a",
                "MAIN a up"
            ],
            "a's first release never came; its second press comes up at MAIN"
        );
    }
}
