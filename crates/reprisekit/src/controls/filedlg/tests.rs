use super::*;
use crate::classic::widgets::{self, BarHit};
use crate::controls::hosted::{Anchor, Hosted, Spot};
use crate::controls::shellview::Field;
use crate::look::{Paint, classic_paint};
use crate::pointer::{Click, Shape, WHEEL_ROWS};
use crate::text::TextRenderer;
use crate::textedit::EditKey;
use crate::theme::{ColorScheme, Theme};
use std::rc::Rc;

mod context_menu;
mod drops;
mod extras;
mod file_names;
mod filters;
mod folder_mode;
mod keyboard;
mod marquee;
mod navigation;
mod open_lists;
mod places;
mod scrollbars;
mod shell_chrome;
mod shortcuts;
mod sizing;
mod views;

const R: Rect = Rect::new(0, 0, CLIENT.0, CLIENT.1);

fn text() -> TextRenderer {
    TextRenderer::load(&crate::theme::FontConfig::default())
}

fn drop_line(d: &mut FileDlg, t: &TextRenderer, px: u32, line: &str) -> bool {
    match d.land_drop(t, px, R) {
        Some(NameLanding::Name(at)) => {
            d.drop_text_at(at, &crate::textedit::DropLine::Text(line.into()))
        }
        _ => false,
    }
}

fn sample() -> FileDlg {
    FileDlg::new(
        Fields {
            title: "Open".into(),
            accept_label: "Open".into(),
            filters: vec!["All Files (*.*)".into()],
            mode: DlgMode::Open,
            multiple: false,
        },
        vec![Place { label: "My Computer".into(), icon: None, enabled: true, pinned: false }],
    )
}

fn folder(id: FolderId, parent: Option<FolderId>, entries: Vec<shellview::Entry>) -> Folder {
    Folder {
        id,
        parent,
        crumbs: vec![Crumb { id, label: "Folder".into(), depth: 0, icon: None }],
        entries,
    }
}

fn dir(name: &str) -> shellview::Entry {
    shellview::Entry {
        id: 900,
        name: name.into(),
        is_dir: true,
        kind: "File Folder".into(),
        ..Default::default()
    }
}

fn file(name: &str) -> shellview::Entry {
    shellview::Entry { name: name.into(), kind: "Text Document".into(), ..Default::default() }
}

fn multi(mode: DlgMode, multiple: bool) -> FileDlg {
    let mut d = FileDlg::new(
        Fields {
            title: "Open".into(),
            accept_label: "Open".into(),
            filters: vec!["All Files".into(), "Text".into()],
            mode,
            multiple,
        },
        vec![],
    );
    d.set_listing(folder(1, None, vec![dir("sub"), file("a.txt"), file("b.txt"), file("c.txt")]));
    d
}

const CTRL: Mods = Mods { ctrl: true, shift: false };
const SHIFT: Mods = Mods { ctrl: false, shift: true };

/// The open list or menu, over the dialog drawn at (0, 0) of `c`.
fn draw_popup(d: &mut FileDlg, c: &mut Canvas, text: &Rc<TextRenderer>, theme: &Theme) {
    let p = Popped { dlg: d, text: text.clone(), px: theme.fonts.size_px };
    (0..p.spots().len()).for_each(|level| p.draw_level(level, c, (0, 0), theme, text));
}

/// The history, the farthest folder ahead first, each with the steps to it.
fn walked(d: &FileDlg) -> Vec<(isize, FolderId)> {
    d.history.iter().flat_map(|h| h.around(9)).map(|(n, &id)| (n, id)).collect()
}

fn divider_at(d: &FileDlg, r: Rect) -> (i32, i32) {
    let lay = d.shell_layout(r, &d.drawn.controls.get());
    let f = lay.frame;
    (f.y..f.bottom())
        .flat_map(|y| (f.x..f.right()).map(move |x| (x, y)))
        .find(|&(x, y)| shellview::cell_hit(&d.shell, &lay, x, y) == shellview::Hit::Divider(0))
        .expect("Name's divider")
}

/// A press at `at`, long after any other.
fn press_at(at: (i32, i32)) -> Click {
    Theme::default().metrics.click(at.0, at.1, 0)
}

fn entry_hit(i: usize) -> Option<Hit> {
    Some(Hit::Shell(shellview::Hit::Entry(i)))
}

/// Row `row` of the open menu.
fn menu_hit(row: usize) -> Option<Hit> {
    Some(Hit::Menu { level: 0, row: Some(row) })
}

fn with_extra() -> FileDlg {
    let mut d = multi(DlgMode::Open, false);
    let w = field_w(CLIENT.0);
    let form = form::Form::new(vec![
        form::Item::check("extra-check", FIELD_X, EXTRA_Y, "Open read-only"),
        form::Item::combo("extra-combo", FIELD_X, EXTRA_Y + 20, w, &["UTF-8", "Latin-1"], 2),
    ]);
    d.set_extra(form, EXTRA_H);
    d
}

const EXTRA_H: i32 = 70;

fn names(d: &FileDlg) -> Vec<&str> {
    d.entries().iter().map(|e| e.name.as_str()).collect()
}
