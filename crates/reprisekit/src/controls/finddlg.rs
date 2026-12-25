//! The Find and Replace dialogs, in client coordinates.

use crate::classic::widgets::{BUTTON_H, BUTTON_W};
use crate::controls::form::{CANCEL, Form, Item};
use crate::raster::Rect;
use crate::text::DialogFont;

pub const QUERY: &str = "query";
pub const WITH: &str = "with";
pub const MATCH_CASE: &str = "matchcase";
pub const UP: &str = "up";
pub const DOWN: &str = "down";
pub const FIND_NEXT: &str = "findnext";
pub const REPLACE: &str = "replace";
pub const REPLACE_ALL: &str = "replaceall";

pub const FIND_CLIENT: (i32, i32) = (354, 102);
pub const REPLACE_CLIENT: (i32, i32) = (345, 154);

const LABEL_X: i32 = 7;
const ROW_Y: [i32; 2] = [12, 40];
const EDIT_H: i32 = 20;

const FIND_EDIT_X: i32 = 71;
const FIND_EDIT_W: i32 = 192;
const FIND_BTN_X: i32 = 273;
const FIND_BTN_Y: [i32; 2] = [9, 38];
const FIND_CHECK_XY: (i32, i32) = (6, 72);
const GROUP: Rect = Rect::new(161, 49, 102, 40);
const RADIO_XY: [(i32, i32); 2] = [(168, 66), (208, 66)];

const REPLACE_EDIT_X: i32 = 81;
const REPLACE_EDIT_W: i32 = 171;
const REPLACE_BTN_X: i32 = 261;
const REPLACE_BTN_Y: [i32; 4] = [8, 35, 63, 90];
const REPLACE_CHECK_XY: (i32, i32) = (8, 105);

pub struct FindFields {
    pub query: String,
    pub match_case: bool,
    pub down: bool,
}

pub struct ReplaceFields {
    pub query: String,
    pub with: String,
    pub match_case: bool,
}

/// What an open Find looks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub match_case: bool,
    pub up: bool,
}

pub fn query(form: &Form) -> Query {
    Query {
        text: form.edit_text(QUERY).to_string(),
        match_case: form.checked(MATCH_CASE).unwrap_or(false),
        up: form.checked(UP).unwrap_or(false),
    }
}

fn button(id: &'static str, x: i32, y: i32, text: &str, live: bool, default: bool) -> Item {
    Item::button(id, Rect::new(x, y, BUTTON_W, BUTTON_H), text, live, default)
}

fn match_case_row(xy: (i32, i32), checked: bool) -> Item {
    Item::check(MATCH_CASE, xy.0, xy.1, &tr!("find-match-case")).checked(checked)
}

/// Focuses Find what with its query selected. A host bringing an open dialog forward calls it too.
pub fn focus_query(form: &mut Form) {
    form.focus_id(QUERY);
    form.select_edit_text(QUERY);
}

pub fn find_form(f: &FindFields) -> Form {
    let live = !f.query.is_empty();
    let mut form = Form::new(vec![
        Item::label(
            "querylabel",
            Rect::new(LABEL_X, ROW_Y[0], FIND_EDIT_X - LABEL_X, EDIT_H),
            &tr!("find-what"),
        ),
        Item::edit(QUERY, Rect::new(FIND_EDIT_X, ROW_Y[0], FIND_EDIT_W, EDIT_H), &f.query, true),
        button(FIND_NEXT, FIND_BTN_X, FIND_BTN_Y[0], &tr!("find-next"), live, true),
        button(CANCEL, FIND_BTN_X, FIND_BTN_Y[1], &tr!("cancel"), true, false),
        match_case_row(FIND_CHECK_XY, f.match_case),
        Item::group("dirgroup", GROUP, &tr!("find-direction")),
        Item::radio(UP, RADIO_XY[0].0, RADIO_XY[0].1, &tr!("find-up"), "dir").checked(!f.down),
        Item::radio(DOWN, RADIO_XY[1].0, RADIO_XY[1].1, &tr!("find-down"), "dir").checked(f.down),
    ])
    .set_in(DialogFont::ShellDlg)
    .labels_at_ink();
    focus_query(&mut form);
    form
}

pub fn replace_form(f: &ReplaceFields) -> Form {
    let live = !f.query.is_empty();
    let mut form = Form::new(vec![
        Item::label(
            "querylabel",
            Rect::new(LABEL_X, ROW_Y[0], REPLACE_EDIT_X - LABEL_X, EDIT_H),
            &tr!("find-what"),
        ),
        Item::edit(
            QUERY,
            Rect::new(REPLACE_EDIT_X, ROW_Y[0], REPLACE_EDIT_W, EDIT_H),
            &f.query,
            true,
        ),
        Item::label(
            "withlabel",
            Rect::new(LABEL_X, ROW_Y[1], REPLACE_EDIT_X - LABEL_X, EDIT_H),
            &tr!("find-replace-with"),
        ),
        Item::edit(
            WITH,
            Rect::new(REPLACE_EDIT_X, ROW_Y[1], REPLACE_EDIT_W, EDIT_H),
            &f.with,
            true,
        ),
        button(FIND_NEXT, REPLACE_BTN_X, REPLACE_BTN_Y[0], &tr!("find-next"), live, true),
        button(REPLACE, REPLACE_BTN_X, REPLACE_BTN_Y[1], &tr!("find-replace"), live, false),
        button(REPLACE_ALL, REPLACE_BTN_X, REPLACE_BTN_Y[2], &tr!("find-replace-all"), live, false),
        button(CANCEL, REPLACE_BTN_X, REPLACE_BTN_Y[3], &tr!("cancel"), true, false),
        match_case_row(REPLACE_CHECK_XY, f.match_case),
    ])
    .set_in(DialogFont::ShellDlg)
    .labels_at_ink();
    focus_query(&mut form);
    form
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::form::Control;

    #[test]
    fn find_and_replace_fit_their_text_under_every_interface() {
        let over = crate::interfaces::form_overflows(|_, _, _| {
            let find =
                find_form(&FindFields { query: "hello".into(), match_case: true, down: true });
            let replace = replace_form(&ReplaceFields {
                query: "hello".into(),
                with: "world".into(),
                match_case: false,
            });
            vec![("Find".into(), find), ("Replace".into(), replace)]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn find_and_replace_labels_keep_a_gap_before_their_fields() {
        let find = crate::interfaces::short_label_gaps(
            || find_form(&find_sample()),
            FIND_CLIENT,
            &[("querylabel", QUERY)],
        );
        assert_eq!(find, Vec::<String>::new());
        let replace = crate::interfaces::short_label_gaps(
            || replace_form(&replace_sample()),
            REPLACE_CLIENT,
            &[("querylabel", QUERY), ("withlabel", WITH)],
        );
        assert_eq!(replace, Vec::<String>::new());
    }

    fn find_sample() -> FindFields {
        FindFields { query: "hello".into(), match_case: false, down: true }
    }
    fn replace_sample() -> ReplaceFields {
        ReplaceFields { query: "hello".into(), with: "world".into(), match_case: false }
    }

    #[test]
    fn find_and_replace_are_drawn_as_pinned() {
        use crate::controls::fingerprints::tests::hash_form;
        use crate::interface::Interface;
        use crate::theme::Theme;
        let forms = [
            ("find", find_form(&find_sample()), FIND_CLIENT),
            ("replace", replace_form(&replace_sample()), REPLACE_CLIENT),
        ];
        let mut got = Vec::new();
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = Theme { access_keys: true, ..crate::interfaces::theme_for(look) };
            for (name, form, size) in &forms {
                for s in [1, 2] {
                    got.push((format!("{look:?} {name} {s}"), hash_form(&theme, form, *size, s)));
                }
            }
        }
        crate::pins::check("controls/finddlg", &got);
    }

    #[test]
    fn an_empty_query_greys_the_action_buttons() {
        let enabled = |f: &Form, id: &str| match &f.item(id).expect("the item exists").control {
            Control::Button { enabled, .. } => *enabled,
            other => panic!("{id} is {other:?}, not a button"),
        };
        let mut empty = find_sample();
        empty.query = String::new();
        let f = find_form(&empty);
        assert!(!enabled(&f, FIND_NEXT), "Find Next is greyed with no query");
        assert!(enabled(&f, CANCEL), "Cancel is always live");
        let g = find_form(&find_sample());
        assert!(enabled(&g, FIND_NEXT), "a query enables Find Next");

        let mut bare = replace_sample();
        bare.query = String::new();
        let h = replace_form(&bare);
        for id in [FIND_NEXT, REPLACE, REPLACE_ALL] {
            assert!(!enabled(&h, id), "{id} is greyed with no query");
        }
    }

    #[test]
    fn find_next_is_the_default_button() {
        let default = |f: &Form| f.default_button().map(|i| f.items[i].id);
        assert_eq!(default(&find_form(&find_sample())), Some(FIND_NEXT));
        assert_eq!(default(&replace_form(&replace_sample())), Some(FIND_NEXT));
    }

    #[test]
    fn both_dialogs_open_on_find_what_with_the_query_selected() {
        use crate::controls::form::Key;
        use crate::textedit::EditKey;
        let selected = |f: &Form| match &f.item(QUERY).expect("the item exists").control {
            Control::Edit { edit, .. } => edit.all_selected(),
            other => panic!("{other:?} is not an edit"),
        };
        let replace = replace_form(&replace_sample());
        assert_eq!(replace.edit_text(WITH), "world");
        for mut f in [find_form(&find_sample()), replace] {
            assert_eq!(f.focus(), f.index_of(QUERY), "Find what takes the keyboard");
            assert!(selected(&f), "the query opens selected");
            f.key(Key::Edit(EditKey::Insert("x".into())));
            assert_eq!(f.edit_text(QUERY), "x", "typing replaces the query");
        }

        let mut f = find_form(&find_sample());
        f.key(Key::Edit(EditKey::End { select: false }));
        assert_eq!(f.edit_text(QUERY), "hello", "End keeps the query");
        assert!(!selected(&f));
        f.focus_id(MATCH_CASE);
        focus_query(&mut f);
        assert_eq!(f.focus(), f.index_of(QUERY));
        assert!(selected(&f), "focus_query selects the query again");
    }
}
