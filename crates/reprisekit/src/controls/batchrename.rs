//! The Rename dialog for several items: find and replace, a text in front of every name, a numbered
//! base name, the date a photo was taken or any file was changed, the extensions kept or not, and a
//! preview of every old and new name. The host plans the names from [`fields`] and hands the rows
//! back through [`set_preview`], or says why there are none yet through [`set_status`].

use crate::classic::widgets::{BUTTON_H, BUTTON_W};
use crate::controls::form::{Control, Form, Item};
use crate::controls::formscroll::FormScroll;
use crate::controls::listbox::ListBox;
use crate::raster::Rect;

pub const REPLACE: &str = "replace";
pub const FIND: &str = "find";
pub const WITH: &str = "with";
pub const IGNORE_CASE: &str = "ignorecase";
/// The scheme that puts [`FRONT_TEXT`] in front of every name.
pub const FRONT: &str = "front";
pub const FRONT_TEXT: &str = "fronttext";
pub const NUMBER: &str = "number";
pub const BASE: &str = "base";
/// Every number as long as the last.
pub const ZEROS: &str = "zeros";
pub const DATE: &str = "date";
/// The scheme that names any file by the date it was changed.
pub const CHANGED: &str = "changed";
pub const KEEP_EXT: &str = "keepext";
pub const PREVIEW: &str = "preview";
pub const STATUS: &str = "status";
/// The lines of notes under the status.
const MORE: [&str; 3] = ["along", "left", "loading"];
pub const OK: &str = "ok";
pub const CANCEL: &str = "cancel";

/// As wide as a preview row of two names by date, `2024-07-15 20.05.00 (12).jpg`, beside its
/// scroll bar and notes.
pub const CLIENT: (i32, i32) = (450, 496);

const MARGIN: i32 = 11;
const INDENT: i32 = 29;
const FIELD_X: i32 = 108;
const FIELD_W: i32 = CLIENT.0 - MARGIN - FIELD_X;
const EDIT_H: i32 = 20;
const FRONT_Y: i32 = 104;
/// The text beside its radio button.
const FRONT_X: i32 = 172;
const NUMBER_Y: i32 = 130;
const DATE_Y: i32 = 198;
const LIST_Y: i32 = DATE_Y + 88;
const LIST_H: i32 = 108;
/// Three rows.
const LIST_LEAST: i32 = 56;
/// What the widest scroll bar takes.
const NARROW_MOST: i32 = 24;
const STATUS_Y: i32 = LIST_Y + LIST_H + 4;
const NOTE_ROW: i32 = 16;
const BUTTONS_Y: i32 = CLIENT.1 - 34;
const BUTTON_GAP: i32 = 6;

const ARROW: &str = "  \u{2192}  ";

/// Where the new names come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
    Replace,
    Front,
    Number,
    /// The date a photo was taken.
    Date,
    /// The date any file was changed.
    Changed,
}

/// What the dialog's controls hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fields {
    pub scheme: Scheme,
    pub find: String,
    pub with: String,
    pub ignore_case: bool,
    pub front: String,
    pub base: String,
    pub zeros: bool,
    pub keep_ext: bool,
}

/// One preview line; `problem` says why the new name cannot be used, `note` what else there is to
/// say of the item, and `undated` that it keeps its old one for want of a date.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub old: String,
    pub new: String,
    pub problem: Option<String>,
    pub note: Option<String>,
    pub undated: bool,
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
        .checked(f.scheme == Scheme::Replace),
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
    let radio = |id, y, label: &str, of| {
        Item::radio(id, MARGIN, y, label, "scheme").checked(f.scheme == of)
    };
    let front = tr!("batchrename-front");
    let front_text = Rect::new(FRONT_X, FRONT_Y - 3, right - FRONT_X, EDIT_H);
    items.extend([
        radio(FRONT, FRONT_Y, &front, Scheme::Front),
        Item::edit(FRONT_TEXT, front_text, &f.front, true)
            .named(crate::text::split_mnemonic(&front).0),
        radio(
            NUMBER,
            NUMBER_Y,
            &tr!("batchrename-number-the-names"),
            Scheme::Number,
        ),
    ]);
    items.extend(field(
        "baselabel",
        &tr!("batchrename-base-name"),
        BASE,
        NUMBER_Y + 18,
        &f.base,
    ));
    let zeros = Item::check(ZEROS, FIELD_X, NUMBER_Y + 44, &tr!("batchrename-zeros"));
    items.push(zeros.checked(f.zeros));
    items.push(radio(
        DATE,
        DATE_Y,
        &tr!("batchrename-date-taken"),
        Scheme::Date,
    ));
    items.push(radio(
        CHANGED,
        DATE_Y + 22,
        &tr!("batchrename-date-modified"),
        Scheme::Changed,
    ));
    items.push(
        Item::check(
            KEEP_EXT,
            MARGIN,
            LIST_Y - 40,
            &tr!("batchrename-keep-extensions"),
        )
        .checked(f.keep_ext),
    );
    items.push(Item::label_at(
        "previewlabel",
        MARGIN,
        LIST_Y - 16,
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
    for (i, id) in (0..).zip(notes()) {
        let y = STATUS_Y + i * NOTE_ROW;
        items.push(Item::label_at(id, MARGIN, y, right - MARGIN, ""));
    }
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

/// Fits the dialog to a client cut short: the preview gives up rows, and past [`LIST_LEAST`] the
/// rest scrolls over the buttons.
pub fn fit() -> FormScroll {
    FormScroll::new(&[OK, CANCEL], lay)
        .inset(0, 0)
        .notes(PREVIEW, &[STATUS, MORE[0], MORE[1], MORE[2]])
}

/// Lays the form out for `room`, its right edge `room`'s as far as a scroll bar takes, and returns
/// the size it has then.
fn lay(form: &mut Form, room: (i32, i32)) -> (i32, i32) {
    let narrow = (CLIENT.0 - room.0).clamp(0, NARROW_MOST);
    let right = CLIENT.0 - MARGIN - narrow;
    for it in &mut form.items {
        let r = &mut it.rect;
        match it.id {
            FIND | WITH | BASE | FRONT_TEXT | PREVIEW => r.width = right - r.x,
            id if notes().any(|note| note == id) => r.width = right - r.x,
            CANCEL => r.x = right - BUTTON_W,
            OK => r.x = right - 2 * BUTTON_W - BUTTON_GAP,
            _ => {}
        }
    }
    let cut = (CLIENT.1 - room.1).clamp(0, LIST_H - LIST_LEAST);
    form.cut_height(PREVIEW, LIST_H, cut);
    (CLIENT.0 - narrow, CLIENT.1 - cut)
}

fn scheme(form: &Form) -> Scheme {
    let picked = |id| form.checked(id) == Some(true);
    let others = [
        (FRONT, Scheme::Front),
        (NUMBER, Scheme::Number),
        (DATE, Scheme::Date),
        (CHANGED, Scheme::Changed),
    ];
    (others.into_iter().find(|(id, _)| picked(id))).map_or(Scheme::Replace, |(_, scheme)| scheme)
}

pub fn fields(form: &Form) -> Fields {
    Fields {
        scheme: scheme(form),
        find: form.edit_text(FIND).to_string(),
        with: form.edit_text(WITH).to_string(),
        ignore_case: form.checked(IGNORE_CASE) == Some(true),
        front: form.edit_text(FRONT_TEXT).to_string(),
        base: form.edit_text(BASE).to_string(),
        zeros: form.checked(ZEROS) == Some(true),
        keep_ext: form.checked(KEEP_EXT) == Some(true),
    }
}

/// Greys the fields the picked scheme does not use. A date always keeps the extension.
pub fn follow(form: &mut Form) {
    let scheme = scheme(form);
    for id in ["findlabel", FIND, "withlabel", WITH, IGNORE_CASE] {
        form.set_enabled(id, scheme == Scheme::Replace);
    }
    form.set_enabled(FRONT_TEXT, scheme == Scheme::Front);
    for id in ["baselabel", BASE, ZEROS] {
        form.set_enabled(id, scheme == Scheme::Number);
    }
    form.set_enabled(KEEP_EXT, !matches!(scheme, Scheme::Date | Scheme::Changed));
}

/// Lists `rows` as `old -> new`, each problem or note in a column at the right and the first problem
/// picked and in view; the line under the list counts the problems, or else the undated rows. A
/// row with either tips its whole names and what the column says. OK is live only with `ok`.
pub fn set_preview(form: &mut Form, rows: &[Row], ok: bool) {
    if let Some(Control::ListBox { list, .. }) = form.item_mut(PREVIEW).map(|i| &mut i.control) {
        list.items = rows
            .iter()
            .map(|r| [&r.old, ARROW, &r.new].concat())
            .collect();
        list.tips = (rows.iter().zip(&list.items))
            .map(|(r, names)| match r.problem.as_ref().or(r.note.as_ref()) {
                Some(why) => format!("{names}\n{why}"),
                None => String::new(),
            })
            .collect();
        list.detail = rows
            .iter()
            .map(|r| r.problem.clone().or(r.note.clone()).unwrap_or_default())
            .collect();
        list.greyed = rows.iter().map(|r| r.problem.is_some()).collect();
        list.selected = None;
        list.top = list.top.min(rows.len().saturating_sub(1));
    }
    if let Some(first) = rows.iter().position(|r| r.problem.is_some()) {
        form.select_list_row(PREVIEW, first);
    }
    let bad = rows.iter().filter(|r| r.problem.is_some()).count();
    let undated = rows.iter().filter(|r| r.undated).count();
    let status = match (bad, undated) {
        (0, 0) => String::new(),
        (0, n) => tr!("batchrename-undated", count = n as i64),
        (n, _) => tr!("batchrename-bad-names", count = n as i64),
    };
    form.set_text(STATUS, &status);
    for id in MORE {
        form.set_text(id, "");
    }
    form.set_enabled(OK, ok);
}

fn notes() -> impl Iterator<Item = &'static str> {
    [STATUS].into_iter().chain(MORE)
}

/// `text` on the first free line under the list, until the next [`set_preview`].
pub fn add_note(form: &mut Form, text: &str) {
    if let Some(id) = notes().find(|id| !says(form, id)) {
        form.set_text(id, text);
    }
}

/// Whether the line `id` under the list says anything.
fn says(form: &Form, id: &str) -> bool {
    let line = form.item(id).map(|i| &i.control);
    matches!(line, Some(Control::Label { text, .. }) if !text.is_empty())
}

/// Counts the files in the preview that go `along` with another, those named after another that keep
/// their names and the downloads that are not finished, each on a line of its own ([`add_note`]).
pub fn set_files(form: &mut Form, along: usize, left: usize, loading: usize) {
    if along > 0 {
        add_note(form, &tr!("sortphotos-go-along", count = along as i64));
    }
    if left > 0 {
        add_note(form, &tr!("batchrename-left", count = left as i64));
    }
    if loading > 0 {
        add_note(form, &tr!("batchrename-loading", count = loading as i64));
    }
}

/// What [`set_status`] says while the photos' dates are read.
pub fn reading() -> String {
    tr!("sortphotos-reading")
}

/// No names to show yet, with `why` under the empty list.
pub fn set_status(form: &mut Form, why: &str) {
    set_preview(form, &[], false);
    form.set_text(STATUS, why);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::listbox;
    use crate::interface::Interface;
    use crate::interfaces;
    use crate::raster::Canvas;
    use crate::text::TextRenderer;
    use crate::theme::Theme;

    fn sample() -> Fields {
        Fields {
            scheme: Scheme::Replace,
            find: "IMG_".into(),
            with: "Holiday ".into(),
            ignore_case: true,
            front: "2024 ".into(),
            base: "Photo".into(),
            zeros: true,
            keep_ext: true,
        }
    }

    fn rows() -> Vec<Row> {
        vec![
            Row {
                old: "IMG_001.jpg".into(),
                new: "Holiday 001.jpg".into(),
                problem: None,
                note: None,
                undated: false,
            },
            Row {
                old: "img_002.jpg".into(),
                new: "Holiday 002.jpg".into(),
                problem: Some("in use".into()),
                note: None,
                undated: false,
            },
        ]
    }

    /// Photos named by date, the second without one.
    fn dated_rows() -> Vec<Row> {
        vec![
            Row {
                old: "IMG_001.jpg".into(),
                new: "2024-07-15 20.05.00.jpg".into(),
                problem: None,
                note: None,
                undated: false,
            },
            Row {
                old: "scan.jpg".into(),
                new: "scan.jpg".into(),
                problem: None,
                note: Some("no date".into()),
                undated: true,
            },
        ]
    }

    #[test]
    fn an_item_that_keeps_its_name_says_why_and_leaves_ok_live() {
        let mut f = form(&sample());
        set_preview(&mut f, &dated_rows(), true);
        let Control::ListBox { list, .. } = &f.item(PREVIEW).expect("the list").control else {
            unreachable!()
        };
        assert_eq!(list.detail, ["", "no date"]);
        assert_eq!((list.selected, &list.greyed[..]), (None, &[false; 2][..]));
        let text = |f: &Form, id| match &f.item(id).expect("a line").control {
            Control::Label { text, .. } => text.clone(),
            _ => unreachable!(),
        };
        assert_eq!(text(&f, STATUS), "1 item has no date and keeps its name.");
        set_files(&mut f, 2, 1, 1);
        let along = "2 files go along with the ones they belong to.";
        let left = "1 file named after another one keeps its name.";
        let loading = "1 download is not finished and keeps its name.";
        assert_eq!(MORE.map(|id| text(&f, id)), [along, left, loading]);
        set_preview(&mut f, &dated_rows()[..1], true);
        assert_eq!(notes().map(|id| text(&f, id)).collect::<String>(), "");
        set_files(&mut f, 0, 1, 0);
        assert_eq!(text(&f, STATUS), left, "the first free line");
        set_status(&mut f, "Reading");
        assert_eq!(text(&f, STATUS), "Reading");
    }

    #[test]
    fn the_form_reads_back_what_it_was_built_from() {
        let f = form(&sample());
        assert_eq!(fields(&f), sample());
        for scheme in [Scheme::Front, Scheme::Number, Scheme::Date, Scheme::Changed] {
            let other = Fields {
                scheme,
                zeros: false,
                ..sample()
            };
            assert_eq!(fields(&form(&other)), other);
        }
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
        assert!(!enabled(&f, FRONT_TEXT) && !enabled(&f, ZEROS));
        f.set_check(REPLACE, false);
        f.set_check(FRONT, true);
        follow(&mut f);
        assert!(!enabled(&f, FIND) && enabled(&f, FRONT_TEXT) && !enabled(&f, ZEROS));
        f.set_check(FRONT, false);
        f.set_check(NUMBER, true);
        follow(&mut f);
        assert!(!enabled(&f, FIND) && !enabled(&f, "withlabel") && !enabled(&f, IGNORE_CASE));
        assert!(enabled(&f, BASE) && enabled(&f, ZEROS) && !enabled(&f, FRONT_TEXT));
        f.set_check(NUMBER, false);
        for date in [DATE, CHANGED] {
            f.set_check(date, true);
            follow(&mut f);
            assert!(!enabled(&f, FIND) && !enabled(&f, BASE));
            assert!(!enabled(&f, KEEP_EXT), "a date always keeps the extension");
            f.set_check(date, false);
        }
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
            note: None,
            undated: false,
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
    fn names_by_date_renamed_again_show_whole_in_every_look() {
        crate::pins::fonts();
        let mut f = form(&sample());
        let name = "2024-07-15 20.05.00 (12).jpg";
        let again = Row {
            old: name.into(),
            new: name.into(),
            problem: None,
            note: None,
            undated: false,
        };
        let mut rows = vec![again; 20];
        rows.extend(dated_rows());
        set_preview(&mut f, &rows, true);
        let item = f.item(PREVIEW).expect("the list");
        let Control::ListBox { list, icons } = &item.control else {
            unreachable!()
        };
        for (look, theme) in looks() {
            let text = TextRenderer::load(&theme.fonts);
            let lay = listbox::layout(list, item.rect, &theme.controls());
            let cut = listbox::cut_rows(&text, list, &lay, icons, 1, theme.fonts.size_px);
            assert!(cut.is_empty(), "{look}: {cut:?}");
        }
    }

    #[test]
    fn the_first_unusable_name_is_scrolled_into_view_and_no_problem_leaves_the_list_where_it_is() {
        let many = |bad: Option<usize>| -> Vec<Row> {
            (0..57)
                .map(|i| Row {
                    old: format!("{i}.txt"),
                    new: format!("{i}.md"),
                    problem: (bad == Some(i)).then(|| "too long".into()),
                    note: None,
                    undated: false,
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
    fn a_client_cut_short_takes_rows_of_the_preview_and_then_scrolls_over_the_buttons() {
        let theme = Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        let (mut f, mut fit) = (form(&sample()), fit());
        let whole: Vec<Rect> = f.items.iter().map(|it| it.rect).collect();
        for (height, list, scrolls) in [
            (CLIENT.1 - 30, LIST_H - 30, false),
            (CLIENT.1 - 100, LIST_LEAST, true),
            (CLIENT.1, LIST_H, false),
        ] {
            fit.fit(&mut f, (CLIENT.0, height), &text, 11);
            let r = |id| f.item(id).expect("the item").rect;
            assert_eq!((r(PREVIEW).height, fit.scrolls(&f)), (list, scrolls));
            assert_eq!((fit.bar(&f).is_some(), fit.hbar(&f)), (scrolls, None));
            assert_eq!(
                height - r(OK).bottom(),
                CLIENT.1 - whole[whole.len() - 2].bottom()
            );
            assert_eq!(r(OK).y, r(CANCEL).y);
            assert_eq!(
                r(STATUS).y - r(PREVIEW).bottom(),
                STATUS_Y - LIST_Y - LIST_H
            );
        }
        assert!(f.items.iter().map(|it| it.rect).eq(whole), "all given back");
    }

    #[test]
    fn the_notes_come_into_view_with_the_preview_when_the_dialog_scrolls() {
        let theme = Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        let (mut f, mut fit) = (form(&sample()), fit());
        set_preview(&mut f, &dated_rows(), true);
        set_files(&mut f, 1, 0, 1);
        fit.fit(&mut f, (CLIENT.0, 270), &text, 11);
        f.focus_id(PREVIEW);
        assert!(fit.reveal_focus(&mut f));
        let clip = fit.clip(&f);
        for id in [PREVIEW, STATUS, MORE[0], MORE[1]] {
            let r = f.item(id).expect("the item").rect;
            assert_eq!(clip.intersect(&r), r, "{id} in {clip:?}");
        }
        assert!(!fit.reveal_focus(&mut f), "all is in view");
    }

    #[test]
    fn the_dialog_fits_its_text_under_every_interface() {
        let over = interfaces::form_overflows(|_, _, _| {
            let mut f = form(&sample());
            set_preview(&mut f, &rows(), false);
            let mut dated = form(&sample());
            let undated = dated_rows().remove(1);
            set_preview(&mut dated, &vec![undated; 12], true);
            set_files(&mut dated, 12, 12, 12);
            vec![("Rename".into(), f), ("Rename by date".into(), dated)]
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
            scheme: Scheme::Number,
            ..sample()
        });
        let mut front = form(&Fields {
            scheme: Scheme::Front,
            ..sample()
        });
        set_preview(&mut front, &rows()[..1], true);
        let mut date = form(&Fields {
            scheme: Scheme::Date,
            ..sample()
        });
        set_preview(&mut date, &dated_rows(), true);
        set_files(&mut date, 2, 1, 1);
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
            note: None,
            undated: false,
        };
        set_preview(&mut long, &[clash(43), clash(45)], false);
        let mut got = Vec::new();
        for (name, theme) in looks() {
            let states = [
                ("replace with a clash", &replace),
                ("front", &front),
                ("number", &number),
                ("date", &date),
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
