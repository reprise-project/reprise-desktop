use super::*;

#[test]
fn alt_letters_focus_the_fields_and_press_the_accept_button() {
    let mut d = sample();
    let alt = |d: &mut FileDlg, c| d.key(R, form::Key::Access(c), None, Mods::default());
    assert!(matches!(alt(&mut d, 'i'), Event::Redraw));
    assert_eq!(d.focus, Focus::LookIn);
    alt(&mut d, 'T');
    assert_eq!(d.focus, Focus::FileType);
    d.filetype.open = Some(0);
    alt(&mut d, 'n');
    assert_eq!(d.focus, Focus::FileName);
    assert_eq!(d.filetype.open, None, "a key closes the dropped list");
    assert!(matches!(alt(&mut d, 'c'), Event::None), "Cancel has no key");
    d.filename.set_text("a.txt");
    match alt(&mut d, 'o') {
        Event::Accept(names) => assert_eq!(names, ["a.txt"]),
        other => panic!("Alt+O accepts, got {other:?}"),
    }
    assert_eq!(d.focus, Focus::Accept);
}

#[test]
fn the_accept_button_takes_a_key_the_labels_leave_free() {
    let with = |label: &str| {
        let mut d = sample();
        d.fields.accept_label = label.into();
        d.accept_label().into_owned()
    };
    assert_eq!(with("Open"), "&Open");
    assert_eq!(with("Save"), "&Save");
    assert_eq!(with("Import"), "I&mport", "i is Look in's");
    assert_eq!(with("E&xport"), "E&xport", "the caller's own key stays");
}

#[test]
fn alt_underlines_the_labels_and_the_accept_button() {
    let d = sample();
    let t = text();
    let theme = Theme::default();
    let cs = &theme.colors;
    let shot = |keys: bool| {
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        let p = Paint {
            access_keys: keys,
            ..classic_paint(cs, 1)
        };
        d.draw(&mut c, &t, &p, R, 11);
        c
    };
    let (off, on) = (shot(false), shot(true));
    let lay = d.layout(&t, 11, R, &d.drawn.0.get());
    let ink = cs.button_text.argb();
    // Each label's key is underlined one px under the baseline, and only with Alt.
    for (r, label) in [
        (lay.lookin_label, lookin_label(d.saves())),
        (lay.filename_label, filename_label(d.fields.mode)),
        (lay.filetype_label, filetype_label()),
    ] {
        let (plain, m) = split_mnemonic(&label);
        let base = t.baseline(r, false, 11).unwrap();
        let (dx, w) = t.span(&plain, m.unwrap(), false, 11);
        for x in r.x + dx..r.x + dx + w {
            assert_eq!(on.get(x, base + 1), ink, "{label}: underlined at x {x}");
            assert_ne!(off.get(x, base + 1), ink, "{label}: bare at x {x}");
        }
    }
    let differs = |r: Rect| {
        (r.y..r.bottom()).any(|y| (r.x..r.right()).any(|x| on.get(x, y) != off.get(x, y)))
    };
    assert!(differs(lay.accept), "Open's O is underlined");
    assert!(!differs(lay.cancel), "Cancel has no key");
    assert!(!differs(lay.shell.frame), "the view is untouched");
}

#[test]
fn arrow_keys_step_the_listing_before_any_draw() {
    let mut d = sample();
    d.set_listing(folder(1, None, vec![dir("Docs"), file("a.txt")]));
    d.focus = Focus::Shell;
    d.shell.selection.set_only(Some(0));
    assert!(matches!(
        d.key(R, form::Key::Down, None, Mods::default()),
        Event::Redraw
    ));
    assert_eq!(d.shell.selection.single(), Some(1));
}

#[test]
fn page_keys_step_the_listing_to_its_ends() {
    let mut d = multi(DlgMode::Open, true);
    d.focus = Focus::Shell;
    d.shell.selection.set_only(Some(1));
    let key = |d: &mut FileDlg, k, mods| d.key(R, k, None, mods);
    assert!(matches!(
        key(&mut d, form::Key::PageDown, Mods::default()),
        Event::Redraw
    ));
    assert_eq!(
        d.shell.selection.single(),
        Some(3),
        "the one column's last file"
    );
    key(&mut d, form::Key::PageUp, SHIFT);
    assert_eq!(d.shell.selection.focus, Some(0));
    assert_eq!(d.shell.selection.set, (0..=3).collect());
}

#[test]
fn escape_cancels() {
    let mut d = sample();
    assert!(matches!(
        d.key(R, form::Key::Escape, None, Mods::default()),
        Event::Cancel
    ));
}

#[test]
fn escape_closes_an_open_combo_instead_of_the_dialog() {
    let mut d = sample();
    d.lookin.open = Some(0);
    let ev = d.key(R, form::Key::Escape, None, Mods::default());
    assert!(matches!(ev, Event::Redraw), "got {ev:?}");
    assert!(d.lookin.open.is_none(), "the list closed");
}

/// `activate` would accept the File name field and end the dialog.
#[test]
fn enter_commits_an_open_combo_instead_of_accepting() {
    let mut d = sample();
    d.filename.set_selected("a.txt");
    d.lookin.open = Some(0);
    let ev = d.key(R, form::Key::Enter, None, Mods::default());
    assert!(
        !matches!(ev, Event::Accept(_) | Event::Cancel),
        "the dialog must not end while a list is dropped: {ev:?}"
    );
    assert!(d.lookin.open.is_none(), "the list closed");
}

#[test]
fn tab_closes_a_dropped_list_and_keeps_the_focus() {
    let mut d = sample();
    let tab = form::Key::Tab { back: false };
    d.focus = Focus::FileType;
    d.filetype.open = Some(0);
    assert!(matches!(
        d.key(R, tab.clone(), None, Mods::default()),
        Event::Redraw
    ));
    assert_eq!((d.focus, d.filetype.open), (Focus::FileType, None));
    d.focus = Focus::LookIn;
    d.lookin.open = Some(0);
    assert!(matches!(
        d.key(R, tab, None, Mods::default()),
        Event::Redraw
    ));
    assert_eq!((d.focus, d.lookin.open), (Focus::LookIn, None));
}

#[test]
fn an_arrow_or_home_on_a_closed_look_in_lists_the_crumb_it_picks() {
    let docs = || Folder {
        id: 2,
        parent: Some(1),
        crumbs: vec![
            Crumb {
                id: 1,
                label: "Home".into(),
                depth: 0,
                icon: None,
            },
            Crumb {
                id: 2,
                label: "Docs".into(),
                depth: 1,
                icon: None,
            },
        ],
        entries: vec![],
    };
    let home = form::Key::Edit(EditKey::Home { select: false });
    for key in [form::Key::Up, form::Key::Left, home] {
        let mut d = sample();
        d.set_listing(docs());
        d.focus = Focus::LookIn;
        match d.key(R, key.clone(), None, Mods::default()) {
            Event::NeedListing(1) => {}
            other => panic!("{key:?} lists Home, got {other:?}"),
        }
    }
}

#[test]
fn a_letter_moves_an_open_files_of_type_list_and_enter_takes_the_row() {
    let mut d = FileDlg::new(
        Fields {
            filters: vec!["All Files (*.*)".into(), "Text Documents (*.txt)".into()],
            ..sample().fields
        },
        vec![],
    );
    d.focus = Focus::FileType;
    let t = form::Key::Edit(EditKey::Insert("t".into()));
    assert!(matches!(
        d.key(R, form::Key::Drop, None, Mods::default()),
        Event::Redraw
    ));
    assert!(matches!(
        d.key(R, t, Some('t'), Mods::default()),
        Event::Redraw
    ));
    assert_eq!((d.filetype.open, d.filetype.selected), (Some(1), 0));
    match d.key(R, form::Key::Enter, None, Mods::default()) {
        Event::FilterChanged(1) => {}
        other => panic!("Enter picks Text Documents, got {other:?}"),
    }
}

#[test]
fn tab_wraps_the_focus_order() {
    let mut d = sample();
    assert_eq!(d.focus, Focus::FileName);
    d.key(R, form::Key::Tab { back: true }, None, Mods::default());
    assert_eq!(d.focus, Focus::ToolBar);
    d.key(R, form::Key::Tab { back: true }, None, Mods::default());
    assert_eq!(d.focus, Focus::LookIn);
    d.key(R, form::Key::Tab { back: false }, None, Mods::default());
    d.key(R, form::Key::Tab { back: false }, None, Mods::default());
    assert_eq!(d.focus, Focus::FileName);
    d.key(R, form::Key::Tab { back: false }, None, Mods::default());
    assert_eq!(d.focus, Focus::FileType);
}

#[test]
fn the_toolbar_takes_tab_and_its_buttons_answer_the_arrows_enter_and_space() {
    let mut d = sample();
    let key = |d: &mut FileDlg, k| d.key(R, k, None, Mods::default());
    key(&mut d, form::Key::Tab { back: true });
    assert_eq!(d.focus, Focus::ToolBar);
    assert_eq!(
        d.toolbar_stop(),
        Some(TOOLBAR_NEW_FOLDER),
        "Back and Up are greyed"
    );
    assert!(
        matches!(key(&mut d, form::Key::Left), Event::None),
        "no live button left of it"
    );
    assert!(matches!(
        key(&mut d, form::Key::Space),
        Event::CreateFolder(n) if n == "New Folder"
    ));
    while d.focus != Focus::ToolBar {
        key(&mut d, form::Key::Tab { back: true });
    }
    assert!(matches!(key(&mut d, form::Key::Right), Event::Redraw));
    assert_eq!(d.toolbar_stop(), Some(TOOLBAR_VIEWS));
    key(&mut d, form::Key::Down);
    assert!(d.views_open, "Down drops the Views menu");
    key(&mut d, form::Key::Escape);
    assert!(!d.views_open);
    assert_eq!(d.focus, Focus::ToolBar, "Escape closes only the menu");
}

#[test]
fn tab_lands_on_the_toolbars_first_button_and_home_and_end_reach_its_ends() {
    let mut d = sample();
    d.set_listing(folder(2, Some(1), vec![file("b.txt")]));
    let key = |d: &mut FileDlg, k| d.key(R, k, None, Mods::default());
    key(&mut d, form::Key::Tab { back: true });
    assert_eq!(d.toolbar_stop(), Some(TOOLBAR_UP), "Back is greyed");
    assert!(matches!(key(&mut d, form::Key::End), Event::Redraw));
    assert_eq!(d.toolbar_stop(), Some(TOOLBAR_VIEWS));
    assert!(matches!(key(&mut d, form::Key::End), Event::None));
    key(&mut d, form::Key::Home);
    assert_eq!(d.toolbar_stop(), Some(TOOLBAR_UP));
    key(&mut d, form::Key::Right);
    assert_eq!(d.toolbar_stop(), Some(TOOLBAR_NEW_FOLDER));
    key(&mut d, form::Key::Tab { back: false });
    key(&mut d, form::Key::Tab { back: true });
    assert_eq!(d.focus, Focus::ToolBar);
    assert_eq!(d.toolbar_stop(), Some(TOOLBAR_UP), "Tab enters on Up");
}

#[test]
fn new_folder_from_the_keyboard_hands_the_keyboard_to_the_list() {
    let mut d = sample();
    let key = |d: &mut FileDlg, k| d.key(R, k, None, Mods::default());
    key(&mut d, form::Key::Tab { back: true });
    assert_eq!(d.toolbar_stop(), Some(TOOLBAR_NEW_FOLDER));
    assert!(matches!(
        key(&mut d, form::Key::Enter),
        Event::CreateFolder(_)
    ));
    assert_eq!(d.focus, Focus::Shell);
    assert!(
        !matches!(key(&mut d, form::Key::Enter), Event::CreateFolder(_)),
        "a second Enter makes no second folder"
    );
}

#[test]
fn backspace_on_the_toolbar_goes_up_a_folder() {
    let mut d = sample();
    d.set_listing(folder(2, Some(1), vec![file("b.txt")]));
    let key = |d: &mut FileDlg, k| d.key(R, k, None, Mods::default());
    key(&mut d, form::Key::Tab { back: true });
    assert_eq!(d.focus, Focus::ToolBar);
    let ev = key(&mut d, form::Key::Backspace);
    assert!(
        matches!(ev, Event::NeedListing(1)),
        "Backspace goes up, got {ev:?}"
    );
}

#[test]
fn the_reader_follows_tab_onto_the_toolbars_button() {
    let mut d = sample();
    d.key(R, form::Key::Tab { back: true }, None, Mods::default());
    let text = text();
    let mut tree = crate::access::Tree::window("Open", (R.width, R.height));
    d.access(&mut tree, R, &text, 11);
    let n = tree.get(tree.focus()).expect("a focused node");
    assert_eq!(n.label(), Some("Create New Folder"));
}

#[test]
fn tab_onto_the_list_then_down_selects_its_first_entry() {
    let mut d = multi(DlgMode::Folder, false);
    let key = |d: &mut FileDlg, k| d.key(R, k, None, Mods::default());
    while d.focus != Focus::Shell {
        key(&mut d, form::Key::Tab { back: false });
    }
    assert!(
        d.shell.selection.set.is_empty(),
        "Folder mode starts with nothing selected"
    );
    key(&mut d, form::Key::Down);
    assert_eq!(d.shell.selection.single(), Some(0), "Down selects sub");
}

/// The file list rings its focused entry while it holds the dialog's keyboard, landing on the
/// first entry when none is focused, and shows no ring once the keyboard moves on.
#[test]
fn the_file_list_rings_its_focused_entry_only_while_it_holds_the_keyboard() {
    let t = text();
    let cs = ColorScheme::default();
    let shot = |d: &FileDlg| {
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        d.draw(&mut c, &t, &classic_paint(&cs, 1), R, 11);
        c
    };
    let list = |d: &FileDlg| d.layout(&t, 11, R, &d.drawn.0.get()).shell.frame;
    let same = |a: &Canvas, b: &Canvas, r: Rect| {
        (r.y..r.bottom()).all(|y| (r.x..r.right()).all(|x| a.get(x, y) == b.get(x, y)))
    };
    let mut d = sample();
    d.set_listing(folder(
        1,
        None,
        vec![dir("Shared Documents"), file("a.txt")],
    ));
    d.shell.selection = Default::default();
    let before = shot(&d);
    d.focus = Focus::Shell;
    assert!(d.hold_list_keys());
    assert_eq!(d.shell.selection.focus, Some(0), "on the first entry");
    assert!(d.shell.selection.set.is_empty(), "left unselected");
    let held = shot(&d);
    assert!(!same(&before, &held, list(&d)), "the first entry is ringed");

    d.select_named("Shared Documents");
    let picked = shot(&d);
    d.key(R, form::Key::Tab { back: false }, None, Mods::default());
    assert_ne!(d.focus, Focus::Shell);
    assert!(d.hold_list_keys());
    let away = shot(&d);
    assert!(
        !same(&picked, &away, list(&d)),
        "the picked entry loses its ring with the keyboard"
    );
    assert!(!d.hold_list_keys(), "nothing left to change");
}

/// The file list greys its selection while another control of the dialog holds the keyboard,
/// from the first draw on, and fills it with the highlight once the list takes the keyboard.
#[test]
fn the_file_list_greys_its_selection_while_it_lacks_the_keyboard() {
    let t = text();
    let cs = ColorScheme::default();
    let lit = |d: &FileDlg| {
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        d.draw(&mut c, &t, &classic_paint(&cs, 1), R, 11);
        let r = d.layout(&t, 11, R, &d.drawn.0.get()).shell.frame;
        (r.y..r.bottom())
            .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
            .filter(|&(x, y)| c.get(x, y) == cs.hilight.argb())
            .count()
    };
    let mut d = sample();
    d.set_listing(folder(1, None, vec![file("a.txt")]));
    assert!(d.select_named("a.txt"));
    assert_eq!(d.focus, Focus::FileName);
    assert_eq!(lit(&d), 0, "grey while File name holds the keyboard");
    d.focus = Focus::Shell;
    assert!(d.hold_list_keys());
    assert!(lit(&d) > 0, "lit while the list holds the keyboard");
    d.focus = Focus::FileName;
    assert!(d.hold_list_keys());
    assert_eq!(lit(&d), 0, "grey again once File name takes the keyboard");
}

/// The file list greys its selection while the dialog's window lacks the keyboard, even with the
/// list holding the dialog's keyboard, and fills it again once the window takes the keyboard back.
#[test]
fn the_file_list_greys_its_selection_while_its_window_lacks_the_keyboard() {
    let t = text();
    let cs = ColorScheme::default();
    let lit = |d: &FileDlg| {
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        d.draw(&mut c, &t, &classic_paint(&cs, 1), R, 11);
        let r = d.layout(&t, 11, R, &d.drawn.0.get()).shell.frame;
        (r.y..r.bottom())
            .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
            .filter(|&(x, y)| c.get(x, y) == cs.hilight.argb())
            .count()
    };
    let mut d = sample();
    d.set_listing(folder(1, None, vec![file("a.txt")]));
    assert!(d.select_named("a.txt"));
    d.focus = Focus::Shell;
    assert!(d.hold_list_keys());
    assert!(lit(&d) > 0, "lit while the list holds the keyboard");
    d.set_keyboard(false);
    assert!(d.hold_list_keys());
    assert_eq!(lit(&d), 0, "grey while another window has the keyboard");
    assert!(!d.shell.focus_ring, "and no focus rectangle");
    d.set_keyboard(true);
    assert!(d.hold_list_keys());
    assert!(lit(&d) > 0, "lit again once the window takes the keyboard");
    assert!(d.shell.focus_ring);
}

#[test]
fn a_listing_that_lands_while_the_list_holds_the_keyboard_rings_its_first_entry() {
    let mut d = multi(DlgMode::Folder, false);
    d.focus = Focus::Shell;
    d.hold_list_keys();
    d.set_listing(folder(2, Some(1), vec![dir("one"), dir("two")]));
    assert_eq!(d.shell.selection.focus, Some(0), "on the first entry");
    assert!(d.shell.selection.set.is_empty(), "left unselected");
    assert!(d.shell.focus_ring);
    assert!(
        !d.hold_list_keys(),
        "nothing left for the next input to change"
    );
}

#[test]
fn a_blink_redraws_only_while_a_field_of_the_dialog_with_the_keyboard_has_a_caret() {
    let mut d = with_extra();
    let form = form::Form::new(vec![
        form::Item::check("check", FIELD_X, EXTRA_Y, "Open read-only"),
        form::Item::edit("edit", Rect::new(FIELD_X, EXTRA_Y + 20, 60, 14), "90", true),
    ]);
    d.set_extra(form, EXTRA_H);
    let blinks = |d: &mut FileDlg| matches!(d.blink(), Event::Redraw);
    assert_eq!(d.focus, Focus::FileName);
    assert!(blinks(&mut d));
    d.set_keyboard(false);
    assert!(!blinks(&mut d), "the window lacks the keyboard");
    d.set_keyboard(true);
    d.focus = Focus::Shell;
    assert!(!blinks(&mut d), "the file list");
    d.focus = Focus::Extra;
    for (id, caret) in [("check", false), ("edit", true)] {
        d.extra_mut().expect("the rows").focus_id(id);
        assert_eq!(blinks(&mut d), caret, "{id}");
    }

    let shown = |d: &FileDlg, on| {
        let mut c = Canvas::new(d.client().0 as u32, d.client().1 as u32);
        c.set_caret_on(on);
        let r = c.bounds();
        d.draw(
            &mut c,
            &text(),
            &classic_paint(&ColorScheme::default(), 1),
            r,
            11,
        );
        c
    };
    assert!(
        shown(&d, true) != shown(&d, false),
        "the extra field's caret"
    );
}
