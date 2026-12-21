//! Menu popups: layout, drawing and open-chain behaviour for context menus, submenus, tray menus and
//! the root Start menu. The host draws the returned canvas and feeds `hit` / `step_selection` / `enter_row`.

use crate::raster::Canvas;
use crate::text::split_mnemonic;
use crate::theme::Theme;

mod access;
mod draw;
mod keys;
mod layout;
mod popup;
mod shadow;

pub use access::{access_menu, access_row, access_row_rename};
pub use draw::{draw_drop_mark, draw_menu, draw_menu_at, draw_row_rename};
pub use keys::{KeyAct, MenuKey, key_act, key_act_in, row_has_submenu};
pub use layout::{
    ARROW_RIGHT_INSET, BULLET_X, CHECK_X, ContextBitmaps, MenuLayout, MenuScroll, MenuStyle,
    RowDrop, ScrollArrow, place_popup, place_submenu, place_submenu_beside, place_submenu_inset,
    relist,
};
pub use popup::{
    Level, MenuAction, MenuCtx, MenuTree, PopupMenu, SCROLL_REPEAT, cascade_leads, submenu_anchor,
};
pub use shadow::{draw_menu_shadow, draw_shadow, draw_shadow_above, level_shadow, shadow_reach};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuItem {
    Entry {
        label: String,
        icon: Option<Canvas>,
        /// Drawn in `gray_text` and never hovered when false (tray menus).
        enabled: bool,
        checked: bool,
        /// A check row, published as a check item with its state while unchecked too; set by
        /// [`MenuItem::checked`].
        toggle: bool,
        radio: bool,
        submenu: bool,
        mnemonic: Option<usize>,
        shortcut: Option<String>,
        /// Drawn dimmed after the label, and cut first, from its start, when the row is narrow (a
        /// recent file's folder); read as the row's description.
        detail: Option<String>,
        /// Bold label: the menu's default row (the window menu's Close or
        /// Maximize, whichever a double-click would do), or a row in a state `note` names.
        bold: bool,
        /// `detail` is read to a screen reader as the row's description and never drawn ("Wants
        /// attention"); set by [`MenuItem::note`].
        detail_unseen: bool,
        /// Caption-button glyph in the gutter, drawn in the text color so it
        /// inverts with the highlight; used instead of an icon.
        glyph: Option<MenuGlyph>,
        /// Runs only from Enter or a click; its access key selects it (a row that cannot be
        /// undone).
        enter_only: bool,
        /// Takes no access key, not even its first letter.
        keyless: bool,
        /// Asks for an administrator: the shield takes the icon column, in place of an icon or a
        /// Classic check mark, and is read as the row's description. Set by [`MenuItem::shield`].
        shield: bool,
    },
    Separator,
    /// A section's title over its rows, with a rule to the menu's edge; never lit or picked.
    Heading(String),
}

pub use crate::art::glyph::Glyph as MenuGlyph;

impl MenuItem {
    pub fn entry(label: impl Into<String>) -> MenuItem {
        MenuItem::Entry {
            label: label.into(),
            icon: None,
            enabled: true,
            checked: false,
            toggle: false,
            radio: false,
            submenu: false,
            mnemonic: None,
            shortcut: None,
            detail: None,
            bold: false,
            detail_unseen: false,
            glyph: None,
            enter_only: false,
            keyless: false,
            shield: false,
        }
    }

    pub fn heading(title: impl Into<String>) -> MenuItem {
        MenuItem::Heading(title.into())
    }

    pub fn item(label: &str) -> MenuItem {
        let (label, mnemonic) = split_mnemonic(label);
        MenuItem::entry(label).mnemonic(mnemonic)
    }

    pub fn icon(mut self, icon: Option<Canvas>) -> MenuItem {
        if let MenuItem::Entry { icon: i, .. } = &mut self {
            *i = icon;
        }
        self
    }
    pub fn enabled(mut self, on: bool) -> MenuItem {
        if let MenuItem::Entry { enabled, .. } = &mut self {
            *enabled = on;
        }
        self
    }
    /// Makes the row a check row, ticked when `on`.
    pub fn checked(mut self, on: bool) -> MenuItem {
        self.set_checked(on);
        self
    }
    pub fn set_checked(&mut self, on: bool) {
        if let MenuItem::Entry {
            checked, toggle, ..
        } = self
        {
            (*checked, *toggle) = (on, true);
        }
    }
    pub fn radio(mut self, on: bool) -> MenuItem {
        if let MenuItem::Entry { radio, .. } = &mut self {
            *radio = on;
        }
        self
    }
    pub fn submenu(mut self, on: bool) -> MenuItem {
        if let MenuItem::Entry { submenu, .. } = &mut self {
            *submenu = on;
        }
        self
    }
    pub fn mnemonic(mut self, at: Option<usize>) -> MenuItem {
        if let MenuItem::Entry { mnemonic, .. } = &mut self {
            *mnemonic = at;
        }
        self
    }
    pub fn shortcut(mut self, text: Option<String>) -> MenuItem {
        if let MenuItem::Entry { shortcut, .. } = &mut self {
            *shortcut = text;
        }
        self
    }
    pub fn detail(mut self, text: Option<String>) -> MenuItem {
        if let MenuItem::Entry {
            detail,
            detail_unseen,
            ..
        } = &mut self
        {
            *detail_unseen = false;
            *detail = text;
        }
        self
    }
    pub fn enter_only(mut self, on: bool) -> MenuItem {
        if let MenuItem::Entry { enter_only, .. } = &mut self {
            *enter_only = on;
        }
        self
    }
    pub fn keyless(mut self, on: bool) -> MenuItem {
        if let MenuItem::Entry { keyless, .. } = &mut self {
            *keyless = on;
        }
        self
    }
    pub fn shield(mut self, on: bool) -> MenuItem {
        if let MenuItem::Entry { shield, .. } = &mut self {
            *shield = on;
        }
        self
    }
    pub fn bold(mut self, on: bool) -> MenuItem {
        if let MenuItem::Entry { bold, .. } = &mut self {
            *bold = on;
        }
        self
    }
    /// A detail read to a screen reader only.
    pub fn note(mut self, text: Option<String>) -> MenuItem {
        if let MenuItem::Entry {
            detail,
            detail_unseen,
            ..
        } = &mut self
        {
            *detail_unseen = text.is_some();
            *detail = text;
        }
        self
    }
    pub fn glyph(mut self, g: Option<MenuGlyph>) -> MenuItem {
        if let MenuItem::Entry { glyph, .. } = &mut self {
            *glyph = g;
        }
        self
    }

    pub fn access_key(&self) -> Option<char> {
        let MenuItem::Entry {
            label,
            enabled: true,
            mnemonic,
            keyless: false,
            ..
        } = self
        else {
            return None;
        };
        let ch = match mnemonic {
            Some(i) => label.chars().nth(*i),
            None => label.chars().find(|c| c.is_alphanumeric()),
        };
        ch.and_then(|c| c.to_lowercase().next())
    }

    /// An enabled entry: a row a key or a click can pick.
    pub fn selectable(&self) -> bool {
        matches!(self, MenuItem::Entry { enabled: true, .. })
    }
}

/// `label` with `{user}` replaced by `user`, so a config row can read
/// "Log Off {user}...".
pub fn expand_label(label: &str, user: &str) -> String {
    label.replace("{user}", user)
}

/// Which rows the arrow keys stop on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyStops {
    /// Enabled entries only: greyed rows are passed over.
    Enabled,
    /// Every entry, greyed ones too, as the pointer lights them; Enter on a greyed row does nothing.
    Entries,
}

impl KeyStops {
    /// A look with its own menus (Glass) stops on greyed rows; Classic and Blue pass over them.
    pub fn of(theme: &Theme) -> KeyStops {
        if theme.look.style().is_some_and(|st| st.menu.is_some()) {
            KeyStops::Entries
        } else {
            KeyStops::Enabled
        }
    }

    /// Whether the arrow keys stop on `item`.
    pub fn stops_on(self, item: &MenuItem) -> bool {
        match self {
            KeyStops::Enabled => item.selectable(),
            KeyStops::Entries => matches!(item, MenuItem::Entry { .. }),
        }
    }
}

pub fn step_selection(
    items: &[MenuItem],
    current: Option<usize>,
    step: i32,
    stops: KeyStops,
) -> Option<usize> {
    let n = items.len() as i32;
    if n == 0 {
        return None;
    }
    let start = match current {
        Some(i) => i as i32,
        None if step > 0 => -1,
        None => n,
    };
    (1..=n)
        .map(|k| (start + k * step).rem_euclid(n) as usize)
        .find(|&i| stops.stops_on(&items[i]))
}

pub fn default_row(items: &[MenuItem]) -> Option<usize> {
    items.iter().position(|it| {
        matches!(
            it,
            MenuItem::Entry {
                bold: true,
                enabled: true,
                ..
            }
        )
    })
}

pub fn enter_row(items: &[MenuItem], current: Option<usize>) -> Option<usize> {
    current.or_else(|| default_row(items))
}

pub fn rows_for_key(items: &[MenuItem], key: char) -> impl Iterator<Item = usize> + '_ {
    let key = key.to_lowercase().next().unwrap_or(key);
    items
        .iter()
        .enumerate()
        .filter(move |(_, it)| it.access_key() == Some(key))
        .map(|(i, _)| i)
}

#[cfg(test)]
mod tests;
