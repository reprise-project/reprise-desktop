//! The keys that a form, a dialog and the panels of the desktop act on.

use crate::textedit::{EditKey, keysym};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Tab {
        back: bool,
    },
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Space,
    Enter,
    Escape,
    Backspace,
    /// Alt+Left, which presses the round Back button wherever the focus is.
    GoBack,
    Char(char),
    /// Alt+letter. A bare `Char` reaches a focused list, tree or combo first; this never does.
    Access(char),
    Edit(EditKey),
    Drop,
    /// The Menu key or Shift+F10, for a panel; a form's host opens its menus itself.
    Menu,
    /// Ctrl+Enter: a new line in a focused memo (Enter in one whose `enter_breaks` is on), Enter
    /// anywhere else.
    NewLine,
    /// Ctrl+Home, or Ctrl+End when `end`: to a focused memo's first or last character, Home or End
    /// anywhere else.
    DocEdge {
        end: bool,
        select: bool,
    },
}

/// The dialog key a keysym stands for before any editing-key reading; one table for every host.
pub fn special_key(sym: u32, shift: bool, alt: bool) -> Option<Key> {
    Some(match sym {
        keysym::TAB => Key::Tab { back: shift },
        keysym::ISO_LEFT_TAB => Key::Tab { back: true },
        keysym::RETURN | keysym::KP_ENTER => Key::Enter,
        keysym::ESCAPE => Key::Escape,
        keysym::UP | keysym::KP_UP => Key::Up,
        keysym::DOWN | keysym::KP_DOWN if alt => Key::Drop,
        keysym::DOWN | keysym::KP_DOWN => Key::Down,
        keysym::PAGE_UP | keysym::KP_PAGE_UP => Key::PageUp,
        keysym::PAGE_DOWN | keysym::KP_PAGE_DOWN => Key::PageDown,
        keysym::F4 => Key::Drop,
        _ => return None,
    })
}

/// The dialog key an editing key stands for when it is not going into an edit field. Public so that
/// a host's own control beside a form reads keys the same way.
pub fn flat_key(k: &EditKey) -> Option<Key> {
    Some(match k {
        EditKey::Left { .. } => Key::Left,
        EditKey::Right { .. } => Key::Right,
        EditKey::Home { .. } => Key::Home,
        EditKey::End { .. } => Key::End,
        EditKey::Backspace { .. } => Key::Backspace,
        // As Key::Char(' ') Space would be taken for an access key.
        EditKey::Insert(s) if s == " " => Key::Space,
        // One character is an access key or type-ahead; anything longer is a paste.
        EditKey::Insert(s) => {
            let mut chars = s.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => Key::Char(c),
                _ => return None,
            }
        }
        EditKey::Delete { .. }
        | EditKey::SelectAll
        | EditKey::Select { .. }
        | EditKey::Copy
        | EditKey::Cut
        | EditKey::Paste
        | EditKey::Undo
        | EditKey::Redo
        | EditKey::DeleteSurrounding { .. } => return None,
    })
}
