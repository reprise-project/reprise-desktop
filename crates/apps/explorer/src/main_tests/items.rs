use super::*;

#[test]
fn ascending_puts_folders_first_and_descending_reverses_it_all() {
    let items = [
        item("zeta", true, 0, "File Folder", Some(10)),
        item("b.txt", false, 300, "Text Document", Some(30)),
        item("A.txt", false, 100, "Text Document", Some(20)),
        item("c.bin", false, 200, "BIN File", Some(40)),
    ];
    let order = |col: usize, asc: bool| {
        crate::place::sort_order(
            &items,
            shellview::details_fields()[col],
            asc,
            &Default::default(),
            &Default::default(),
        )
        .into_iter()
        .map(|i| items[i].name.clone())
        .collect::<Vec<_>>()
    };
    assert_eq!(order(0, true), ["zeta", "A.txt", "b.txt", "c.bin"]);
    assert_eq!(order(0, false), ["c.bin", "b.txt", "A.txt", "zeta"]);
    assert_eq!(order(1, true), ["zeta", "A.txt", "c.bin", "b.txt"]);
    assert_eq!(order(1, false), ["b.txt", "c.bin", "A.txt", "zeta"]);
    assert_eq!(order(2, true), ["zeta", "c.bin", "A.txt", "b.txt"]);
    assert_eq!(order(3, true), ["zeta", "A.txt", "b.txt", "c.bin"]);
    assert_eq!(order(3, false), ["c.bin", "b.txt", "A.txt", "zeta"]);
}

#[test]
fn a_symlink_to_a_folder_sorts_among_the_files() {
    let link = Item {
        is_link: true,
        broken_link: false,
        ..item("b link", true, 7, "Shortcut", Some(5))
    };
    let items = [
        item("c", false, 1, "Text Document", Some(30)),
        link,
        item("a", false, 1, "Text Document", Some(20)),
        item("mfolder", true, 0, "File Folder", Some(10)),
    ];
    let order = |col: usize| {
        crate::place::sort_order(
            &items,
            shellview::details_fields()[col],
            true,
            &Default::default(),
            &Default::default(),
        )
        .into_iter()
        .map(|i| items[i].name.as_str())
        .collect::<Vec<_>>()
    };
    assert_eq!(order(0), ["mfolder", "a", "b link", "c"], "Name");
    assert_eq!(order(1), ["mfolder", "a", "c", "b link"], "Size");
    assert_eq!(order(2), ["mfolder", "b link", "a", "c"], "Type");
    assert_eq!(order(3), ["mfolder", "b link", "a", "c"], "Date Modified");
}

#[test]
fn a_symlink_to_a_folder_lists_as_a_file_and_opens_the_folder() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(dir.path().join("mfolder")).expect("mkdir");
    std::fs::write(dir.path().join("a.txt"), "x").expect("write");
    std::os::unix::fs::symlink("mfolder", dir.path().join("b link")).expect("symlink");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let names: Vec<&str> = ex.sv.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["mfolder", "a.txt", "b link"]);
    use reprisekit::controls::listview::Rows;
    let fields = shellview::details_fields();
    let rows = shellview::DetailsRows(&ex.sv.entries, &fields);
    assert_eq!(rows.cell(0, 1), "", "a folder is not sized");
    assert_eq!(rows.cell(2, 1), "1 KB", "the link is");

    ex.sv.selection.set_only(Some(2));
    ex.open_selected(&mut ctx);
    let target = std::fs::canonicalize(dir.path().join("mfolder")).expect("canonical");
    assert_eq!(ex.place, Place::Folder(target));
}

/// Opening a symlinked folder resolves its target on a listing thread: while that read is held
/// the window stays put, and the target opens on the wake that takes the answer.
#[test]
fn a_symlinked_folders_target_is_resolved_off_the_loop() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let real = std::fs::canonicalize(dir.path()).expect("canonical");
    std::fs::create_dir(real.join("mfolder")).expect("mkdir");
    std::os::unix::fs::symlink("mfolder", real.join("b link")).expect("symlink");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(real.clone()), &mut ctx);
    let gate = Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    let i = ex
        .items
        .iter()
        .position(|it| it.name == "b link")
        .expect("the link");
    ex.sv.selection.set_only(Some(i));
    ex.open_selected(&mut ctx);
    assert_eq!(
        ex.place,
        Place::Folder(real.clone()),
        "nothing is read on the loop"
    );

    drop(closed);
    ex.held = None;
    let target = Place::Folder(real.join("mfolder"));
    wake_until(&mut ex, &mut ctx, |ex| ex.place == target);
}

#[test]
fn a_shortcut_whose_read_answers_late_puts_its_location_up_on_a_later_wake() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let real = std::fs::canonicalize(dir.path()).expect("canonical");
    std::os::unix::fs::symlink("/etc", real.join("c etc")).expect("symlink");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(real.clone()), &mut ctx);
    let gate = Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    ex.sv.selection.set_only(Some(0));
    ex.refresh_chrome(&mut ctx);
    assert_eq!(ex.status.panels[0].text, "1 object selected");

    drop(closed);
    ex.held = None;
    wake_until(&mut ex, &mut ctx, |ex| {
        ex.status.panels[0].text == "Location: /"
    });
}

#[test]
fn one_selected_shortcut_shows_its_location_in_the_status_bar() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let real = std::fs::canonicalize(dir.path()).expect("canonical");
    std::fs::create_dir(real.join("mfolder")).expect("mkdir");
    std::fs::write(real.join("a.txt"), "x").expect("write");
    std::os::unix::fs::symlink("mfolder/a.txt", real.join("b link")).expect("symlink");
    std::os::unix::fs::symlink("/etc", real.join("c etc")).expect("symlink");
    reprisefs::apps::write_launcher(
        &real.join("d.desktop"),
        "[Desktop Entry]\nType=Application\nName=d shell\nExec=/bin/sh -l\n",
    )
    .expect("write");
    reprisefs::apps::write_launcher(
        &real.join("e.desktop"),
        "[Desktop Entry]\nType=Link\nName=e web\nURL=https://example.org/\n",
    )
    .expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(real.clone()), &mut ctx);
    let mut status = |ex: &mut Explorer, sel: &[&str]| {
        ex.sv.selection.set.clear();
        for name in sel {
            let i = ex.items.iter().position(|it| it.name == *name).expect(name);
            ex.sv.selection.set.insert(i);
        }
        ex.refresh_chrome(&mut ctx);
        ex.status.panels[0].text.clone()
    };
    let mfolder = real.join("mfolder");
    assert_eq!(
        status(&mut ex, &["b link"]),
        format!("Location: {}", mfolder.display())
    );
    assert_eq!(status(&mut ex, &["c etc"]), "Location: /");
    assert_eq!(status(&mut ex, &["d.desktop"]), "Location: /bin");
    assert_eq!(status(&mut ex, &["e.desktop"]), "https://example.org/");
    assert_eq!(status(&mut ex, &["a.txt"]), "1 object selected");
    assert_eq!(status(&mut ex, &["b link", "c etc"]), "2 objects selected");
}

/// A shortcut's status text, once read, is kept for that shortcut: refreshing the chrome while it
/// stays selected reads nothing again.
#[test]
fn a_shortcuts_status_is_read_once_while_it_stays_selected() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let real = std::fs::canonicalize(dir.path()).expect("canonical");
    std::os::unix::fs::symlink("/etc", real.join("c etc")).expect("symlink");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(real.clone()), &mut ctx);
    ex.sv.selection.set_only(Some(0));
    ex.refresh_chrome(&mut ctx);
    assert_eq!(ex.status.panels[0].text, "Location: /");

    let gate = Arc::new(std::sync::RwLock::new(()));
    let _closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    ex.refresh_chrome(&mut ctx);
    assert_eq!(ex.status.panels[0].text, "Location: /", "no second read");
}

#[test]
fn a_sort_keeps_the_selection_when_its_index_moves() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let a = ex
        .items
        .iter()
        .position(|it| it.name == "a.txt")
        .expect("a.txt");
    ex.sv.selection.set_only(Some(a));

    ex.sv.sort = Some((0, false));
    ex.resort();

    let names: Vec<&str> = ex
        .sv
        .selection
        .set
        .iter()
        .map(|&i| ex.items[i].name.as_str())
        .collect();
    assert_eq!(names, ["a.txt"]);
    assert_eq!(
        ex.sv.selection.focus,
        Some(2),
        "a.txt sorts last descending"
    );
}

#[test]
fn show_in_groups_heads_the_folder_by_the_sort_column() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(dir.path().join("docs")).expect("mkdir");
    std::fs::write(dir.path().join("a.txt"), "x").expect("write");
    std::fs::write(dir.path().join("big.bin"), vec![0u8; 2 << 20]).expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.run(Command::Mode(shellview::Mode::Details), &mut ctx);
    let size = (ex.sv.fields.iter())
        .position(|f| *f == Field::Size)
        .expect("a Size column");
    ex.run(Command::Sort(size), &mut ctx);
    assert!(ex.sv.groups.is_empty(), "off until asked");
    let big = ex.index_of(&dir.path().join("big.bin")).expect("big.bin");
    ex.sv.selection.set_only(Some(big));

    ex.run(Command::ShowInGroups, &mut ctx);
    assert!(
        ex.settings.groups && ex.settings_dirty,
        "kept with the view"
    );
    let heads = |ex: &Explorer| -> Vec<(String, Vec<String>)> {
        let ends = (ex.sv.groups.iter().skip(1).map(|g| g.first)).chain([ex.items.len()]);
        (ex.sv.groups.iter().zip(ends))
            .map(|(g, end)| {
                let names = ex.items[g.first..end].iter().map(|it| it.name.clone());
                (g.title.clone(), names.collect())
            })
            .collect()
    };
    let want = |s: &[(&str, &[&str])]| -> Vec<(String, Vec<String>)> {
        (s.iter())
            .map(|(t, n)| (t.to_string(), n.iter().map(|n| n.to_string()).collect()))
            .collect()
    };
    assert_eq!(
        heads(&ex),
        want(&[
            ("Folders", &["docs"]),
            ("Tiny", &["a.txt"]),
            ("Medium", &["big.bin"])
        ])
    );
    let selected: Vec<&str> = (ex.sv.selection.set.iter())
        .map(|&i| ex.items[i].name.as_str())
        .collect();
    assert_eq!(selected, ["big.bin"], "the selection follows its item");
    assert_eq!(ex.menu_state().groups, (true, true));
    let asc = ex.sv.sort.expect("sorted by Size").1;
    assert_eq!(
        ex.sort_arg(),
        Some(Field::Size.sort_arg(asc)),
        "the Image Viewer takes the sort of a grouped view"
    );

    ex.run(Command::Mode(shellview::Mode::List), &mut ctx);
    assert_eq!(heads(&ex).len(), 3, "List keeps the groups");
    assert_eq!(ex.menu_state().groups, (true, true), "and the row");

    ex.run(Command::ShowInGroups, &mut ctx);
    assert!(ex.sv.groups.is_empty() && !ex.settings.groups);
}

#[test]
fn each_folder_opens_on_its_own_sort_and_groups() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    for d in [&a, &b] {
        std::fs::create_dir(d).expect("mkdir");
        std::fs::write(d.join("x.txt"), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(a.clone()), &mut ctx);
    ex.run(Command::Mode(shellview::Mode::Details), &mut ctx);
    let size = (ex.sv.fields.iter())
        .position(|f| *f == Field::Size)
        .expect("a Size column");
    ex.run(Command::Sort(size), &mut ctx);
    ex.run(Command::ShowInGroups, &mut ctx);
    assert_eq!((ex.sv.sort, ex.settings.groups), (Some((size, true)), true));

    ex.run(Command::GoTo(Place::Folder(b.clone())), &mut ctx);
    assert_eq!(
        (ex.sv.sort, ex.settings.groups),
        (Some((0, true)), false),
        "a folder never sorted opens on Name without groups"
    );
    assert!(ex.sv.groups.is_empty());

    ex.run(Command::GoTo(Place::Folder(a)), &mut ctx);
    assert_eq!((ex.sv.sort, ex.settings.groups), (Some((size, true)), true));
    assert!(!ex.sv.groups.is_empty(), "its groups come back");

    ex.run(Command::GoTo(Place::Computer), &mut ctx);
    assert!(
        !ex.settings.groups,
        "a place without a folder opens without groups"
    );
}

#[test]
fn each_folder_opens_in_its_own_view_and_one_never_set_in_its_kinds() {
    use shellview::Mode;
    let dir = tempfile::tempdir().expect("a temp dir");
    let [docs, music, videos] = ["docs", "Music", "Videos"].map(|n| dir.path().join(n));
    for d in [&docs, &music, &videos] {
        std::fs::create_dir(d).expect("mkdir");
        std::fs::write(d.join("x.txt"), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(docs.clone()), &mut ctx);
    (ex.roots.music, ex.roots.videos) = (vec![music.clone()], vec![videos.clone()]);
    fn go(ex: &mut Explorer, to: &std::path::Path, ctx: &mut Ctx) -> Mode {
        ex.run(Command::GoTo(Place::Folder(to.to_path_buf())), ctx);
        ex.sv.mode
    }
    assert_eq!(go(&mut ex, &videos, &mut ctx), Mode::Thumbnails);
    assert_eq!(go(&mut ex, &music, &mut ctx), Mode::Details);
    go(&mut ex, &videos, &mut ctx);
    ex.run(Command::Mode(Mode::Icons), &mut ctx);
    assert_eq!(
        go(&mut ex, &music, &mut ctx),
        Mode::Details,
        "the pick stays"
    );
    assert_eq!(go(&mut ex, &docs, &mut ctx), Mode::Tiles);
    assert_eq!(go(&mut ex, &videos, &mut ctx), Mode::Icons);
}

#[test]
fn the_details_section_follows_the_selection() {
    use crate::place::FolderKind;
    let file = item("notes.txt", false, 1260, "Text Document", None);
    let folder = item("Reports", true, 0, "File Folder", None);

    let none: Vec<&Item> = vec![];
    assert_eq!(
        window::details_text("Documents", FolderKind::System, &none, None, None, true),
        [
            ("Documents".to_string(), true),
            ("System Folder".to_string(), false)
        ]
    );
    assert_eq!(
        window::details_text("Reports", FolderKind::File, &none, None, None, true)[1],
        ("File Folder".to_string(), false)
    );
    assert_eq!(
        window::details_text("test.zip", FolderKind::Compressed, &none, None, None, true)[1],
        ("Compressed (zipped) Folder".to_string(), false)
    );

    let one = window::details_text("Documents", FolderKind::File, &[&file], None, None, true);
    let gap = (String::new(), false);
    assert_eq!(one[0], gap);
    assert_eq!(one[1], ("notes.txt".to_string(), true));
    assert_eq!(one[2], ("Text Document".to_string(), false));
    assert_eq!(one[3], gap);
    assert_eq!(one[4], ("Size: 1.24 KB".to_string(), false));
    let one = window::details_text("Documents", FolderKind::File, &[&folder], None, None, true);
    assert_eq!(one.len(), 3);
    let dated = item("a.txt", false, 0, "Text Document", Some(1_757_795_100));
    let one = window::details_text("Documents", FolderKind::File, &[&dated], None, None, true);
    assert!(one[4].0.starts_with("Date Modified: "), "{:?}", one[4]);

    let pic = item("a.png", false, 1260, "PNG Image", Some(1_757_795_100));
    let one = window::details_text(
        "Documents",
        FolderKind::File,
        &[&pic],
        Some((800, 600)),
        None,
        true,
    );
    assert_eq!(
        one[3..5],
        [gap.clone(), ("Dimensions: 800 x 600".to_string(), false)]
    );
    assert_eq!(one[6], ("Size: 1.24 KB".to_string(), false));
    assert!(one[8].0.starts_with("Date Modified: "), "{:?}", one[8]);

    let song = item("a.ogg", false, 1260, "Ogg Audio", Some(1_757_795_100));
    let media = reprisefs::media::Media {
        length: Some(std::time::Duration::from_secs(205)),
        title: Some("Song A".into()),
        album: Some("First Light".into()),
        track: Some(3),
        ..Default::default()
    };
    let one = window::details_text(
        "Music",
        FolderKind::File,
        &[&song],
        None,
        Some(&media),
        true,
    );
    let lines: Vec<&str> = (one.iter().skip(4).step_by(2))
        .map(|(l, _)| l.as_str())
        .collect();
    assert_eq!(
        lines[..4],
        [
            "Title: Song A",
            "Album: First Light",
            "Track: 3",
            "Length: 3:25"
        ]
    );
    assert!(lines[4].starts_with("Date Modified: "), "{lines:?}");
    assert_eq!(lines[5], "Size: 1.24 KB");

    let many = window::details_text(
        "Documents",
        FolderKind::File,
        &[&file, &folder, &file],
        None,
        None,
        true,
    );
    assert_eq!(many[0], ("3 items selected".to_string(), true));
    assert_eq!(many[2], ("Size: 2.47 KB".to_string(), false));
}

#[test]
fn a_shortcut_picked_while_anothers_read_is_out_is_read_once_that_one_lands() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let real = std::fs::canonicalize(dir.path()).expect("canonical");
    for d in ["m1", "m2"] {
        std::fs::create_dir(real.join(d)).expect("mkdir");
        std::fs::write(real.join(d).join("a.txt"), "x").expect("write");
    }
    std::os::unix::fs::symlink("m1/a.txt", real.join("c one")).expect("symlink");
    std::os::unix::fs::symlink("m2/a.txt", real.join("d two")).expect("symlink");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(real.clone()), &mut ctx);
    let gate = Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    let pick = |ex: &mut Explorer, ctx: &mut Ctx, name: &str| {
        let i = ex.items.iter().position(|it| it.name == name).expect(name);
        ex.sv.selection.set_only(Some(i));
        ex.refresh_chrome(ctx);
    };
    pick(&mut ex, &mut ctx, "c one");
    pick(&mut ex, &mut ctx, "d two");
    let out = ex.link_status.as_ref().map(|(at, _)| at.clone());
    assert_eq!(
        out,
        Some(real.join("c one")),
        "d two waits for c one's read"
    );

    drop(closed);
    ex.held = None;
    let want = format!("Location: {}", real.join("m2").display());
    wake_until(&mut ex, &mut ctx, |ex| ex.status.panels[0].text == want);
}
