use super::*;

#[test]
fn a_type_label_carries_its_pattern_in_parentheses() {
    assert_eq!(type_pattern("Text Documents (*.txt)"), Some("*.txt"));
    assert_eq!(type_pattern("All Files (*.*)"), Some("*.*"));
    assert_eq!(type_pattern("Background Files (*.bmp;*.png) "), Some("*.bmp;*.png"));
    assert_eq!(type_pattern("Programs"), None);
    assert_eq!(type_pattern("Notes (draft)"), None, "no wildcard, no pattern");
}

#[test]
fn a_pattern_keeps_names_any_of_its_globs_match() {
    assert!(pattern_keeps("*.txt", "notes.TXT"));
    assert!(!pattern_keeps("*.txt", "bash"));
    assert!(pattern_keeps("*.txt; *.log", "boot.log"));
    assert!(pattern_keeps("*.*", "bash"), "*.* keeps a name without a dot");
    assert!(pattern_keeps("*", "bash"));
    assert!(pattern_keeps("b?sh", "bash"));
    assert!(!pattern_keeps("", "bash"));
}

#[test]
fn the_picked_type_gives_its_pattern() {
    let mut d = FileDlg::new(
        Fields {
            title: "Open".into(),
            accept_label: "Open".into(),
            filters: vec!["Text Documents (*.txt)".into(), "All Files (*.*)".into()],
            mode: DlgMode::Open,
        },
        vec![],
    );
    assert_eq!(d.picked_pattern().as_deref(), Some("*.txt"));
    d.set_filter(1);
    assert_eq!(d.picked_pattern().as_deref(), Some("*.*"));
}

#[test]
fn a_typed_pattern_filters_instead_of_accepting() {
    let mut d = multi(DlgMode::Open, false);
    d.type_file_name("*");
    match d.key(R, form::Key::Enter, None, Mods::default()) {
        Event::Wildcard { dir, name } => assert_eq!((dir.as_str(), name.as_str()), ("", "*")),
        e => panic!("expected Wildcard, got {e:?}"),
    }
    d.apply_wildcard("*");
    assert_eq!(d.wildcard(), Some("*"));
    assert_eq!(d.file_name(), "*");
    d.type_file_name("/etc/*.conf");
    let name = match d.click(R, Some(Hit::Accept), Mods::default()) {
        Event::Wildcard { dir, name } => {
            assert_eq!((dir.as_str(), name.as_str()), ("/etc/", "/etc/*.conf"));
            name
        }
        e => panic!("expected Wildcard, got {e:?}"),
    };
    assert_eq!(d.wildcard(), Some("*"), "the old filter until applied");
    assert_eq!(d.file_name(), "/etc/*.conf", "the field as typed");
    d.apply_wildcard(&name);
    assert_eq!(d.wildcard(), Some("*.conf"));
    assert_eq!(d.file_name(), "*.conf", "the field keeps the pattern alone");
    d.type_file_name("/e*/a.txt");
    assert!(
        matches!(d.key(R, form::Key::Enter, None, Mods::default()), Event::Accept(_)),
        "a pattern in the folder part is a name"
    );
}

#[test]
fn picking_a_type_drops_the_typed_pattern() {
    let mut d = multi(DlgMode::Open, false);
    d.type_file_name("*.txt");
    d.apply_wildcard("*.txt");
    assert_eq!(d.wildcard(), Some("*.txt"));
    d.key(R, form::Key::Tab { back: false }, None, Mods::default());
    assert!(matches!(d.key(R, form::Key::Down, None, Mods::default()), Event::FilterChanged(1)));
    assert_eq!(d.wildcard(), None);
    let last = d.key(R, form::Key::Down, None, Mods::default());
    assert!(matches!(last, Event::Redraw | Event::None), "got {last:?} on the last type");
}

#[test]
fn a_listed_name_a_name_to_save_and_a_folders_take_no_pattern() {
    let mut d = multi(DlgMode::Open, false);
    d.set_listing(folder(2, None, vec![file("why?.txt")]));
    d.type_file_name("why?.txt");
    assert!(matches!(d.key(R, form::Key::Enter, None, Mods::default()), Event::Accept(_)));
    assert_eq!(d.wildcard(), None);
    for (mode, typed) in [(DlgMode::Folder, "*"), (DlgMode::Save, "What now?")] {
        let mut d = multi(mode, false);
        d.type_file_name(typed);
        match d.key(R, form::Key::Enter, None, Mods::default()) {
            Event::Accept(names) => assert_eq!(names, [typed]),
            e => panic!("expected Accept, got {e:?} for {typed}"),
        }
    }
}

#[test]
fn many_filters_open_a_list_no_taller_than_the_room_over_the_field() {
    let filters: Vec<String> = (0..40).map(|i| format!("Type {i}")).collect();
    let mut d = FileDlg::new(
        Fields { title: "Open".into(), accept_label: "Open".into(), filters, mode: DlgMode::Open },
        vec![],
    );
    d.click(R, Some(Hit::FileType(combo::Hit::Drop)), Mods::default());
    let l = d.layout(&text(), 11, R, &ControlMetrics::CLASSIC).filetype;
    assert!(l.list.height <= l.field.y, "{:?}", l.list);
}

#[test]
fn an_open_filter_list_takes_clicks_over_the_choice_rows() {
    let mut d = with_extra();
    let (w, h) = d.client();
    let big = Rect::new(0, 0, w, h);
    d.click(big, Some(Hit::FileType(combo::Hit::Drop)), Mods::default());
    let list = d.layout(&text(), 11, big, &ControlMetrics::CLASSIC).filetype.list;
    let row1 = list.y + 1 + d.filetype.row_h(&ControlMetrics::CLASSIC) + 2;
    assert!(row1 > EXTRA_Y, "the second row lies over the extra rows");
    let hit = d.hit(&text(), 11, big, list.x + 20, row1);
    assert_eq!(hit, Some(Hit::FileType(combo::Hit::Row(1))));
    let ev = d.motion(&text(), 11, big, list.x + 20, row1);
    assert!(matches!(ev, Event::Redraw), "got {ev:?}");
    assert_eq!(d.filetype.open, Some(1));
}

#[test]
fn set_filter_picks_the_row_and_clamps() {
    let mut d = multi(DlgMode::Open, false);
    d.set_filter(1);
    assert_eq!(d.filter(), 1);
    d.set_filter(9);
    assert_eq!(d.filter(), 1, "clamped to the last row");
}

#[test]
fn a_pattern_gives_its_first_plain_globs_extension() {
    let ext = |p: &str| pattern_ext(p);
    assert_eq!(ext("*.txt").as_deref(), Some("txt"));
    assert_eq!(ext("*.*"), None);
    assert_eq!(ext("*"), None);
    assert_eq!(ext("*.tar.gz"), None);
    assert_eq!(ext("*.html;*.htm").as_deref(), Some("html"));
    assert_eq!(ext("*;*.*;*.htm").as_deref(), Some("htm"));
    assert_eq!(ext("*.[hH][tT][mM][lL]").as_deref(), Some("html"));
    assert_eq!(ext("*.[ch]"), None, "a class of two letters names no one extension");
    assert_eq!(ext("*.d/x"), None, "a separator would name a path");
    assert_eq!(ext("*.d\\x"), None, "a separator would name a path");
    assert_eq!(ext("*.d/x;*.txt").as_deref(), Some("txt"));
}

#[test]
fn save_adds_the_types_extension_to_a_bare_unquoted_name() {
    use std::path::PathBuf;
    let mut d = FileDlg::new(
        Fields {
            title: "Save As".into(),
            accept_label: "Save".into(),
            filters: vec!["Text Documents (*.txt)".into(), "All Files (*.*)".into()],
            mode: DlgMode::Save,
        },
        vec![],
    );
    let picked = |name: &str| PathBuf::from("/home/u").join(name);
    d.set_file_name("notes");
    assert_eq!(d.with_type_ext(picked("notes")), picked("notes.txt"));
    d.set_file_name("notes.md");
    assert_eq!(d.with_type_ext(picked("notes.md")), picked("notes.md"));
    d.type_file_name("\"notes\"");
    assert_eq!(d.with_type_ext(picked("notes")), picked("notes"), "a quoted name is kept as typed");
    d.set_filter(1);
    d.set_file_name("notes");
    assert_eq!(d.with_type_ext(picked("notes")), picked("notes"), "All Files adds nothing");
}

#[test]
fn save_adds_the_types_extension_to_a_typed_name_whose_last_dot_starts_none() {
    use std::path::PathBuf;
    let mut d = multi(DlgMode::Save, false);
    d.set_type_patterns(vec!["*.txt".into(), "*.txt".into()]);
    let saved = |d: &FileDlg| {
        let path = d.with_type_ext(PathBuf::from("/home/u").join(d.file_name()));
        path.file_name().unwrap().to_str().unwrap().to_string()
    };
    for (typed, want) in [
        ("Notes 2026.12.24", "Notes 2026.12.24.txt"),
        ("Report v1.2 final", "Report v1.2 final.txt"),
        ("Meeting 9.30", "Meeting 9.30.txt"),
        ("notes.md", "notes.md"),
        ("a.7z", "a.7z"),
        ("photo.jpg ", "photo.jpg "),
        ("foo.", "foo.txt"),
        ("foo. ", "foo.txt"),
    ] {
        d.type_file_name(typed);
        assert_eq!(saved(&d), want);
    }
    assert!(d.set_dropped_names(&["/var/log/syslog.1".into()]));
    assert_eq!(saved(&d), "syslog.1", "a dropped path stays");
    d.type_file_name("/var/log/syslog.2");
    assert_eq!(saved(&d), "syslog.2.txt", "a typed path is a typed name");
    d.set_file_name("syslog.1");
    assert_eq!(saved(&d), "syslog.1", "the host's name stays");
    d.set_listing(folder(2, None, vec![file("backup.2026")]));
    d.type_file_name("backup.2026");
    assert_eq!(saved(&d), "backup.2026", "a listed name stays");
    for (pattern, typed, want) in [
        ("*.1", "foo.1", "foo.1"),
        ("*.1", "foo.1 ", "foo.1 "),
        ("*.1", "foo.2", "foo.2.1"),
        ("*.log;*.log.*", "app.log.1", "app.log.1"),
        ("*.txt;*", "notes", "notes.txt"),
    ] {
        d.set_type_patterns(vec![pattern.into(), pattern.into()]);
        d.type_file_name(typed);
        assert_eq!(saved(&d), want, "{typed} under {pattern}");
    }
}

#[test]
fn the_name_and_the_type_follow_each_other_under_a_hosts_plain_labels() {
    let mut d = FileDlg::new(
        Fields {
            title: "Save As".into(),
            accept_label: "Save".into(),
            filters: vec!["PNG image".into(), "JPEG image".into(), "Scans".into()],
            mode: DlgMode::Save,
        },
        vec![],
    );
    d.set_file_name("b.png");
    d.set_type_patterns(vec!["*.[pP][nN][gG]".into(), "*.[jJ][pP][gG]".into(), String::new()]);
    d.focus = Focus::FileType;
    assert!(matches!(d.key(R, form::Key::Down, None, Mods::default()), Event::FilterChanged(1)));
    assert_eq!(d.file_name(), "b.jpg");
    d.focus = Focus::FileName;
    d.filename.select_all();
    let typed = form::Key::Edit(EditKey::Insert("x.png".into()));
    let ev = d.key(R, typed, None, Mods::default());
    assert!(matches!(ev, Event::FilterChanged(0)), "{ev:?}");
    d.set_filter(2);
    d.type_file_name("y.jpg");
    assert_eq!(d.filter(), 2, "a type without globs may keep the name");
}

#[test]
fn save_adds_the_first_extension_of_a_type_with_several_globs() {
    use std::path::PathBuf;
    let mut d = FileDlg::new(
        Fields {
            title: "Save As".into(),
            accept_label: "Save".into(),
            filters: vec!["Web Page (*.html;*.htm)".into(), "Web Page, complete".into()],
            mode: DlgMode::Save,
        },
        vec![],
    );
    let picked = |name: &str| PathBuf::from("/home/u").join(name);
    d.set_file_name("page");
    assert_eq!(d.with_type_ext(picked("page")), picked("page.html"));
    d.set_type_patterns(vec![String::new(), "*.[hH][tT][mM];*.[hH][tT][mM][lL]".into()]);
    assert_eq!(
        d.with_type_ext(picked("page")),
        picked("page"),
        "a row the host gave no globs adds nothing"
    );
    d.set_filter(1);
    assert_eq!(
        d.with_type_ext(picked("page")),
        picked("page.htm"),
        "a host's globs stand for a label without them"
    );
    d.set_type_patterns(vec![String::new(), "*.d/x".into()]);
    assert_eq!(d.with_type_ext(picked("page")), picked("page"), "a glob with a separator");
}

fn pictures_save() -> FileDlg {
    let mut d = FileDlg::new(
        Fields {
            title: "Save As".into(),
            accept_label: "Save".into(),
            filters: vec![
                "PNG (*.png)".into(),
                "JPEG (*.jpg;*.jpeg;*.jpe)".into(),
                "Bitmap (*.bmp;*.dib)".into(),
                "All Files (*.*)".into(),
            ],
            mode: DlgMode::Save,
        },
        vec![],
    );
    d.set_file_name("b-dark.png");
    d
}

#[test]
fn picking_another_type_in_save_gives_the_name_its_extension() {
    let mut d = pictures_save();
    d.focus = Focus::FileType;
    assert!(matches!(d.key(R, form::Key::Down, None, Mods::default()), Event::FilterChanged(1)));
    assert_eq!(d.file_name(), "b-dark.jpg");
    d.key(R, form::Key::Down, None, Mods::default());
    assert_eq!(d.file_name(), "b-dark.bmp");
    d.key(R, form::Key::Down, None, Mods::default());
    assert_eq!(d.file_name(), "b-dark.bmp", "All Files names no extension");
    d.set_file_name("notes.txt");
    d.key(R, form::Key::Up, None, Mods::default());
    assert_eq!(d.file_name(), "notes.txt", "an extension no type names stays");
}

#[test]
fn a_typed_extension_in_save_picks_its_type() {
    let mut d = pictures_save();
    assert_eq!(d.filter(), 0);
    d.set_file_name("x-test.jpeg");
    assert_eq!(d.filter(), 1);
    d.set_file_name("x-test");
    d.focus = Focus::FileName;
    let edit = |k| form::Key::Edit(k);
    d.key(R, edit(EditKey::End { select: false }), None, Mods::default());
    let mut last = Event::None;
    for c in ".png".chars() {
        last = d.key(R, edit(EditKey::Insert(c.into())), None, Mods::default());
    }
    assert_eq!(d.file_name(), "x-test.png");
    assert_eq!(d.filter(), 0);
    assert!(matches!(last, Event::FilterChanged(0)), "{last:?}");
    d.set_filter(3);
    d.key(R, edit(EditKey::Insert("x".into())), None, Mods::default());
    assert_eq!(d.filter(), 3, "All Files keeps any name");
}

#[test]
fn the_extra_rows_grey_on_the_types_they_do_not_apply_to() {
    let mut d = pictures_save();
    d.set_extra(
        form::Form::new(vec![form::Item::new(
            "quality",
            Rect::new(0, 0, 80, 20),
            form::Control::Combo(combo::Combo::new(&["Best", "Small"], 0, 2)),
        )]),
        28,
    );
    d.set_extra_types(vec![1]);
    let on = |d: &FileDlg| match &d.extra().unwrap().items[0].control {
        form::Control::Combo(c) => c.enabled,
        _ => unreachable!(),
    };
    assert!(!on(&d), "greyed under PNG");
    d.focus = Focus::FileType;
    d.key(R, form::Key::Down, None, Mods::default());
    assert!(on(&d), "enabled under JPEG");
    d.set_filter(2);
    assert!(!on(&d), "greyed under Bitmap");
}

#[test]
fn extra_rows_a_host_greyed_stay_greyed_across_a_type_change() {
    let mut d = pictures_save();
    let mut row = form::Form::new(vec![form::Item::new(
        "encoding",
        Rect::new(0, 0, 80, 20),
        form::Control::Combo(combo::Combo::new(&["UTF-8", "UTF-16"], 0, 2)),
    )]);
    row.set_enabled("encoding", false);
    d.set_extra(row, 28);
    d.focus = Focus::FileType;
    d.key(R, form::Key::Down, None, Mods::default());
    d.set_filter(3);
    let on = match &d.extra().unwrap().items[0].control {
        form::Control::Combo(c) => c.enabled,
        _ => unreachable!(),
    };
    assert!(!on, "Encoding stays greyed");
}

#[test]
fn a_filter_set_after_the_name_holds_until_the_name_changes() {
    let mut d = pictures_save();
    d.set_filter(1);
    assert_eq!((d.filter(), d.file_name()), (1, "b-dark.png"));
    d.focus = Focus::FileName;
    d.key(R, form::Key::Tab { back: false }, None, Mods::default());
    d.key(R, form::Key::Tab { back: true }, None, Mods::default());
    assert_eq!(d.filter(), 1, "input that leaves File name alone keeps the type");
    d.key(R, form::Key::Edit(EditKey::End { select: false }), None, Mods::default());
    d.key(R, form::Key::Edit(EditKey::Backspace { word: false }), None, Mods::default());
    d.key(R, form::Key::Edit(EditKey::Insert("g".into())), None, Mods::default());
    assert_eq!(d.filter(), 0, "an edit of the name moves it");
}

#[test]
fn a_type_picked_again_puts_back_the_extension_the_name_had() {
    let mut d = pictures_save();
    d.set_file_name("a.jpeg");
    assert_eq!(d.filter(), 1);
    d.focus = Focus::FileType;
    d.key(R, form::Key::Up, None, Mods::default());
    assert_eq!(d.file_name(), "a.png");
    d.key(R, form::Key::Down, None, Mods::default());
    assert_eq!(d.file_name(), "a.jpeg");
    d.key(R, form::Key::Down, None, Mods::default());
    d.key(R, form::Key::Up, None, Mods::default());
    assert_eq!(d.file_name(), "a.jpeg");
}

#[test]
fn a_relist_for_a_type_the_name_moved_to_keeps_the_name_being_typed() {
    let mut d = pictures_save();
    d.set_listing(folder(1, None, vec![file("a.png")]));
    d.set_file_name("bc");
    d.focus = Focus::FileName;
    let key = |d: &mut FileDlg, k| d.key(R, form::Key::Edit(k), None, Mods::default());
    key(&mut d, EditKey::End { select: false });
    let mut last = Event::None;
    for c in ".jpe".chars() {
        last = key(&mut d, EditKey::Insert(c.into()));
    }
    assert!(matches!(last, Event::FilterChanged(1)), "{last:?}");
    d.set_listing(folder(1, None, vec![]));
    key(&mut d, EditKey::Insert("g".into()));
    assert_eq!(d.file_name(), "bc.jpeg");
}

#[test]
fn a_pasted_or_dropped_name_in_save_picks_its_type() {
    let mut d = pictures_save();
    d.focus = Focus::FileName;
    d.ask_paste();
    assert!(d.paste("photo.jpg"));
    assert_eq!(d.filter(), 1, "a pasted name picks JPEG");

    let (t, px) = (text(), Theme::default().fonts.size_px);
    let f = d.layout(&t, px, R, &d.drawn.controls.get()).filename;
    let end = f.x + widgets::FIELD_PAD + t.measure("photo.jpg", false, px) + 4;
    d.set_file_name("photo");
    assert!(d.drag_over(&t, px, R, end, f.y + 5));
    assert!(drop_line(&mut d, &t, px, ".bmp"));
    assert_eq!(d.file_name(), "photo.bmp");
    assert_eq!(d.filter(), 2, "dropped text picks Bitmap");
}

/// Types `name` into File name, over a folder that holds `names` (folders end in `/`).
fn type_over(d: &mut FileDlg, name: &str, names: &[&str]) {
    use crate::controls::pathcomplete::Entry;
    d.focus = Focus::FileName;
    for c in name.chars() {
        d.key(R, form::Key::Edit(EditKey::Insert(c.into())), None, Mods::default());
    }
    let (pc, field) = d.completion();
    let want = pc.take_want().expect("it asks for the folder");
    let entry = |n: &&str| Entry { name: n.trim_end_matches('/').into(), dir: n.ends_with('/') };
    pc.set_listing(field, &want, names.iter().map(entry).collect());
}

#[test]
fn only_a_completion_that_was_taken_counts_as_typed() {
    use form::Key;
    let edit = |ek| Key::Edit(ek);
    let right = edit(EditKey::Right { word: false, select: false });
    let steps: [(&str, &[Key], &str); 6] = [
        ("phot", &[], "phot"),
        ("phot", &[Key::Escape], "phot"),
        ("phot", &[right], "photo.jpg"),
        ("phot", &[Key::Tab { back: false }], "photo.jpg"),
        ("phot", &[Key::Down, Key::Enter], "photo.jpg"),
        // The folder's own name, which its entering takes out of the field.
        ("ol", &[Key::Escape, edit(EditKey::Insert("d".into()))], ""),
    ];
    for (name, keys, after) in steps {
        let mut d = multi(DlgMode::Open, false);
        type_over(&mut d, name, &["old/", "photo.jpg"]);
        assert_ne!(d.file_name(), name, "a tail shows");
        assert!(d.writes_name(&EditKey::Backspace { word: false }), "which Backspace takes back");
        for k in keys {
            d.key(R, k.clone(), None, Mods::default());
        }
        d.enter(900, "old");
        assert_eq!(d.file_name(), after, "{name}, {keys:?}");
    }
}

#[test]
fn a_name_to_save_is_the_typed_one_beside_files_that_start_with_it() {
    let there = ["Letter to Mum 2.jpg", "Letter to Mum.pdf"];
    for (filter, offered, name) in [
        (0, &[][..], "Letter to Mum.png"),
        (1, &there[..1], "Letter to Mum.jpg"),
        (3, &there, "Letter to Mum"),
    ] {
        let mut d = pictures_save();
        d.set_file_name("");
        d.set_filter(filter);
        type_over(&mut d, "Letter to Mum", &there);
        assert_eq!(d.completion().0.list.rows(), offered, "filter {filter}");
        match d.key(R, form::Key::Enter, None, Mods::default()) {
            Event::Accept(names) => assert_eq!(names, ["Letter to Mum"]),
            e => panic!("expected Accept, got {e:?}"),
        }
        assert_eq!(d.with_type_ext("Letter to Mum".into()), std::path::Path::new(name));
    }
}
