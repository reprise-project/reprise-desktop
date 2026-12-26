//! What changed on the screen and what it showed before. No clock: the host times each change.

use super::{Logon, Part, Screen};
use crate::interface::Interface;
use crate::textedit::{EditKey, TextEdit};

/// Set by the host from `[effects] logon_animation`, and off for a screen seen from another
/// computer; Classic never moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Moves {
    Full,
    #[default]
    Off,
}

/// `Pick` and `Back` name the picture frame that moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// From the tiles to one user.
    Pick(Part),
    /// From one user to the tiles.
    Back(Part),
    /// The greeter starts or its seat comes back, or the lock engages.
    Enter,
    Busy,
    /// The busy text changed.
    Status,
    Fail,
    Ask,
    MessageOk,
    Admin,
    /// A check in progress ended without an answer.
    Idle,
}

/// The screen when a change began, without its typed text: a secret field holds as many stand-ins
/// as it had characters, an echoed answer none.
#[derive(Clone, Debug, PartialEq)]
pub struct Was(Box<Logon>);

const STAND_IN: char = '*';

impl Was {
    pub fn of(m: &Logon) -> Was {
        let mut was = m.clone();
        was.motion = None;
        let len = m.password.text().chars().count();
        was.password = TextEdit::secret();
        if m.password.is_secret() && len > 0 {
            let filler: String = std::iter::repeat_n(STAND_IN, len).collect();
            was.password.key(EditKey::Insert(filler));
        }
        Was(Box::new(was))
    }

    pub fn model(&self) -> &Logon {
        &self.0
    }
}

/// A change the host has not taken yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Motion {
    pub change: Change,
    pub was: Was,
}

/// Ms from the change's start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub from: u32,
    pub len: u32,
}

impl Window {
    pub const fn new(from: u32, len: u32) -> Window {
        Window { from, len }
    }

    pub fn end(self) -> u32 {
        self.from + self.len
    }

    /// Progress 0 to 1, `at` ms into the change.
    pub fn at(self, at: u32) -> f32 {
        match self.len {
            0 if at >= self.from => 1.0,
            0 => 0.0,
            len => (at.saturating_sub(self.from) as f32 / len as f32).min(1.0),
        }
    }
}

/// A part of the new screen. `columns` are device px, all of them when None; `rise` is how far
/// below its place it starts, device px.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slice {
    pub columns: Option<(i32, i32)>,
    pub window: Window,
    pub rise: i32,
}

/// `out` fades the old screen out (None: the chrome alone is under the new one); `carried` is the
/// picture frame that flies and its ms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub out: Option<Window>,
    pub into: Vec<Slice>,
    pub carried: Option<(Part, u32)>,
}

impl Plan {
    pub fn ms(&self) -> u32 {
        let into = self.into.iter().map(|s| s.window.end());
        let rest = [self.out.map(Window::end), self.carried.map(|c| c.1)];
        into.chain(rest.into_iter().flatten()).max().unwrap_or(0)
    }
}

impl Logon {
    /// Call before the screen changes. A change the host has not taken yet keeps the screen it
    /// began from.
    pub(super) fn note(&mut self, change: Change) {
        if self.moves == Moves::Off || self.interface == Interface::Classic {
            return;
        }
        match &mut self.motion {
            Some(m) => m.change = change,
            None => {
                let was = Was::of(self);
                self.motion = Some(Motion { change, was });
            }
        }
    }

    /// The change that [`Logon::open`] to `to` makes.
    pub(super) fn opening(&self, to: Screen) -> Option<Change> {
        let frame = |s: Screen| match s {
            Screen::Tile(i) => Some(Part::Tile(i)),
            Screen::Typed => Some(Part::OtherUser),
            _ => None,
        };
        match (self.screen, to) {
            (from, to) if from == to => None,
            (Screen::Message, _) => Some(Change::MessageOk),
            (Screen::Tiles, to) => frame(to).map(Change::Pick),
            (from, Screen::Tiles) => frame(from).map(Change::Back),
            _ => Some(Change::Admin),
        }
    }

    pub fn enter(&mut self) {
        self.note(Change::Enter);
    }

    pub fn sent(&mut self) {
        self.note(Change::Busy);
        self.wipe_password();
        self.busy = true;
        self.told = false;
        self.starting = false;
    }

    /// The password was right; the busy text welcomes.
    pub fn starting(&mut self) {
        self.note(Change::Status);
        self.wipe_password();
        self.starting = true;
        self.busy = true;
        self.told = false;
    }

    pub fn take_motion(&mut self) -> Option<Motion> {
        self.motion.take()
    }
}

#[cfg(test)]
mod tests;
