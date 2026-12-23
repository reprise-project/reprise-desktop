//! A consent form ([`Form::set_consent`]): a prompt that grants something, so typing meant for
//! another window must not answer it. An armed form ([`Form::set_armed`]) keeps only the wait.
//! The host reports focus, keys and presses with the time.
//!
//! An armed form's keys and presses count only [`ARM`] after it gets the keyboard
//! ([`Form::consent_focused`]), except the click that gave it the keyboard once the form has been
//! up for [`ARM`] ([`Arm::clicked_in`]); a consent form holds that click back too, unless it is armed after
//! [`Form::set_consent`], as the session end's box is. Keys keep their meaning: hosts ask
//! [`Form::consent_key`] and [`Form::consent_press`] before handing either on, and
//! [`Form::consent_settle`] on a tick while [`Form::arm_waits`]. Unless it is a consent form,
//! its edit fields and default button draw greyed during the wait, and the first Enter or
//! default-button click after a dropped key is not taken: [`Form::take_retype`] tells the host
//! to clear the field and say why.

use std::time::{Duration, Instant};

use super::Form;

/// How long an [`Arm`] holds keys and presses back after its window gets the keyboard.
pub const ARM: Duration = Duration::from_millis(500);

/// The wait of a prompt that takes the keyboard on its own: keys and presses count only [`ARM`]
/// after its window gets it. Hosts of a prompt that is not a [`Form`] hold one directly.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Arm {
    /// When the window last got the keyboard; `None` until it first does.
    since: Option<Instant>,
    /// The host's ids of keys that went down while the arm was shut: their repeats count no
    /// more than their press did, until they come up.
    held: Vec<u32>,
    /// A key went down while the arm was shut ([`Arm::take_dropped`]).
    dropped: bool,
    /// Whether the prompt draws as ready, as [`Arm::settle`] last found the arm.
    ready: bool,
    /// An Enter came after dropped keys ([`Form::take_retype`]).
    retype: bool,
    /// When a [`Arm::prompt`] was built. The click that gives its window the keyboard counts
    /// once it has been up for [`ARM`]; a consent prompt's (`None`) never does.
    built: Option<Instant>,
    /// The window's last keyboard came with a click on it, so presses count from then on.
    clicked: bool,
}

impl Arm {
    /// The arm of a prompt that does not grant anything, built at `now`: once it has been up for
    /// [`ARM`], the click that gives its window the keyboard counts, since it was aimed at the
    /// prompt. [`Arm::default`] is a consent prompt's.
    pub fn prompt(now: Instant) -> Arm {
        Arm {
            built: Some(now),
            ..Arm::default()
        }
    }

    fn open(&self, now: Instant) -> bool {
        self.since
            .is_some_and(|t| now.saturating_duration_since(t) >= ARM)
    }

    /// The window got the keyboard at `now`: the wait starts again. Keys held from before
    /// were released somewhere this window never heard.
    pub fn focused(&mut self, now: Instant) {
        self.since = Some(now);
        self.held.clear();
        self.ready = false;
        self.clicked = false;
    }

    /// The window's last [`Arm::focused`] came with a click on it at `now`: on a [`Arm::prompt`]
    /// up for [`ARM`], that click and later presses count. Keys still wait.
    pub fn clicked_in(&mut self, now: Instant) {
        self.clicked = self
            .built
            .is_some_and(|t| now.saturating_duration_since(t) >= ARM);
    }

    /// Note whether the wait has passed at `now`; true when that changed what the prompt draws.
    pub fn settle(&mut self, now: Instant) -> bool {
        let ready = self.open(now);
        std::mem::replace(&mut self.ready, ready) != ready
    }

    /// Whether the prompt draws as still waiting ([`Arm::settle`]).
    pub fn waiting(&self) -> bool {
        !self.ready
    }

    /// Whether a key was dropped while the arm was shut since this was last asked.
    pub fn take_dropped(&mut self) -> bool {
        std::mem::take(&mut self.dropped)
    }

    /// Whether input reaching the prompt at `now` counts: a paste, a drop or a menu the host
    /// opens on its own.
    pub fn is_open(&self, now: Instant) -> bool {
        self.open(now)
    }

    /// Whether key `id` (a host's keysym or keycode), down at `now`, may reach the prompt. A key
    /// first down while the arm was shut stays refused, repeats included, until [`Arm::key_up`].
    /// Id 0 is an input method's commit, which never comes up, so it is never held.
    pub fn key(&mut self, id: u32, now: Instant) -> bool {
        self.take(id, now, true)
    }

    /// [`Arm::key`] for a modifier, which types nothing: refused, it leaves no mark for
    /// [`Arm::take_dropped`].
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
    /// Make this a consent form: an access key needs Alt (a bare letter presses nothing), Enter
    /// presses the default (refusing) button wherever the focus is, Space presses no other
    /// button, arrows don't move between buttons, and neither changes a check box or radio, so
    /// only a click or an Alt access key grants. It is armed too, and the click that gives it
    /// the keyboard waits like any press ([`Arm::default`]).
    pub fn set_consent(&mut self) {
        self.consent = true;
        self.arm = Some(Arm::default());
    }

    /// Arm this form; see the module header and [`Arm::prompt`].
    pub fn set_armed(&mut self) {
        self.arm = Some(Arm::prompt(Instant::now()));
    }

    /// The form's arm, for a host that gates input of its own (a menu, a paste) on it.
    pub fn arm_mut(&mut self) -> Option<&mut Arm> {
        self.arm.as_mut()
    }

    /// Whether an armed form still draws its wait ([`Arm::waiting`]). A consent form never
    /// does: its refusing default stays drawn ready.
    pub fn arm_waits(&self) -> bool {
        !self.consent && self.arm.as_ref().is_some_and(Arm::waiting)
    }

    /// [`Arm::settle`] on an armed form; true when it draws differently.
    pub fn consent_settle(&mut self, now: Instant) -> bool {
        self.arm.as_mut().is_some_and(|a| a.settle(now))
    }

    /// Whether the last Enter came after keys the arm dropped, which may be missing from the
    /// field it went to; asking clears it.
    pub fn take_retype(&mut self) -> bool {
        self.arm
            .as_mut()
            .is_some_and(|a| std::mem::take(&mut a.retype))
    }

    /// Enter or a click on the default button of an armed form after dropped keys: noted for
    /// [`Form::take_retype`].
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

    /// The window got the keyboard at `now`: an armed form starts its [`ARM`] wait again.
    pub fn consent_focused(&mut self, now: Instant) {
        if let Some(a) = &mut self.arm {
            a.focused(now);
        }
    }

    /// Whether key `id`, down at `now`, may reach [`Form::key`] ([`Arm::key`]). Always true on a
    /// form that is not armed.
    pub fn consent_key(&mut self, id: u32, now: Instant) -> bool {
        self.arm.as_mut().is_none_or(|a| a.key(id, now))
    }

    pub fn consent_key_up(&mut self, id: u32) {
        if let Some(a) = &mut self.arm {
            a.key_up(id);
        }
    }

    /// Whether a paste or a drop at `now` may land in the form ([`Arm::is_open`]). Always true on
    /// a form that is not armed.
    pub fn arm_open(&self, now: Instant) -> bool {
        self.arm.as_ref().is_none_or(|a| a.is_open(now))
    }

    /// Whether a pointer press at `now` may reach [`Form::click`]. Always true on a form that is
    /// not armed.
    pub fn consent_press(&self, now: Instant) -> bool {
        self.arm.as_ref().is_none_or(|a| a.press(now))
    }
}
