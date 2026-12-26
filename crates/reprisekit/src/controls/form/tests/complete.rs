use crate::controls::dlgtemplate::{self, FIELD_IDS, Field, Fields, Template};
use crate::controls::droplist;
use crate::controls::pathcomplete::{Entry, PathComplete, Scope};

use super::*;

const FIELD: &str = FIELD_IDS[1];

fn run_form(history: &[&str]) -> Form {
    let buttons = ["OK".into(), "Cancel".into(), "&Browse...".into()];
    let f = Fields {
        text: "Type the name of a program, folder, document, or Internet resource.",
        icon: true,
        field: true,
        buttons: &buttons,
        ..Default::default()
    };
    let lay = dlgtemplate::layout(Template::Run, &tr(), PX, &f, TextUnits::ONE, 1);
    let mut combo = Combo::new(history, 0, 8);
    let first = history.first().copied().unwrap_or_default();
    combo.edit = Some(TextEdit::new(first.to_string(), !history.is_empty()));
    let field = Field { label: "&Open:".into(), combo };
    let mut form = dlgtemplate::form(&lay, None, Some(field), &buttons, 0);
    form.set_completion(FIELD, PathComplete::new(Scope::Shell));
    form
}

fn line(f: &mut Form) -> String {
    f.completion_mut().expect("a completed field").1.text().to_string()
}

fn focused(f: &Form) -> Option<&'static str> {
    f.focus().map(|i| f.items[i].id)
}

fn typed(f: &mut Form, s: &str) {
    for ch in s.chars() {
        f.key(Key::Edit(EditKey::Insert(ch.to_string())));
    }
}

/// "~/Do" typed and its folder listed.
fn listed() -> Form {
    let mut f = run_form(&[]);
    typed(&mut f, "~/Do");
    let (pc, e) = f.completion_mut().unwrap();
    let want = pc.take_want().expect("the typed folder is asked for");
    let entries = [("Documents", true), ("Downloads", true), ("Docs.txt", false)]
        .map(|(n, dir)| Entry { name: n.into(), dir })
        .to_vec();
    pc.set_listing(e, &want, entries);
    f
}

#[test]
fn a_field_form_types_into_its_editable_combo_and_its_keys_step_the_history() {
    let mut f = run_form(&["notepad", "calc"]);
    assert_eq!(focused(&f), Some(FIELD), "the field opens with the focus");
    assert_eq!(f.key(Key::Down), Event::Changed(FIELD));
    assert_eq!(line(&mut f), "calc");
    assert_eq!(f.key(Key::Edit(EditKey::Insert("x".into()))), Event::Changed(FIELD));
    assert_eq!(f.key(Key::Edit(EditKey::Insert(" ".into()))), Event::Changed(FIELD), "Space types");
    assert_eq!(line(&mut f), "x ", "typing replaced the selected command");
    assert_eq!(f.key(Key::Tab { back: false }), Event::Redraw);
    assert_eq!(focused(&f), Some("btn0"));
    assert_eq!(f.key(Key::Access('o')), Event::Redraw);
    assert_eq!(focused(&f), Some(FIELD), "the label's access key");
    assert_eq!(f.key(Key::Enter), Event::Default);
}

#[test]
fn a_typed_paths_list_lies_under_the_field_and_takes_its_keys_and_presses() {
    let mut f = listed();
    let field = f.rect(FIELD).unwrap();
    let row = (field.x + 10, field.bottom() + 1 + f.controls().combo_row / 2);
    let hit = at(&f, row.0, row.1).expect("the list");
    assert_eq!(hit.part, Part::Completion(droplist::Hit::Row(0)));
    assert_eq!(f.key(Key::Down), Event::Redraw);
    assert_eq!(f.key(Key::Enter), Event::Redraw, "Enter takes the row");
    assert_eq!(line(&mut f), "~/Documents/");

    let mut f = listed();
    assert_eq!(f.click(Some(hit)), Event::Redraw);
    assert_eq!(line(&mut f), "~/Documents/", "a press takes the row too");
    let mut f = listed();
    assert!(f.close_completion(), "the list showed");
    assert_eq!(at(&f, row.0, row.1).map(|h| h.part), None);
    assert_eq!(f.key(Key::Enter), Event::Default, "Enter is OK again");
}

#[test]
fn the_pointer_lights_the_typed_paths_row_under_it() {
    let mut f = listed();
    let field = f.rect(FIELD).unwrap();
    let x = field.x + 10;
    let y = field.bottom() + 1 + f.controls().combo_row + f.controls().combo_row / 2;
    let hit = at(&f, x, y).expect("the list");
    assert_eq!(hit.part, Part::Completion(droplist::Hit::Row(1)));
    assert_eq!(f.motion(x, y, Some(hit)), Event::Redraw, "the second row lights");
    assert_eq!(combo_of(&f).complete.as_ref().and_then(|pc| pc.list.hot()), Some(1));
    assert_eq!(f.motion(x, y + 1, Some(hit)), Event::None, "the same row again");
    let typed = line(&mut f);
    assert_eq!(f.key(Key::Enter), Event::Default, "Enter goes to what was typed");
    assert_eq!(line(&mut f), typed);
}

#[test]
fn a_press_on_the_typed_paths_scroll_bar_scrolls_and_leaves_the_list_open() {
    let mut f = run_form(&[]);
    typed(&mut f, "/tmp/");
    let (pc, e) = f.completion_mut().unwrap();
    let want = pc.take_want().unwrap();
    pc.set_listing(
        e,
        &want,
        (0..10).map(|i| Entry { name: format!("f{i}"), dir: false }).collect(),
    );
    let lay = f.completion_layout().unwrap().2;
    let (sb, step) = (lay.scrollbar.expect("more matches than rows"), f.controls().scroll);
    let end = 10 - lay.rows;
    let page = lay.rows.min(end);
    for (y, top) in [
        (sb.bottom() - 2, 1),
        (sb.y + 2, 0),
        (sb.bottom() - step - 1, page),
        (sb.bottom() - 2, (page + 1).min(end)),
    ] {
        let on = at(&f, sb.x + 2, y);
        assert_eq!(f.click(on), Event::Redraw);
        assert_eq!(combo_of(&f).complete.as_ref().unwrap().list.top(lay.rows), top, "at {y}");
    }
    let frame = at(&f, lay.list.x, lay.list.y);
    f.click(frame);
    assert!(f.completion_layout().is_none());
}

#[test]
fn a_typed_paths_list_reads_out_and_draws_under_the_field() {
    use crate::access::{ROOT, Tree};
    let f = listed();
    let mut t = Tree::window("Run", (347, 179));
    f.access(&mut t, ROOT, &tr(), PX);
    let rows: Vec<&str> = (t.nodes())
        .filter(|(_, n)| n.role() == Role::ListBoxOption)
        .filter_map(|(_, n)| n.label())
        .collect();
    assert_eq!(rows, ["Documents/", "Downloads/", "Docs.txt"], "folders first");

    let theme = Theme::default();
    let h = crate::pins::fnv(&shot(&f, &theme.paint(), (347, 179), true));
    crate::pins::check("form/field_completion", &[("two folders and a file".into(), h)]);
}

fn combo_of(f: &Form) -> &Combo {
    f.combo(FIELD).unwrap()
}

fn edit_of(f: &Form) -> &TextEdit {
    combo_of(f).edit.as_ref().expect("an editable combo")
}

#[test]
fn the_fields_text_takes_presses_sweeps_double_clicks_and_right_and_middle_presses() {
    let t = tr();
    let mut f = run_form(&["notepad", "calc"]);
    shot(&f, &Theme::default().paint(), (347, 179), true);
    let field = f.rect(FIELD).unwrap();
    let y = field.y + field.height / 2;
    let start = field.x + 3;
    let end = field.x + 100;
    let note = field.x + combo::EDIT_TEXT_X + t.measure("note", false, PX);
    let on = |f: &Form, x: i32| at(f, x, y).expect("the field");

    f.key(Key::Drop);
    assert!(combo_of(&f).open.is_some());
    assert_eq!(f.click(Some(on(&f, end))), Event::Redraw);
    assert_eq!(combo_of(&f).open, None, "a press on the field closes the list");
    f.release();
    let h = on(&f, end);
    assert_eq!(h.part, Part::Edit(7), "past the text is its end");
    assert_eq!(f.click(Some(h)), Event::Redraw);
    assert_eq!((edit_of(&f).caret(), edit_of(&f).has_selection()), (7, false));
    f.release();

    assert_eq!(f.shift_click(Some(on(&f, start))), Event::Redraw);
    assert_eq!(edit_of(&f).selected_text(), "notepad", "Shift extends");
    f.release();

    f.click(Some(on(&f, start)));
    assert_eq!(f.drag, Some(Drag::Edit(f.index_of(FIELD).unwrap())));
    let below = field.bottom() + 5;
    f.motion(note, below, at(&f, note, below));
    assert_eq!(
        edit_of(&f).selected_text(),
        "note",
        "below the field the sweep follows the pointer's x"
    );
    f.release();

    assert_eq!(f.double_click(Some(on(&f, note))), Event::Redraw);
    assert_eq!(edit_of(&f).selected_text(), "notepad", "a double click picks the word");

    f.key(Key::Tab { back: false });
    assert_eq!(focused(&f), Some("btn0"));
    assert_eq!(f.right_press(Some(on(&f, end))), Event::Redraw);
    assert_eq!(focused(&f), Some(FIELD), "a right press takes the focus");
    f.key(Key::Tab { back: false });
    assert!(f.middle_press(Some(on(&f, start))));
    assert_eq!(focused(&f), Some(FIELD), "so does a middle press");
    assert_eq!(edit_of(&f).caret(), 0, "with the caret under it");
}
