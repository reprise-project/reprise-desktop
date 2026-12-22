//! The Rename dialog for several items: find and replace or a numbered base name, the
//! extensions kept or not, and a preview of every old and new name. The host plans the names
//! from [`fields`] and hands the rows back through [`set_preview`].

use crate::classic::widgets::{BUTTON_H, BUTTON_W};
use crate::controls::form::{Control, Form, Item};
use crate::controls::listbox::ListBox;
use crate::raster::Rect;

pub const REPLACE: &str = "replace";
pub const FIND: &str = "find";
pub const WITH: &str = "with";
pub const IGNORE_CASE: &str = "ignorecase";
pub const NUMBER: &str = "number";
pub const BASE: &str = "base";
pub const KEEP_EXT: &str = "keepext";
pub const PREVIEW: &str = "preview";
pub const STATUS: &str = "status";
pub const OK: &str = "ok";
pub const CANCEL: &str = "cancel";

pub const CLIENT: (i32, i32) = (360, 354);

const MARGIN: i32 = 11;
const INDENT: i32 = 29;
const FIELD_X: i32 = 108;
const FIELD_W: i32 = CLIENT.0 - MARGIN - FIELD_X;
const EDIT_H: i32 = 20;
const LIST_Y: i32 = 192;
const LIST_H: i32 = 108;
const STATUS_Y: i32 = 304;
const BUTTONS_Y: i32 = 320;
const BUTTON_GAP: i32 = 6;

const ARROW: &str = "  \u{2192}  ";

/// What the dialog's controls hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fields {
    pub number: bool,
    pub find: String,
    pub with: String,
    pub ignore_case: bool,
    pub base: String,
    pub keep_ext: bool,
}

/// One preview line; `problem` says why the new name cannot be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub old: String,
    pub new: String,
    pub problem: Option<String>,
}

fn field(label_id: &'static str, label: &str, id: &'static str, y: i32, text: &str) -> [Item; 2] {
    [
        Item::label_at(label_id, INDENT, y + 3, FIELD_X - INDENT - 4, label),
        Item::edit(id, Rect::new(FIELD_X, y, FIELD_W, EDIT_H), text, true),
    ]
}

/// The dialog as `f` sets it, its preview empty and OK greyed until [`set_preview`].
pub fn form(f: &Fields) -> Form {
    let right = CLIENT.0 - MARGIN;
    let mut items = vec![
        Item::radio(
            REPLACE,
            MARGIN,
            11,
            &tr!("batchrename-replace-text"),
            "scheme",
        )
        .checked(!f.number),
    ];
    items.extend(field("findlabel", "Fi&nd:", FIND, 29, &f.find));
    items.extend(field(
        "withlabel",
        &tr!("batchrename-replace-with"),
        WITH,
        54,
        &f.with,
    ));
    items.push(
        Item::check(IGNORE_CASE, FIELD_X, 80, &tr!("batchrename-ignore-case"))
            .checked(f.ignore_case),
    );
    items.push(
        Item::radio(
            NUMBER,
            MARGIN,
            104,
            &tr!("batchrename-number-the-names"),
            "scheme",
        )
        .checked(f.number),
    );
    items.extend(field(
        "baselabel",
        &tr!("batchrename-base-name"),
        BASE,
        122,
        &f.base,
    ));
    items.push(
        Item::check(KEEP_EXT, MARGIN, 152, &tr!("batchrename-keep-extensions")).checked(f.keep_ext),
    );
    items.push(Item::label_at(
        "previewlabel",
        MARGIN,
        176,
        200,
        &tr!("batchrename-preview"),
    ));
    items.push(Item::new(
        PREVIEW,
        Rect::new(MARGIN, LIST_Y, right - MARGIN, LIST_H),
        Control::ListBox {
            list: ListBox {
                detail_right: true,
                names_mark: Some(ARROW),
                ..ListBox::default()
            },
            icons: Vec::new(),
        },
    ));
    items.push(Item::label_at(STATUS, MARGIN, STATUS_Y, right - MARGIN, ""));
    let cancel_x = right - BUTTON_W;
    let ok_x = cancel_x - BUTTON_GAP - BUTTON_W;
    items.push(Item::button(
        OK,
        Rect::new(ok_x, BUTTONS_Y, BUTTON_W, BUTTON_H),
        "OK",
        false,
        true,
    ));
    items.push(Item::button(
        CANCEL,
        Rect::new(cancel_x, BUTTONS_Y, BUTTON_W, BUTTON_H),
        &tr!("cancel"),
        true,
        false,
    ));
    let mut form = Form::new(items);
    follow(&mut form);
    form
}

pub fn fields(form: &Form) -> Fields {
    Fields {
        number: form.checked(NUMBER) == Some(true),
        find: form.edit_text(FIND).to_string(),
        with: form.edit_text(WITH).to_string(),
        ignore_case: form.checked(IGNORE_CASE) == Some(true),
        base: form.edit_text(BASE).to_string(),
        keep_ext: form.checked(KEEP_EXT) == Some(true),
    }
}

/// Greys the fields of the scheme not picked.
pub fn follow(form: &mut Form) {
    let number = form.checked(NUMBER) == Some(true);
    for id in ["findlabel", FIND, "withlabel", WITH, IGNORE_CASE] {
        form.set_enabled(id, !number);
    }
    for id in ["baselabel", BASE] {
        form.set_enabled(id, number);
    }
}

/// Lists `rows` as `old -> new`, each problem in a column at the right and the first one picked and
/// in view; the line under the list counts the problems. A row with a problem tips its whole names
/// and the problem. OK is live only with `ok`.
pub fn set_preview(form: &mut Form, rows: &[Row], ok: bool) {
    if let Some(Control::ListBox { list, .. }) = form.item_mut(PREVIEW).map(|i| &mut i.control) {
        list.items = rows
            .iter()
            .map(|r| [&r.old, ARROW, &r.new].concat())
            .collect();
        list.tips = (rows.iter().zip(&list.items))
            .map(|(r, names)| match &r.problem {
                Some(problem) => format!("{names}\n{problem}"),
                None => String::new(),
            })
            .collect();
        list.detail = rows
            .iter()
            .map(|r| r.problem.clone().unwrap_or_default())
            .collect();
        list.greyed = rows.iter().map(|r| r.problem.is_some()).collect();
        list.selected = None;
        list.top = list.top.min(rows.len().saturating_sub(1));
    }
    if let Some(first) = rows.iter().position(|r| r.problem.is_some()) {
        form.select_list_row(PREVIEW, first);
    }
    let bad = rows.iter().filter(|r| r.problem.is_some()).count();
    let status = match bad {
        0 => String::new(),
        n => tr!("batchrename-bad-names", count = n as i64),
    };
    form.set_text(STATUS, &status);
    form.set_enabled(OK, ok);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::Interface;
    use crate::interfaces;
    use crate::raster::Canvas;
    use crate::text::TextRenderer;
    use crate::theme::Theme;

    fn sample() -> Fields {
        Fields {
            number: false,
            find: "IMG_".into(),
            with: "Holiday ".into(),
            ignore_case: true,
            base: "Photo".into(),
            keep_ext: true,
        }
    }

    fn rows() -> Vec<Row> {
        vec![
            Row {
                old: "IMG_001.jpg".into(),
                new: "Holiday 001.jpg".into(),
                problem: None,
            },
            Row {
                old: "img_002.jpg".into(),
                new: "Holiday 002.jpg".into(),
                problem: Some("in use".into()),
            },
        ]
    }

    #[test]
    fn the_form_reads_back_what_it_was_built_from() {
        let f = form(&sample());
        assert_eq!(fields(&f), sample());
        let numbered = Fields {
            number: true,
            ..sample()
        };
        assert_eq!(fields(&form(&numbered)), numbered);
    }

    #[test]
    fn the_scheme_not_picked_is_greyed() {
        let enabled = |f: &Form, id: &str| match &f.item(id).expect("the item exists").control {
            Control::Edit { enabled, .. }
            | Control::Check { enabled, .. }
            | Control::Label { enabled, .. } => *enabled,
            other => panic!("{id} is {other:?}"),
        };
        let mut f = form(&sample());
        assert!(enabled(&f, FIND) && enabled(&f, WITH) && enabled(&f, IGNORE_CASE));
        assert!(!enabled(&f, BASE) && !enabled(&f, "baselabel"));
        f.set_check(REPLACE, false);
        f.set_check(NUMBER, true);
        follow(&mut f);
        assert!(!enabled(&f, FIND) && !enabled(&f, "withlabel") && !enabled(&f, IGNORE_CASE));
        assert!(enabled(&f, BASE));
        assert!(enabled(&f, KEEP_EXT), "both schemes keep extensions");
    }

    #[test]
    fn the_preview_lists_rows_flags_problems_and_gates_ok() {
        let mut f = form(&sample());
        let ok = |f: &Form| match &f.item(OK).expect("OK").control {
            Control::Button { enabled, .. } => *enabled,
            _ => unreachable!(),
        };
        assert!(!ok(&f), "OK waits for a preview");
        set_preview(&mut f, &rows(), false);
        let Control::ListBox { list, .. } = &f.item(PREVIEW).expect("the list").control else {
            unreachable!()
        };
        assert_eq!(list.items[0], "IMG_001.jpg  \u{2192}  Holiday 001.jpg");
        assert_eq!(list.detail, ["", "in use"]);
        assert_eq!(list.greyed, [false, true]);
        assert_eq!(list.selected, Some(1), "the first problem is picked out");
        assert!(!ok(&f));
        let Control::Label { text, .. } = &f.item(STATUS).expect("status").control else {
            unreachable!()
        };
        assert_eq!(text, "1 new name cannot be used.");
        set_preview(&mut f, &rows()[..1], true);
        assert!(ok(&f));
    }

    /// Names of one stem differ at their end, so a row too long for the list cuts each name in its
    /// middle and leaves the reason whole beside them; the row's tip has all of it.
    #[test]
    fn a_long_row_keeps_the_end_of_both_names_and_tips_them_whole_with_the_reason() {
        let (old, new) = (
            "Letter to the housing office number 45.txt",
            "Letter to the housing office number 44.txt",
        );
        let mut f = form(&sample());
        let row = Row {
            old: old.into(),
            new: new.into(),
            problem: Some("name in use".into()),
        };
        set_preview(&mut f, &[row], false);
        let Control::ListBox { list, .. } = &f.item(PREVIEW).expect("the list").control else {
            unreachable!()
        };
        assert!(list.detail_right, "the reason has a column of its own");
        assert_eq!(list.tips, [format!("{old}{ARROW}{new}\nname in use")]);
        let text = TextRenderer::load(&Theme::default().fonts);
        let cut = text.ellipsize_names((old, ARROW, new), 240, false, 11);
        let (a, b) = cut.text.split_once(ARROW).expect("the arrow stays");
        assert!(a.starts_with("Let") && a.ends_with("45.txt"), "{a}");
        assert!(b.starts_with("Let") && b.ends_with("44.txt"), "{b}");
        assert!(text.measure(&cut.text, false, 11) <= 240);
        let cut = text.ellipsize_names(("a.txt", ARROW, new), 240, false, 11);
        assert!(
            cut.text.starts_with(&format!("a.txt{ARROW}Letter to the")),
            "{}",
            cut.text
        );
    }

    #[test]
    fn the_first_unusable_name_is_scrolled_into_view_and_no_problem_leaves_the_list_where_it_is() {
        let many = |bad: Option<usize>| -> Vec<Row> {
            (0..57)
                .map(|i| Row {
                    old: format!("{i}.txt"),
                    new: format!("{i}.md"),
                    problem: (bad == Some(i)).then(|| "too long".into()),
                })
                .collect()
        };
        let shown = |f: &Form| {
            let it = f.item(PREVIEW).expect("the list");
            let Control::ListBox { list, .. } = &it.control else {
                unreachable!()
            };
            let cm = Theme::default().controls();
            let visible = crate::controls::listbox::layout(list, it.rect, &cm).visible;
            (list.selected, list.top, list.top..list.top + visible)
        };
        let mut f = form(&sample());
        set_preview(&mut f, &many(None), true);
        assert_eq!((shown(&f).0, shown(&f).1), (None, 0));
        set_preview(&mut f, &many(Some(40)), false);
        let (picked, top, rows) = shown(&f);
        assert_eq!(picked, Some(40));
        assert!(rows.contains(&40), "row 40 is in {rows:?}");
        set_preview(&mut f, &many(None), true);
        assert_eq!((shown(&f).0, shown(&f).1), (None, top));
    }

    #[test]
    fn the_dialog_fits_its_text_under_every_interface() {
        let over = interfaces::form_overflows(|_, _, _| {
            let mut f = form(&sample());
            set_preview(&mut f, &rows(), false);
            vec![("Rename".into(), f)]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    use crate::pins::fnv;

    fn looks() -> Vec<(String, Theme)> {
        let mut out = vec![("Classic".to_string(), Theme::default())];
        out.push((
            "Blue".to_string(),
            interfaces::blue_theme(crate::blue::Variant::ALL[0]),
        ));
        for mode in [crate::glass::Mode::Light, crate::glass::Mode::Dark] {
            let g = crate::glass::Settings {
                mode,
                ..Default::default()
            };
            let t = interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
            out.push((format!("Glass {mode:?}"), t));
        }
        out
    }

    fn drawn(theme: &Theme, f: &Form, s: i32) -> Canvas {
        let theme = theme.scaled(s);
        let text = TextRenderer::load(&theme.fonts);
        let p = theme.paint();
        let mut c = Canvas::new((CLIENT.0 * s) as u32, (CLIENT.1 * s) as u32);
        c.fill_rect(c.bounds(), p.cs.button_face);
        crate::controls::form::draw(&mut c, &text, &p, f, true, theme.fonts.size_px);
        c
    }

    #[test]
    fn rename_dialog_pins_at_scale_1_and_2() {
        crate::pins::fonts();
        let mut replace = form(&sample());
        set_preview(&mut replace, &rows(), false);
        let mut number = form(&Fields {
            number: true,
            ..sample()
        });
        let ok = vec![Row {
            problem: None,
            ..rows()[1].clone()
        }];
        set_preview(&mut number, &ok, true);
        let mut long = form(&sample());
        let clash = |n: u32| Row {
            old: format!("Letter to the housing office number {n}.txt"),
            new: "Letter to the housing office number 44.txt".into(),
            problem: Some("name in use".into()),
        };
        set_preview(&mut long, &[clash(43), clash(45)], false);
        let mut got = Vec::new();
        for (name, theme) in looks() {
            let states = [
                ("replace with a clash", &replace),
                ("number", &number),
                ("long names", &long),
            ];
            for (state, f) in states {
                for s in [1, 2] {
                    got.push((format!("{name} {state} {s}"), fnv(&drawn(&theme, f, s))));
                }
            }
        }
        crate::pins::check("batch_rename", &got);
    }
}
