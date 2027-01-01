//! A consent form ([`Form::set_consent`]) grants something, so typing meant for another window must
//! not answer it. An armed form ([`Form::set_armed`]) keeps only the wait.
//!
//! Keys and presses count only [`ARM`] after the form gets the keyboard
//! ([`Form::consent_focused`]). The click that gave it the keyboard counts at once when the form
//! has been up for [`ARM`] ([`Arm::clicked_in`]), but on a consent form only if
//! [`Form::set_armed`] ran after [`Form::set_consent`], as on the session end's box. Hosts ask
//! [`Form::consent_key`] and [`Form::consent_press`] before handing either on, and call
//! [`Form::consent_settle`] on a tick while [`Form::arm_waits`]. An armed form that is no consent
//! form draws its fields and default button greyed during the wait, and does not take the first
//! Enter or default-button click after a dropped key ([`Form::take_retype`]).

use std::time::{Duration, Instant};

use super::Form;

/// How long an [`Arm`] holds keys and presses back after its window gets the keyboard.
pub const ARM: Duration = Duration::from_millis(500);

/// The wait of a prompt that takes the keyboard on its own. Hosts of a prompt that is not a
/// [`Form`] hold one directly.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Arm {
    /// When the window last got the keyboard; `None` until it first does.
    since: Option<Instant>,
    /// Keys that went down while the arm was shut: their repeats do not count either.
    held: Vec<u32>,
    /// See [`Arm::take_dropped`]. A host may have used the key all the same.
    dropped: bool,
    /// Whether the prompt draws as ready, set by [`Arm::settle`].
    ready: bool,
    /// See [`Form::take_retype`].
    retype: bool,
    /// None for [`Arm::default`].
    built: Option<Instant>,
    /// See [`Arm::clicked_in`].
    clicked: bool,
    /// Whether the wait was over when the window last lost the keyboard.
    passed: bool,
}

impl Arm {
    /// An arm built at `now` that takes the click which gives its window the keyboard, once up for
    /// [`ARM`]. A prompt in which a program asks to be granted something has [`Arm::default`].
    pub fn prompt(now: Instant) -> Arm {
        Arm { built: Some(now), ..Arm::default() }
    }

    fn open(&self, now: Instant) -> bool {
        self.since.is_some_and(|t| now.saturating_duration_since(t) >= ARM)
    }

    /// Starts the wait again. Keys held from before were released somewhere this window never
    /// heard.
    pub fn focused(&mut self, now: Instant) {
        self.since = Some(now);
        self.held.clear();
        self.ready = false;
        self.clicked = false;
    }

    /// The window lost the keyboard.
    pub fn left(&mut self, now: Instant) {
        self.passed = self.open(now);
    }

    /// The keyboard that just came back was only away to a picker, whose pick comes next: a wait
    /// that was over before stays over.
    pub fn kept(&mut self, now: Instant) {
        if self.passed {
            self.since = now.checked_sub(ARM);
        }
    }

    /// The keyboard came with a click on the window: on an [`Arm::prompt`] up for [`ARM`], that
    /// click and later presses count. Keys still wait.
    pub fn clicked_in(&mut self, now: Instant) {
        self.clicked = self.built.is_some_and(|t| now.saturating_duration_since(t) >= ARM);
    }

    /// True when what the prompt draws changed.
    pub fn settle(&mut self, now: Instant) -> bool {
        let ready = self.open(now);
        std::mem::replace(&mut self.ready, ready) != ready
    }

    pub fn waiting(&self) -> bool {
        !self.ready
    }

    /// Whether a key came in the wait since this was last asked.
    pub fn take_dropped(&mut self) -> bool {
        std::mem::take(&mut self.dropped)
    }

    /// Whether a press that would answer the prompt (by key `id`, or the pointer) only has it ask
    /// again, as a key came in the wait. The wait starts anew, so typing on answers nothing either.
    pub fn asks_again(&mut self, id: Option<u32>, now: Instant) -> bool {
        let again = self.take_dropped();
        if again {
            self.focused(now);
            self.held.extend(id);
        }
        again
    }

    /// For a paste, a drop or a menu the host opens on its own.
    pub fn is_open(&self, now: Instant) -> bool {
        self.open(now)
    }

    /// Whether key `id` (a keysym or keycode) may reach the prompt. One first down while the arm
    /// was shut stays refused until [`Arm::key_up`]. Id 0 is an input method's commit, which never
    /// comes up, so it is never held.
    pub fn key(&mut self, id: u32, now: Instant) -> bool {
        self.take(id, now, true)
    }

    /// [`Arm::key`] for a key that types nothing, as a modifier, and so does not count as dropped.
    pub fn modifier(&mut self, id: u32, now: Instant) -> bool {
        self.take(id, now, false)
    }

    fn take(&mut self, id: u32, now: Instant, typed: bool) -> bool {
        if self.held.contains(&id) {
            return false;
        }
        if self.open(now) {
            return true;
        }
        if id != 0 {
            self.held.push(id);
        }
        self.dropped |= typed;
        false
    }

    pub fn key_up(&mut self, id: u32) {
        self.held.retain(|&k| k != id);
    }

    /// Whether a pointer press at `now` may reach the prompt.
    pub fn press(&self, now: Instant) -> bool {
        self.clicked || self.open(now)
    }
}

impl Form {
    /// Only a click or an Alt access key grants: Enter presses the default (refusing) button
    /// wherever the focus is, and Space, arrows and bare letters press or change nothing else. The
    /// click that gives the form the keyboard waits like any press.
    pub fn set_consent(&mut self) {
        self.consent = true;
        self.arm = Some(Arm::default());
    }

    /// `items` are all that the form's window asks: a reader says them as it opens, in this order.
    /// The app id stands before each text that the asking program may have written whole.
    pub fn set_question(&mut self, items: &[&'static str]) {
        self.question = items.to_vec();
    }

    /// See [`Arm::prompt`].
    pub fn set_armed(&mut self) {
        self.arm = Some(Arm::prompt(Instant::now()));
    }

    /// For a host that gates input of its own (a menu, a paste).
    pub fn arm_mut(&mut self) -> Option<&mut Arm> {
        self.arm.as_mut()
    }

    /// Whether the form still draws its wait. A consent form never does: its refusing default stays
    /// drawn ready.
    pub fn arm_waits(&self) -> bool {
        !self.consent && self.arm.as_ref().is_some_and(Arm::waiting)
    }

    /// True when the form draws differently.
    pub fn consent_settle(&mut self, now: Instant) -> bool {
        self.arm.as_mut().is_some_and(|a| a.settle(now))
    }

    /// Whether the last Enter came after dropped keys, which may be missing from the field it went
    /// to. Asking clears it.
    pub fn take_retype(&mut self) -> bool {
        self.arm.as_mut().is_some_and(|a| std::mem::take(&mut a.retype))
    }

    /// Notes an Enter or default-button click after dropped keys for [`Form::take_retype`].
    pub(super) fn retype_submit(&mut self) -> bool {
        let Some(a) = self.arm.as_mut().filter(|_| !self.consent) else {
            return false;
        };
        a.retype = a.take_dropped();
        a.retype
    }

    pub fn is_consent(&self) -> bool {
        self.consent
    }

    pub fn consent_focused(&mut self, now: Instant) {
        if let Some(a) = &mut self.arm {
            a.focused(now);
        }
    }

    /// [`Arm::key`]; always true on a form that is not armed.
    pub fn consent_key(&mut self, id: u32, now: Instant) -> bool {
        self.arm.as_mut().is_none_or(|a| a.key(id, now))
    }

    pub fn consent_key_up(&mut self, id: u32) {
        if let Some(a) = &mut self.arm {
            a.key_up(id);
        }
    }

    /// [`Arm::press`]; always true on a form that is not armed.
    pub fn consent_press(&self, now: Instant) -> bool {
        self.arm.as_ref().is_none_or(|a| a.press(now))
    }
}
