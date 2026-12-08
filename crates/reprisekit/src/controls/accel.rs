//! Menu accelerators. A program lists its keys and the menu rows they run in one table, which
//! both matches a press and spells each row's shortcut text, so the two cannot drift apart.

use crate::controls::hotkey::{Mods, chord_spelling};
use crate::controls::menu::MenuItem;

/// A key that runs a menu row from anywhere in the window: a keysym (a letter folded to
/// lowercase) and the modifiers held with it, no more and no fewer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Accel {
    pub mods: Mods,
    pub sym: u32,
}

impl Accel {
    pub const fn ctrl(sym: u32) -> Accel {
        Accel {
            mods: Mods {
                logo: false,
                ctrl: true,
                alt: false,
                shift: false,
            },
            sym: lower(sym),
        }
    }

    pub const fn ctrl_shift(sym: u32) -> Accel {
        Accel {
            mods: Mods {
                logo: false,
                ctrl: true,
                alt: false,
                shift: true,
            },
            sym: lower(sym),
        }
    }

    /// Whether a press is this key. Shift and Caps Lock turn a letter's keysym uppercase, so a
    /// letter matches in either case; the modifiers decide.
    pub fn matches(self, held: Mods, sym: u32) -> bool {
        held == self.mods && lower(sym) == self.sym
    }

    /// The English spelling a menu row shows ("Ctrl+Shift+S"); the menu draws it in the user's
    /// language.
    pub fn spelling(self) -> String {
        chord_spelling(self.mods, self.sym)
    }
}

const fn lower(sym: u32) -> u32 {
    match sym {
        0x41..=0x5a => sym | 0x20,
        _ => sym,
    }
}

/// The row the first key in `table` matching a press runs.
pub fn find<R: Copy>(table: &[(Accel, R)], held: Mods, sym: u32) -> Option<R> {
    table
        .iter()
        .find(|(a, _)| a.matches(held, sym))
        .map(|&(_, r)| r)
}

/// A menu row labelled `label` showing the first key in `table` that runs `row`.
pub fn item<R: PartialEq>(label: &str, table: &[(Accel, R)], row: R) -> MenuItem {
    MenuItem::item(label).shortcut(shortcut(table, row))
}

/// The shortcut text `row` shows: the first key in `table` that runs it.
pub fn shortcut<R: PartialEq>(table: &[(Accel, R)], row: R) -> Option<String> {
    table
        .iter()
        .find(|(_, r)| *r == row)
        .map(|(a, _)| a.spelling())
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: u32 = 0x73;
    const TABLE: &[(Accel, u8)] = &[(Accel::ctrl(S), 1), (Accel::ctrl_shift(0x53), 2)];

    fn held(ctrl: bool, shift: bool, alt: bool) -> Mods {
        Mods {
            logo: false,
            ctrl,
            alt,
            shift,
        }
    }

    #[test]
    fn shift_picks_the_shifted_row_and_caps_lock_does_not() {
        assert_eq!(find(TABLE, held(true, false, false), S), Some(1));
        assert_eq!(find(TABLE, held(true, false, false), 0x53), Some(1));
        assert_eq!(find(TABLE, held(true, true, false), 0x53), Some(2));
        assert_eq!(find(TABLE, held(true, false, true), S), None);
        assert_eq!(find(TABLE, held(false, false, false), S), None);
    }

    #[test]
    fn a_row_shows_its_first_key() {
        assert_eq!(shortcut(TABLE, 1).as_deref(), Some("Ctrl+S"));
        assert_eq!(shortcut(TABLE, 2).as_deref(), Some("Ctrl+Shift+S"));
        assert_eq!(shortcut(TABLE, 3), None);
    }
}
