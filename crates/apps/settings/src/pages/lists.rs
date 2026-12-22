//! The Startup, Shortcuts and App Permissions lists.

use super::{COLUMNS, PERMISSION_COLUMNS, SHORTCUT_COLUMNS};
use crate::model::{Label, Settings, Shortcut};
use reprisefs::autostart::Entry;
use reprisekit::controls::form;
use reprisekit::controls::hotkey::Chord;
use reprisekit::controls::listview::{self, Column, IconRows, ListView, Row, Rows};
use reprisekit::look::Paint;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;
use reprisekit::tr;
use std::collections::HashSet;

fn columns(cols: &[(Label, i32)]) -> Vec<Column> {
    cols.iter()
        .map(|(title, w)| Column::new(&title(), *w))
        .collect()
}

/// Drop a selection the refilled rows no longer have and pull `top` back inside them.
fn keep_in_rows<R: Rows>(lv: &mut ListView<R>) {
    if lv.selection.focus.is_some_and(|i| i >= lv.rows.len()) {
        lv.selection.set_only(None);
    }
    lv.top = lv.top.min(lv.rows.len().saturating_sub(1));
}

pub fn new_list() -> ListView<IconRows> {
    ListView {
        columns: columns(&COLUMNS),
        checks: Some(Vec::new()),
        inactive: true,
        ..ListView::default()
    }
}

pub fn fit_list_columns(
    lv: &mut ListView<IconRows>,
    cm: &reprisekit::controls::metrics::ControlMetrics,
    rect: Rect,
) {
    lv.fill_beside_bar(1, rect, cm);
}

/// Refill the Startup list `lv` with `entries`; one with its id in `gone` says that its program is
/// not found, which stays whole when its name is cut.
pub fn fill_list(
    lv: &mut ListView<IconRows>,
    entries: &[Entry],
    gone: &HashSet<String>,
    checks: &[bool],
) {
    let row = |e: &Entry| {
        let (name, kept) = match gone.contains(&e.id) {
            true => {
                let name = tr!("pages-startup-gone", name = e.name.as_str());
                let kept = name.strip_prefix(&e.name).map_or(0, str::len);
                (name, kept)
            }
            false => (e.name.clone(), 0),
        };
        let cells = vec![name, e.exec.clone(), crate::autostart::location(e)];
        (Row { icon: None, cells }, kept)
    };
    (lv.rows.rows, lv.rows.kept) = entries.iter().map(row).unzip();
    lv.checks = Some(checks.to_vec());
    keep_in_rows(lv);
}

pub fn new_shortcut_list() -> ListView<IconRows> {
    ListView {
        columns: columns(&SHORTCUT_COLUMNS),
        inactive: true,
        ..ListView::default()
    }
}

/// Give Action what is left beside the look's scrollbar, so the list that scrolls grows no horizontal bar.
pub fn fit_shortcut_columns(
    lv: &mut ListView<IconRows>,
    cm: &reprisekit::controls::metrics::ControlMetrics,
    rect: Rect,
) {
    lv.fill_beside_bar(1, rect, cm);
}

/// Refill `lv` from `s` in [`crate::model::row`]'s order, keys by [`crate::model::chord_text`]:
/// the desktop's binds by [`crate::model::action_text`], each program shortcut as
/// "Program: description", then each program refused one. A row on a chord in `held`, which
/// the desktop takes first, says what takes it. `name` gives a program's name for its app id.
pub fn fill_shortcuts(
    lv: &mut ListView<IconRows>,
    s: &Settings,
    held: &[Shortcut],
    name: &dyn Fn(&str) -> String,
) {
    let row = |keys: String, what: String| Row {
        icon: None,
        cells: vec![keys, what],
    };
    let taken = |keys: &str, what: String| {
        let by = Chord::parse(keys).and_then(|chord| {
            (held.iter()).find(|h| Chord::parse(&h.keys).is_some_and(|c| c.same(&chord)))
        });
        match by {
            Some(h) => tr!("pages-lists-taken", action = what, by = h.action.as_str()),
            None => what,
        }
    };
    let binds = s.shortcuts.iter().map(|sc| {
        let command = (sc.action == "spawn").then_some(sc.command.as_str());
        let what = crate::model::action_text(&sc.action, command);
        let what = match sc.action == repriseconf::keybind::NONE {
            true => what,
            false => taken(&sc.keys, what),
        };
        row(crate::model::chord_text(&sc.keys), what)
    });
    let programs = s.programs.iter().map(|p| {
        let keys = if p.keys.is_empty() {
            tr!("pages-lists-none")
        } else {
            crate::model::chord_text(&p.keys)
        };
        row(
            keys,
            taken(&p.keys, crate::model::program_text(p, &name(&p.app))),
        )
    });
    let denied = (s.denied.iter()).map(|app| {
        row(
            String::new(),
            tr!("pages-lists-not-allowed", name = name(app)),
        )
    });
    lv.rows = binds.chain(programs).chain(denied).collect();
    keep_in_rows(lv);
}

pub fn new_permission_list() -> ListView<IconRows> {
    ListView {
        columns: columns(&PERMISSION_COLUMNS),
        inactive: true,
        ..ListView::default()
    }
}

pub fn fit_permission_columns(
    lv: &mut ListView<IconRows>,
    cm: &reprisekit::controls::metrics::ControlMetrics,
    rect: Rect,
) {
    lv.fill_beside_bar(0, rect, cm);
}

/// One row per answer: the program's name, the permission and whether it was allowed.
pub fn fill_permissions(lv: &mut ListView<IconRows>, answers: &[(String, String, bool)]) {
    lv.rows = answers
        .iter()
        .map(|(name, what, allow)| Row {
            icon: None,
            cells: vec![
                name.clone(),
                what.clone(),
                if *allow {
                    tr!("pages-lists-allowed")
                } else {
                    tr!("pages-lists-denied")
                },
            ],
        })
        .collect();
    keep_in_rows(lv);
}

/// The permission list while it is read: one row saying so, nothing picked.
pub fn show_permissions_loading(lv: &mut ListView<IconRows>) {
    lv.rows = vec![Row {
        icon: None,
        cells: vec![tr!("pages-lists-loading"), String::new(), String::new()],
    }]
    .into();
    lv.selection.set_only(None);
    lv.top = 0;
}

/// Draw a side list (Startup, Shortcuts, the file types or the Privacy page's App Permissions)
/// over the page the sheet already drew; `rect` is its [`list`](super::list),
/// [`shortcuts`](super::shortcuts) or [`permissions`](super::permissions) where the page sits now.
pub fn draw_list<R: Rows>(
    c: &mut Canvas,
    text: &TextRenderer,
    theme: &Theme,
    lv: &ListView<R>,
    rect: Rect,
    px: u32,
    s: i32,
) {
    listview::draw(
        c,
        text,
        &Paint { s, ..theme.paint() },
        lv,
        &listview::layout(lv, rect, &theme.controls()),
        None,
        px,
    );
}

/// The key the Startup list takes from a press, or `None` when it is not the
/// list's own. An editing key is degraded first: the space bar reaches a host
/// as an insert, and the list is not a form control.
pub fn list_key(key: &form::Key) -> Option<form::Key> {
    let flat = match key {
        form::Key::Edit(e) => form::flat_key(e)?,
        other => other.clone(),
    };
    matches!(
        flat,
        form::Key::Up
            | form::Key::Down
            | form::Key::Home
            | form::Key::End
            | form::Key::PageUp
            | form::Key::PageDown
            | form::Key::Space
    )
    .then_some(flat)
}
