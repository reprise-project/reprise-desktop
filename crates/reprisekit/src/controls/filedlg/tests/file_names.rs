use super::*;

#[test]
fn ctrl_and_shift_clicks_select_several_files_when_multiple() {
    let mut d = multi(DlgMode::Open, true);
    d.click(R, entry_hit(1), Mods::default());
    d.click(R, entry_hit(3), CTRL);
    assert_eq!(d.file_name(), "\"c.txt\" \"a.txt\"");
    d.click(R, entry_hit(2), SHIFT);
    assert_eq!(
        d.file_name(),
        "\"b.txt\" \"c.txt\"",
        "shift ranges from the Ctrl+clicked file"
    );
}

#[test]
fn several_names_start_at_the_focused_file() {
    let mut d = multi(DlgMode::Open, true);
    d.click(R, entry_hit(3), Mods::default());
    d.click(R, entry_hit(1), CTRL);
    d.click(R, entry_hit(2), CTRL);
    assert_eq!(d.file_name(), "\"b.txt\" \"c.txt\" \"a.txt\"");
    d.click(R, entry_hit(1), CTRL);
    assert_eq!(
        d.file_name(),
        "\"b.txt\" \"c.txt\"",
        "a file clicked out of the pick starts the walk"
    );
}

#[test]
fn without_multiple_ctrl_click_replaces_the_selection() {
    let mut d = multi(DlgMode::Open, false);
    d.click(R, entry_hit(1), Mods::default());
    d.click(R, entry_hit(3), CTRL);
    assert_eq!(d.file_name(), "c.txt");
}

#[test]
fn a_folder_in_a_multi_selection_stays_out_of_the_field() {
    let mut d = multi(DlgMode::Open, true);
    d.click(R, entry_hit(0), Mods::default());
    d.click(R, entry_hit(1), CTRL);
    d.click(R, entry_hit(2), CTRL);
    assert_eq!(d.file_name(), "\"b.txt\" \"a.txt\"");
}

#[test]
fn keyboard_multi_selection() {
    let mut d = multi(DlgMode::Open, true);
    d.click(R, entry_hit(1), Mods::default());
    d.key(R, form::Key::Down, None, SHIFT);
    assert_eq!(d.file_name(), "\"b.txt\" \"a.txt\"");
    d.key(R, form::Key::Down, None, CTRL);
    d.key(R, form::Key::Space, None, CTRL);
    assert_eq!(d.file_name(), "\"c.txt\" \"a.txt\" \"b.txt\"");
}

#[test]
fn accept_carries_every_selected_name() {
    let mut d = multi(DlgMode::Open, true);
    d.click(R, entry_hit(1), Mods::default());
    d.click(R, entry_hit(2), CTRL);
    match d.click(R, Some(Hit::Accept), Mods::default()) {
        Event::Accept(names) => assert_eq!(names, vec!["b.txt", "a.txt"]),
        e => panic!("expected Accept, got {e:?}"),
    }
}

#[test]
fn accept_carries_names_with_a_quote_in_them() {
    let mut d = multi(DlgMode::Open, true);
    let names = ["a\"b.txt", "c.txt"].map(String::from);
    d.set_listing(folder(2, None, names.iter().map(|n| file(n)).collect()));
    d.click(R, entry_hit(1), Mods::default());
    d.click(R, entry_hit(0), CTRL);
    match d.key(R, form::Key::Enter, None, Mods::default()) {
        Event::Accept(got) => assert_eq!(got, names),
        e => panic!("expected Accept, got {e:?}"),
    }
    d.type_file_name("\"c.txt\"");
    assert_eq!(d.names(), ["c.txt"], "typed text is read again");
    assert!(d.set_dropped_names(&names));
    assert_eq!(d.names(), names);
}

#[test]
fn quoted_names_split_and_a_plain_name_stays_whole() {
    assert_eq!(
        split_names("\"a b.txt\" \"c.txt\""),
        vec!["a b.txt", "c.txt"]
    );
    assert_eq!(split_names("a b.txt"), vec!["a b.txt"]);
    assert_eq!(split_names("  "), Vec::<String>::new());
    assert_eq!(
        split_names("x \"y\""),
        vec!["x \"y\""],
        "quotes split only from the start"
    );
}

fn save_dlg() -> FileDlg {
    let mut d = multi(DlgMode::Save, false);
    d.set_file_name("report.pdf");
    d
}

#[test]
fn a_paste_goes_into_file_name_when_its_paste_key_was_pressed_there() {
    let mut d = save_dlg();
    d.focus = Focus::FileName;
    d.filename.select_all();
    d.ask_paste();
    d.focus = Focus::Shell;
    assert!(d.paste("notes.txt\nsecond line"));
    assert_eq!(
        d.file_name(),
        "notes.txt",
        "its first line replaces the selection"
    );
    d.ask_paste();
    assert!(!d.paste("other"), "the list takes no paste");
    assert_eq!(d.file_name(), "notes.txt");
}

#[test]
fn a_paste_asked_in_file_name_stays_out_of_a_rename_box_opened_since() {
    let mut d = save_dlg();
    d.focus = Focus::FileName;
    d.ask_paste();
    assert!(d.select_named("b.txt"));
    d.begin_rename();
    d.filename.select_all();
    assert!(d.paste("late"));
    assert_eq!(d.file_name(), "late");
    assert_eq!(d.focused_edit().map(|e| e.text()), Some("b.txt"));
}

#[test]
fn a_paste_asked_in_a_rename_box_since_closed_is_dropped() {
    let mut d = save_dlg();
    assert!(d.select_named("b.txt"));
    let name = d.file_name().to_string();
    d.begin_rename();
    d.ask_paste();
    d.commit_rename();
    assert!(!d.paste("late"), "no box, and File name was not asked");
    d.begin_rename();
    assert!(!d.paste("late"), "nor the next box");
    assert_eq!(d.focused_edit().map(|e| e.text()), Some("b.txt"));
    assert_eq!(d.file_name(), name);
}

#[test]
fn entering_a_typed_folder_name_empties_the_field() {
    let mut d = multi(DlgMode::Open, false);
    d.shell.selection.set_only(Some(0));
    d.filename.set_selected("");
    d.typed.clear();
    for c in "sub".chars() {
        d.key(
            R,
            form::Key::Edit(crate::textedit::EditKey::Insert(c.to_string())),
            None,
            Mods::default(),
        );
    }
    assert!(matches!(
        d.key(R, form::Key::Enter, None, Mods::default()),
        Event::NeedListing(_)
    ));
    assert_eq!(d.file_name(), "");
}

#[test]
fn ctrl_click_off_leaves_the_remaining_file_in_the_field() {
    let mut d = multi(DlgMode::Open, true);
    d.click(R, entry_hit(1), Mods::default());
    d.click(R, entry_hit(3), CTRL);
    d.click(R, entry_hit(3), CTRL);
    assert_eq!(d.file_name(), "a.txt");
    match d.click(R, Some(Hit::Accept), Mods::default()) {
        Event::Accept(names) => assert_eq!(names, vec!["a.txt"]),
        e => panic!("expected Accept, got {e:?}"),
    }
}

#[test]
fn a_name_with_quotes_is_one_name_outside_multi_open() {
    let mut d = save_dlg();
    d.set_file_name("The \"Best\" Recipe.html");
    d.shell.selection.set_only(None);
    match d.key(R, form::Key::Enter, None, Mods::default()) {
        Event::Accept(names) => assert_eq!(names, vec!["The \"Best\" Recipe.html"]),
        e => panic!("expected Accept, got {e:?}"),
    }
    d.set_file_name(" spaced ");
    match d.key(R, form::Key::Enter, None, Mods::default()) {
        Event::Accept(names) => assert_eq!(names, vec![" spaced "]),
        e => panic!("expected Accept, got {e:?}"),
    }
}

#[test]
fn double_clicking_a_folder_enters_it_in_every_mode() {
    for mode in [DlgMode::Open, DlgMode::Save, DlgMode::Folder] {
        let mut d = multi(mode, false);
        d.click(R, entry_hit(0), Mods::default());
        assert!(
            matches!(
                d.double_click(&text(), 11, R, entry_hit(0), (0, 0)),
                Event::NeedListing(900)
            ),
            "{mode:?}"
        );
    }
}

#[test]
fn double_clicking_a_file_accepts_it() {
    let mut d = multi(DlgMode::Open, true);
    d.click(R, entry_hit(2), Mods::default());
    match d.double_click(&text(), 11, R, entry_hit(2), (0, 0)) {
        Event::Accept(names) => assert_eq!(names, vec!["b.txt"]),
        e => panic!("expected Accept, got {e:?}"),
    }
    let mut f = multi(DlgMode::Folder, false);
    assert!(
        matches!(
            f.double_click(&text(), 11, R, entry_hit(2), (0, 0)),
            Event::Redraw | Event::None
        ),
        "no file pick in folder mode"
    );
}

#[test]
fn space_on_the_focused_accept_button_accepts_and_is_text_in_the_name_field() {
    let mut d = sample();
    d.set_listing(folder(1, None, vec![dir("Docs"), file("a.txt")]));
    d.set_file_name("a.txt");
    let space = || form::Key::Edit(EditKey::Insert(" ".into()));
    d.focus = Focus::FileName;
    assert!(matches!(
        d.key(R, space(), Some(' '), Mods::default()),
        Event::Redraw
    ));
    assert_eq!(
        d.file_name(),
        " ",
        "Space in the name field is text, typed over the selected name"
    );
    d.set_file_name("a.txt");
    d.focus = Focus::Accept;
    match d.key(R, space(), Some(' '), Mods::default()) {
        Event::Accept(names) => assert_eq!(names, vec!["a.txt"]),
        other => panic!("expected Accept([a.txt]), got {other:?}"),
    }
    match d.key(R, form::Key::Space, None, Mods::default()) {
        Event::Accept(names) => assert_eq!(names, vec!["a.txt"]),
        other => panic!("expected Accept([a.txt]) from a flat Space, got {other:?}"),
    }
}

#[test]
fn enter_on_a_file_accepts_its_name() {
    let mut d = sample();
    d.set_listing(folder(1, None, vec![dir("Docs"), file("a.txt")]));
    d.set_file_name("a.txt");
    match d.key(R, form::Key::Enter, None, Mods::default()) {
        Event::Accept(names) => assert_eq!(names, vec!["a.txt"]),
        other => panic!("expected Accept, got {other:?}"),
    }
}

#[test]
fn the_file_name_field_hides_its_selection_without_the_focus() {
    let t = text();
    let theme = Theme::default();
    let cs = &theme.colors;
    let mut d = sample();
    d.filename = crate::textedit::TextEdit::new("notes.txt", false);
    d.filename.select_all();
    let lit = |d: &FileDlg| {
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        d.draw(&mut c, &t, &classic_paint(cs, 1), R, 11);
        let f = d.layout(&t, 11, R, &d.drawn.0.get()).filename;
        (f.y..f.bottom())
            .flat_map(|y| (f.x..f.right()).map(move |x| (x, y)))
            .filter(|&(x, y)| c.get(x, y) == cs.hilight.argb())
            .count()
    };
    d.focus = Focus::FileName;
    assert!(lit(&d) > 0, "the focused field shows its selection");
    for focus in [Focus::Accept, Focus::Cancel, Focus::FileType] {
        d.focus = focus;
        assert_eq!(lit(&d), 0, "{focus:?} focused: no highlight in the name");
    }
    d.focus = Focus::FileName;
    assert!(lit(&d) > 0, "the selection comes back with the focus");
    assert!(d.filename.all_selected(), "the selection itself is kept");
}

#[test]
fn the_pointer_is_an_i_beam_on_file_name_and_the_rename_box_only() {
    let text = text();
    let d = multi(DlgMode::Open, false);
    let lay = d.layout(&text, 11, R, &ControlMetrics::CLASSIC);
    let f = lay.filename;
    let on_name = d.hit(&text, 11, R, f.x + 4, f.y + f.height / 2);
    assert!(matches!(on_name, Some(Hit::FileName)), "{on_name:?}");
    assert_eq!(d.shape(on_name), Shape::Text);
    assert_eq!(d.shape(Some(Hit::Rename(0))), Shape::Text);
    assert_eq!(d.shape(entry_hit(1)), Shape::Default);
    assert_eq!(d.shape(Some(Hit::Places(0))), Shape::Default);
}

#[test]
fn open_names_the_row_a_listing_lights() {
    let mut d = sample();
    d.set_listing(folder(1, None, vec![file("pic.png"), file("z.png")]));
    assert_eq!(d.file_name(), "pic.png");
    d.set_listing(folder(3, None, vec![dir("sub"), file("a.txt")]));
    assert_eq!(d.file_name(), "", "a lit folder empties the field");
    let mut save = multi(DlgMode::Save, false);
    save.set_listing(folder(2, None, vec![file("a.txt")]));
    assert_eq!(save.file_name(), "", "Save keeps its own name");
}

#[test]
fn a_typed_name_outlives_the_lit_row_of_the_next_folder() {
    let mut d = sample();
    d.set_file_name("notes.txt");
    d.set_listing(folder(1, None, vec![file("a.txt")]));
    assert_eq!(d.file_name(), "notes.txt");
}

#[test]
fn the_listing_selects_and_scrolls_to_the_file_file_name_names() {
    let files = |n| (0..n).map(|i| file(&format!("f{i:02}.txt"))).collect();
    let mut d = multi(DlgMode::Save, false);
    d.shell.mode = shellview::Mode::Details;
    d.set_listing(folder(2, Some(1), files(40)));
    assert_eq!(
        d.shell.selection.focus,
        Some(0),
        "nothing named: the first row"
    );

    d.set_file_name("f35.txt");
    assert_eq!(d.shell.selection.focus, Some(35));
    assert!(d.shell.top > 0, "scrolled down to it");

    d.set_listing(folder(3, Some(1), files(40)));
    assert_eq!(d.shell.selection.focus, Some(35), "a new folder's listing");
    assert!(d.shell.top > 0);

    d.set_file_name("other.txt");
    assert_eq!(d.shell.selection.focus, Some(0), "a name the listing lacks");
    assert_eq!(d.shell.top, 0);
    d.set_listing(folder(4, Some(1), files(40)));
    assert_eq!(d.shell.selection.focus, Some(0));
    assert_eq!(d.file_name(), "other.txt");
}

#[test]
fn a_folder_picked_in_save_leaves_the_typed_name_and_enter_in_the_list_opens_it() {
    let mut d = save_dlg();
    d.click(R, entry_hit(0), Mods::default());
    assert_eq!(d.file_name(), "report.pdf");
    assert!(matches!(
        d.key(R, form::Key::Enter, None, Mods::default()),
        Event::NeedListing(900)
    ));
    assert_eq!(d.file_name(), "report.pdf", "kept into the folder");
    let mut open = multi(DlgMode::Open, false);
    open.click(R, entry_hit(0), Mods::default());
    assert_eq!(open.file_name(), "sub", "Open still names the folder");
}

#[test]
fn save_accepts_the_typed_name_with_a_folder_selected() {
    let mut d = save_dlg();
    d.click(R, entry_hit(0), Mods::default());
    match d.click(R, Some(Hit::Accept), Mods::default()) {
        Event::Accept(names) => assert_eq!(names, vec!["report.pdf"]),
        e => panic!("expected Accept, got {e:?}"),
    }
}

#[test]
fn enter_in_a_multi_select_open_list_accepts_the_files_with_a_folder_picked_last() {
    let mut d = multi(DlgMode::Open, true);
    d.click(R, entry_hit(1), Mods::default());
    d.click(R, entry_hit(2), CTRL);
    d.click(R, entry_hit(0), CTRL);
    match d.key(R, form::Key::Enter, None, Mods::default()) {
        Event::Accept(names) => assert_eq!(names.len(), 2, "the two files: {names:?}"),
        e => panic!("expected Accept of the two files, got {e:?}"),
    }
}

#[test]
fn a_new_folder_in_save_leaves_the_typed_name() {
    let mut d = save_dlg();
    d.expect("New Folder", true);
    d.set_listing(folder(1, None, vec![dir("New Folder"), dir("sub")]));
    assert!(
        d.shell.edit.is_some(),
        "the new folder is in the rename box"
    );
    assert_eq!(d.file_name(), "report.pdf");
}

/// A name the host gave stays one name under another Files of type row, after a listed file was
/// lit in its place and once edited and undone; typed text is one name only while it names a
/// listed file.
#[test]
fn a_given_name_is_one_name_till_edited_and_typed_text_is_split() {
    use crate::textedit::EditKey;
    let mut d = multi(DlgMode::Save, false);
    let one = |d: &FileDlg| d.one_name(d.file_name());
    let edit = |d: &mut FileDlg, k| d.key(R, form::Key::Edit(k), None, Mods::default());
    let given = r#""a" "b".txt"#;
    d.set_file_name(given);
    assert!(one(&d) && !d.name_quoted());
    assert_eq!(d.names(), [given]);

    d.click(R, entry_hit(3), Mods::default());
    assert_eq!(d.file_name(), "c.txt");
    assert!(one(&d), "a listed file");
    d.click(R, entry_hit(0), Mods::default());
    assert_eq!(d.file_name(), given);
    assert!(one(&d), "back once a folder is lit");
    d.set_file_name(given);

    d.focus = Focus::FileName;
    edit(&mut d, EditKey::Insert("\"x".into()));
    assert!(!one(&d) && d.name_quoted());
    edit(&mut d, EditKey::Undo);
    assert!(one(&d));

    d.type_file_name(r#""a" "b""#);
    assert!(!one(&d));
    assert_eq!(d.names(), ["a", "b"]);
    d.set_file_name("/srv/x.txt");
    assert_eq!(d.file_name(), "x.txt", "a host names a file, not a path");
}

#[test]
fn two_selected_files_are_two_names_beside_a_file_named_as_both() {
    let both = r#""a.txt" "b.txt""#;
    let mut d = multi(DlgMode::Open, true);
    d.set_listing(folder(
        1,
        None,
        vec![file("a.txt"), file("b.txt"), file(both)],
    ));
    let at = |d: &FileDlg, name| {
        let i = d.shell.entries.iter().position(|e| e.name == name);
        entry_hit(i.unwrap())
    };
    d.click(R, at(&d, "b.txt"), Mods::default());
    d.click(R, at(&d, "a.txt"), CTRL);
    assert_eq!(d.file_name(), both);
    assert_eq!(d.names(), ["a.txt", "b.txt"]);
    d.click(R, at(&d, both), Mods::default());
    assert_eq!(d.names(), [both]);
}

/// The point `n` characters into File name, as last drawn.
fn in_name(d: &FileDlg, t: &TextRenderer, n: usize) -> (i32, i32) {
    let inner = d.name_inner(t, 11, R);
    let shown = &d.file_name()[d.name_first()..][..n];
    (
        inner.x + t.measure(shown, false, 11),
        inner.y + inner.height / 2,
    )
}

fn press_name(d: &mut FileDlg, t: &TextRenderer, n: usize, time: u32, shift: bool) {
    let (x, y) = in_name(d, t, n);
    let click = Theme::default().metrics.click(x, y, time);
    let hit = d.hit(t, 11, R, x, y);
    assert_eq!(hit, Some(Hit::FileName));
    d.press_with(t, 11, R, hit, click, shift).expect("taken");
}

fn drawn(d: &FileDlg, t: &TextRenderer) {
    let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
    d.draw(&mut c, t, &Theme::default().paint(), R, 11);
}

#[test]
fn a_press_in_file_name_places_the_caret_and_typing_goes_in_there() {
    let t = text();
    let mut d = save_dlg();
    d.focus = Focus::Shell;
    drawn(&d, &t);
    assert!(d.filename.all_selected());
    press_name(&mut d, &t, 6, 0, false);
    d.release();
    assert_eq!((d.filename.selection(), d.focus), (6..6, Focus::FileName));
    let typed = form::Key::Edit(EditKey::Insert("-v2".into()));
    d.key(R, typed, None, Mods::default());
    assert_eq!(d.file_name(), "report-v2.pdf");
    press_name(&mut d, &t, 0, 5000, true);
    assert_eq!(d.filename.selected_text(), "report-v2", "Shift extends");
}

#[test]
fn a_drag_in_file_name_selects_and_a_double_click_takes_the_word() {
    let t = text();
    let mut d = save_dlg();
    drawn(&d, &t);
    press_name(&mut d, &t, 0, 0, false);
    let (x, y) = in_name(&d, &t, 6);
    assert!(matches!(d.motion(&t, 11, R, x, y - 100), Event::Redraw));
    assert_eq!(d.filename.selected_text(), "report");
    d.motion(&t, 11, R, R.width, y);
    assert!(d.filename.all_selected(), "past the right edge");
    d.motion(&t, 11, R, x, y);
    d.release();
    assert_eq!(d.settle_pick().as_deref(), Some("report"));
    d.motion(&t, 11, R, x + 20, y);
    assert_eq!(d.filename.selected_text(), "report", "the button is up");

    press_name(&mut d, &t, 2, 5000, false);
    d.release();
    press_name(&mut d, &t, 2, 5100, false);
    assert_eq!(d.filename.selected_text(), "report");
    d.release();
}

#[test]
fn a_right_press_in_file_name_keeps_the_selection_under_it() {
    let t = text();
    let mut d = save_dlg();
    drawn(&d, &t);
    d.filename.set_selection(0, 6);
    let mut right = |n| {
        let at = in_name(&d, &t, n);
        d.right_click(&t, 11, R, Some(Hit::FileName), at);
        d.filename.selection()
    };
    assert_eq!(right(3), 0..6);
    assert_eq!(right(8), 8..8);
}

#[test]
fn a_long_name_scrolls_only_as_far_as_the_caret_needs() {
    let t = text();
    let mut d = save_dlg();
    d.set_file_name(&"name".repeat(15));
    drawn(&d, &t);
    let first = d.name_first();
    assert!(first > 0, "the caret at the end shows");
    let left = EditKey::Left {
        select: false,
        word: false,
    };
    d.filename.key(EditKey::End { select: false });
    for _ in 0..5 {
        d.key(R, form::Key::Edit(left.clone()), None, Mods::default());
        drawn(&d, &t);
        assert_eq!(d.name_first(), first);
    }
}

#[test]
fn the_rename_box_takes_a_drag_a_double_click_and_a_right_press() {
    let t = text();
    let mut d = multi(DlgMode::Open, false);
    d.click(R, entry_hit(1), Mods::default());
    d.begin_rename();
    drawn(&d, &t);
    let lay = d.shell_layout(R, &ControlMetrics::CLASSIC);
    let b = shellview::rename_rect(&d.shell, &lay, 1, &t, 11).unwrap();
    let y = b.y + b.height / 2;
    let press = |d: &mut FileDlg, x: i32, time| {
        let hit = d.hit(&t, 11, R, x, y);
        let click = Theme::default().metrics.click(x, y, time);
        d.press_with(&t, 11, R, hit, click, false).expect("taken");
    };
    let picked = |d: &FileDlg| d.focused_edit().unwrap().selected_text().to_string();
    press(&mut d, b.x + 3, 0);
    assert_eq!(picked(&d), "");
    d.motion(&t, 11, R, b.right() + 40, y);
    assert_eq!(picked(&d), "a.txt");
    d.release();

    let hit = d.hit(&t, 11, R, b.x + 3, y);
    d.right_click(&t, 11, R, hit, (b.x + 3, y));
    assert_eq!(picked(&d), "a.txt", "a press in the selection keeps it");

    press(&mut d, b.x + 3, 5000);
    d.cancel_pointer();
    d.motion(&t, 11, R, b.right() + 40, y);
    assert_eq!(picked(&d), "", "a covered window lets the sweep go");
    press(&mut d, b.x + 3, 5100);
    assert_eq!(picked(&d), "a", "the word");
}

#[test]
fn a_shift_press_selects_from_the_caret_in_the_rename_box() {
    let t = text();
    let mut d = multi(DlgMode::Open, false);
    d.click(R, entry_hit(1), Mods::default());
    d.begin_rename();
    drawn(&d, &t);
    let lay = d.shell_layout(R, &ControlMetrics::CLASSIC);
    let b = shellview::rename_rect(&d.shell, &lay, 1, &t, 11).unwrap();
    let y = b.y + b.height / 2;
    for (x, shift, picked) in [(b.x + 3, false, ""), (b.right() - 3, true, "a.txt")] {
        let hit = d.hit(&t, 11, R, x, y);
        let click = Theme::default().metrics.click(x, y, 0);
        d.press_with(&t, 11, R, hit, click, shift).expect("taken");
        assert_eq!(d.focused_edit().unwrap().selected_text(), picked);
    }
}
