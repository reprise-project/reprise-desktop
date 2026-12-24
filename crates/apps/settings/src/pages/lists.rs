use super::{COLUMNS, PERMISSION_COLUMNS, SHORTCUT_COLUMNS};
use crate::model::{Label, Settings, Shortcut};
use reprisefs::autostart::Entry;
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

/// An entry whose id is in `gone` says that its program is not found.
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

/// The list that scrolls grows no horizontal bar.
pub fn fit_shortcut_columns(
    lv: &mut ListView<IconRows>,
    cm: &reprisekit::controls::metrics::ControlMetrics,
    rect: Rect,
) {
    lv.fill_beside_bar(1, rect, cm);
}

/// In [`crate::model::row`]'s order. A row on a chord in `held`, which the desktop takes first,
/// says what takes it. `name` gives a program's name for its app id.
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

pub fn show_permissions_loading(lv: &mut ListView<IconRows>) {
    lv.rows = vec![Row {
        icon: None,
        cells: vec![tr!("pages-lists-loading"), String::new(), String::new()],
    }]
    .into();
    lv.selection.set_only(None);
    lv.top = 0;
}

/// `rect` is the list's, where the page sits now; the list goes over what the sheet already drew.
pub fn draw_list<R: Rows>(
    c: &mut Canvas,
    text: &TextRenderer,
    theme: &Theme,
    lv: &ListView<R>,
    rect: Rect,
    px: u32,
    s: i32,
) {
    // A cell's tip is offered by the draw.
    if lv.tip.is_none() && !c.reaches(rect.scaled(s)) {
        return;
    }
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
