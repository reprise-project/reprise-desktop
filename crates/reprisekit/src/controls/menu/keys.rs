//! What a key does to an open menu, for every host: the compositor's menus and the programs'.

use super::layout::MenuLayout;
use super::{KeyStops, MenuItem, enter_row, rows_for_key, step_selection};
use crate::keycap::latin_twin;
use crate::textedit::keysym;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKey {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    Enter,
    Escape,
    Char(char),
    /// A non-Latin layout's key: a row with its `typed` letter goes before one with its `latin` one.
    Twin {
        typed: char,
        latin: char,
    },
}

impl MenuKey {
    /// The keypad twins count, and Space is Enter.
    pub fn from_keysym(sym: u32, utf8: Option<&str>) -> Option<MenuKey> {
        Some(match sym {
            keysym::UP | keysym::KP_UP => MenuKey::Up,
            keysym::DOWN | keysym::KP_DOWN => MenuKey::Down,
            keysym::LEFT | keysym::KP_LEFT => MenuKey::Left,
            keysym::RIGHT | keysym::KP_RIGHT => MenuKey::Right,
            keysym::HOME | keysym::KP_HOME => MenuKey::Home,
            keysym::END | keysym::KP_END => MenuKey::End,
            keysym::RETURN | keysym::KP_ENTER | keysym::SPACE => MenuKey::Enter,
            keysym::ESCAPE => MenuKey::Escape,
            _ => {
                let typed = utf8.and_then(|s| s.chars().next()).filter(|c| !c.is_control())?;
                match (typed.is_alphanumeric(), latin_twin(sym, typed)) {
                    (true, None) => MenuKey::Char(typed),
                    (true, Some(latin)) => MenuKey::Twin { typed, latin },
                    (false, latin) => MenuKey::Char(latin?),
                }
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyAct {
    Nothing,
    Select(Option<usize>),
    CloseTopmost,
    CloseSubmenu,
    /// The row lights first, as Enter and an access key also run one that is not lit.
    OpenSubmenu(usize),
    Activate(usize),
}

fn is_enter_only(items: &[MenuItem], row: usize) -> bool {
    matches!(items.get(row), Some(MenuItem::Entry { enter_only: true, .. }))
}

pub(super) fn row_has_submenu(items: &[MenuItem], row: usize) -> bool {
    matches!(items.get(row), Some(MenuItem::Entry { submenu: true, enabled: true, .. }))
}

/// Enter opens a submenu, or runs a plain row or the bold default. A letter runs its access key
/// when one row has it (only selects an `enter_only` one), else moves to the next such row.
pub fn key_act(
    items: &[MenuItem],
    current: Option<usize>,
    key: MenuKey,
    stops: KeyStops,
) -> KeyAct {
    let open_or_run = |row: usize| {
        if row_has_submenu(items, row) { KeyAct::OpenSubmenu(row) } else { KeyAct::Activate(row) }
    };
    match key {
        MenuKey::Down => KeyAct::Select(step_selection(items, current, 1, stops)),
        MenuKey::Up => KeyAct::Select(step_selection(items, current, -1, stops)),
        MenuKey::Home => KeyAct::Select(step_selection(items, None, 1, stops)),
        MenuKey::End => KeyAct::Select(step_selection(items, None, -1, stops)),
        MenuKey::Escape => KeyAct::CloseTopmost,
        MenuKey::Left => KeyAct::CloseSubmenu,
        MenuKey::Right => match current.filter(|&r| row_has_submenu(items, r)) {
            Some(row) => KeyAct::OpenSubmenu(row),
            None => KeyAct::Nothing,
        },
        MenuKey::Enter => match (current, enter_row(items, current)) {
            (_, None) => KeyAct::Nothing,
            (Some(row), _) | (None, Some(row)) => open_or_run(row),
        },
        MenuKey::Twin { typed, latin } => {
            match key_act(items, current, MenuKey::Char(typed), stops) {
                KeyAct::Nothing => key_act(items, current, MenuKey::Char(latin), stops),
                act => act,
            }
        }
        MenuKey::Char(ch) => {
            let rows: Vec<usize> = rows_for_key(items, ch).collect();
            match rows.as_slice() {
                [] => KeyAct::Nothing,
                [only] if is_enter_only(items, *only) => KeyAct::Select(Some(*only)),
                [only] => open_or_run(*only),
                many => {
                    let next = many.iter().find(|&&r| Some(r) > current).or(many.first()).copied();
                    KeyAct::Select(next)
                }
            }
        }
    }
}

/// [`key_act`] for a menu laid out as `layout`: Left and Right go across its columns first. In a
/// submenu (`sub`), which the pointer opens with no row lit, Right and Enter light the first.
pub fn key_act_in(
    items: &[MenuItem],
    layout: &MenuLayout,
    current: Option<usize>,
    key: MenuKey,
    stops: KeyStops,
    sub: bool,
) -> KeyAct {
    let beside = |row: usize, column: usize| {
        layout.level_in(row, column, |i| items.get(i).is_some_and(|it| stops.stops_on(it)))
    };
    let row = match (key, current) {
        (MenuKey::Right, Some(row)) if !row_has_submenu(items, row) => {
            beside(row, layout.column_of(row) + 1)
        }
        (MenuKey::Left, Some(row)) => {
            (layout.column_of(row).checked_sub(1)).and_then(|column| beside(row, column))
        }
        (MenuKey::Right, None) if sub => step_selection(items, None, 1, stops),
        (MenuKey::Enter, None) if sub && enter_row(items, None).is_none() => {
            step_selection(items, None, 1, stops)
        }
        _ => None,
    };
    match row {
        Some(row) => KeyAct::Select(Some(row)),
        None => key_act(items, current, key, stops),
    }
}

#[cfg(test)]
mod tests;
