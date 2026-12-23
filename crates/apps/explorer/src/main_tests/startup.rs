use super::*;

#[test]
fn the_command_line_takes_a_place() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let here = Place::Folder(dir.path().to_path_buf());
    let args = |a: &[&std::ffi::OsStr]| parse_args(a.iter().map(|s| s.to_os_string())).place;
    assert_eq!(args(&[]), Place::Home);
    assert_eq!(args(&[dir.path().as_os_str()]), here);
    assert_eq!(args(&["Computer".as_ref()]), Place::Computer);
    assert_eq!(args(&["Recycle Bin".as_ref()]), Place::RecycleBin);
    assert_eq!(args(&["My Computer".as_ref()]), Place::Home);
    assert_eq!(args(&["network".as_ref()]), Place::network());
    assert_eq!(args(&["computer:".as_ref()]), Place::Computer);
    assert_eq!(args(&["computer:///".as_ref()]), Place::Computer);
    assert_eq!(args(&["trash:".as_ref()]), Place::RecycleBin);
    assert_eq!(args(&["network:///".as_ref()]), Place::network());
    let start = parse_args(["SMB://nas/public".into()]);
    assert_eq!(
        start.place,
        Place::Computer,
        "a server address opens Computer"
    );
    assert_eq!(start.connect.as_deref(), Some("smb://nas/public"));
}

#[test]
fn a_start_naming_a_place_raises_its_window_and_a_new_window_does_not() {
    let raises = |a: &[&str]| read_start(a.iter().map(|s| s.into()).collect()).1;
    assert!(raises(&["/srv"]));
    assert!(raises(&["Recycle Bin"]));
    assert!(!raises(&[]), "a bare start opens a window");
    assert!(!raises(&[NEW_WINDOW, "/srv"]));
    assert!(!raises(&["--select", "/srv/a"]));
    assert!(!raises(&["--search", "/srv"]));
    assert!(!raises(&["smb://nas/public"]));
    assert!(!raises(&["--bogus"]), "an argument naming no place");
    assert!(!raises(&["--select", "relative"]));
    assert!(
        !raises(&["--tabs=0;details:/srv"]),
        "two restored windows on one place both open"
    );
    let (start, _) = read_start(vec![NEW_WINDOW.into(), "Computer".into()]);
    assert_eq!(start.place, Place::Computer);
}

#[test]
fn select_opens_the_folder_on_the_entry() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for i in 0..60 {
        std::fs::write(dir.path().join(format!("f{i:02}.txt")), "x").expect("write");
    }
    let last = dir.path().join("f59.txt");
    let args = |a: &[&std::ffi::OsStr]| parse_args(a.iter().map(|s| s.to_os_string()));
    let start = args(&["--select".as_ref(), last.as_os_str()]);
    assert_eq!(start.place, Place::Folder(dir.path().to_path_buf()));
    assert_eq!(start.select, std::slice::from_ref(&last));
    assert_eq!(
        args(&["--select".as_ref(), "f59.txt".as_ref()]),
        Start {
            place: Place::Home,
            dir: None,
            select: Vec::new(),
            alone: None,
            connect: None,
            search: None,
            tabs: None,
        }
    );

    let mut ctx = test_ctx();
    let mut app = Lazy {
        start,
        inner: None,
        units: TextUnits::ONE,
    };
    let _ = app.event(MAIN, Event::Resized, &mut ctx);
    let ex = app.inner.as_mut().expect("the window");
    let i = ex.index_of(&last).expect("listed");
    assert_eq!(ex.sv.selection.set.iter().copied().collect::<Vec<_>>(), [i]);
    assert_eq!(ex.sv.selection.focus, Some(i));
    let lay = ex.layout(&ctx);
    let sl = ex.view_layout(lay.view, &ctx);
    let cell = sl.cells[i];
    assert!(
        cell.y >= sl.body.y && cell.bottom() <= sl.body.bottom(),
        "{cell:?} inside {:?}",
        sl.body
    );
}

/// A command-line folder whose check has not answered opens the window there at once; a late
/// "missing" sends it Home with nothing to go back to, even when the folder's watch finds it
/// missing first.
#[test]
fn a_start_folder_answering_late_opens_the_window_at_once() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let gone = dir.path().join("gone");
    let mut ctx = test_ctx();
    let start = parse_args([gone.clone().into_os_string()]);
    assert_eq!(start.dir.as_deref(), Some(gone.as_path()));
    let (answer, gate) = std::sync::mpsc::channel::<()>();

    let opened = std::time::Instant::now();
    let mut ex = Explorer::open(
        start,
        move |d| {
            gate.recv_timeout(std::time::Duration::from_secs(20)).ok();
            d.is_dir()
        },
        test_explorer,
        &mut ctx,
    );
    assert!(
        opened.elapsed() < std::time::Duration::from_secs(10),
        "the window opens before the folder answers"
    );
    assert_eq!(ex.place, Place::Folder(gone.clone()));

    wake_until(&mut ex, &mut ctx, |ex| {
        ex.watch.as_ref().is_some_and(|w| w.added())
    });
    let _ = ex.wake(&mut ctx);
    assert_eq!(
        ex.place,
        Place::Folder(gone),
        "the watch finding it missing waits for the check"
    );

    answer.send(()).expect("send");
    wake_until(&mut ex, &mut ctx, |ex| ex.place == Place::Home);
    assert_eq!(ex.place, Place::Home);
    assert!(!ex.history.can_back());
}

#[test]
fn a_start_folder_that_answers_opens_there_and_selects_its_entry() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let file = dir.path().join("a.txt");
    std::fs::write(&file, "x").expect("write");
    let mut ctx = test_ctx();
    let open = |a: &[&std::ffi::OsStr], ctx: &mut Ctx| {
        let start = parse_args(a.iter().map(|s| s.to_os_string()));
        Explorer::open(start, |d| d.is_dir(), test_explorer, ctx)
    };

    let ex = open(&["--select".as_ref(), file.as_os_str()], &mut ctx);
    assert_eq!(ex.place, Place::Folder(dir.path().to_path_buf()));
    let i = ex.index_of(&file).expect("listed");
    assert_eq!(ex.sv.selection.set.iter().copied().collect::<Vec<_>>(), [i]);

    let missing = open(&[dir.path().join("gone").as_os_str()], &mut ctx);
    assert_eq!(missing.place, Place::Home);
    assert!(missing.checking.is_none());
}

#[test]
fn search_opens_its_folder_with_the_keyboard_in_the_search_field() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let start = parse_args([
        std::ffi::OsString::from("--search"),
        dir.path().as_os_str().to_os_string(),
    ]);
    let place = Place::Folder(dir.path().to_path_buf());
    let searching = format!("Search in {}", place.title());
    let unopened = Lazy {
        start: start.clone(),
        inner: None,
        units: TextUnits::ONE,
    };
    assert_eq!(unopened.title(), searching, "the window maps titled so");
    let mut ctx = test_ctx();
    let mut ex = Explorer::open(start, |d| d.is_dir(), test_explorer, &mut ctx);
    assert_eq!(ex.place, place);
    assert_eq!(ex.focus, Focus::Search);
    assert_eq!(ex.view_name(), searching);
    ex.run(Command::Refresh, &mut ctx);
    assert_eq!(ex.view_name(), searching, "a refresh keeps the title");
    ex.run(Command::GoTo(Place::Computer), &mut ctx);
    ex.run(Command::GoTo(place.clone()), &mut ctx);
    assert_eq!(ex.view_name(), place.title(), "another place ends it");

    let start = parse_args([
        std::ffi::OsString::from("--search"),
        dir.path().as_os_str().to_os_string(),
    ]);
    let mut ex = Explorer::open(start, |d| d.is_dir(), test_explorer, &mut ctx);
    ex.run(Command::NewTab, &mut ctx);
    assert_eq!(ex.view_name(), place.title(), "a new tab is a plain folder");

    let plain = parse_args([dir.path().as_os_str().to_os_string()]);
    let ex = Explorer::open(plain, |d| d.is_dir(), test_explorer, &mut ctx);
    assert_ne!(ex.focus, Focus::Search, "without --search the view has it");
    assert_eq!(ex.view_name(), place.title());
}

#[test]
fn select_takes_every_entry_in_the_first_ones_folder() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    for f in [&a, &b] {
        std::fs::write(f, "x").expect("write");
    }
    let elsewhere = std::env::temp_dir().join("c.txt");
    let args = [
        std::ffi::OsString::from("--select"),
        b.clone().into(),
        a.clone().into(),
        elsewhere.into(),
    ];
    let start = parse_args(args);
    assert_eq!(start.select, [b.clone(), a.clone()]);

    let mut ctx = test_ctx();
    let ex = Explorer::open(start, |d| d.is_dir(), test_explorer, &mut ctx);
    let (ia, ib) = (ex.index_of(&a).expect("a"), ex.index_of(&b).expect("b"));
    let mut picked: Vec<usize> = ex.sv.selection.set.iter().copied().collect();
    picked.sort();
    assert_eq!(picked, [ia.min(ib), ia.max(ib)]);
    assert_eq!(
        ex.sv.selection.focus,
        Some(ib),
        "the first named entry has the focus"
    );
}

#[test]
fn properties_shows_the_sheet_alone_and_ends_with_it() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let file = dir.path().join("a.txt");
    std::fs::write(&file, "x").expect("write");
    let start = parse_args([
        std::ffi::OsString::from("--properties"),
        file.clone().into(),
    ]);
    assert_eq!(start.alone, Some(Alone::Properties(vec![file.clone()])));
    let mut app = Lazy {
        start,
        inner: None,
        units: TextUnits::ONE,
    };
    assert!(repriseapp::Extended::hidden(&app), "no folder window");

    let mut ctx = test_ctx();
    let _ = app.event(MAIN, Event::Wake, &mut ctx);
    assert!(
        app.children().iter().any(|c| c.id == PROPS),
        "the sheet is up"
    );
    let reply = app.event(PROPS, Event::CloseRequest, &mut ctx);
    assert!(reply.quit, "closing the sheet ends the process");
}

#[test]
fn properties_of_several_paths_shows_the_combined_sheet() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    for f in [&a, &b] {
        std::fs::write(f, "x").expect("write");
    }
    let gone = dir.path().join("gone.txt");
    let sheet_of = |paths: &[&PathBuf]| {
        let args = std::iter::once("--properties".into()).chain(paths.iter().map(|p| p.into()));
        let mut app = Lazy {
            start: parse_args(args.collect::<Vec<std::ffi::OsString>>()),
            inner: None,
            units: TextUnits::ONE,
        };
        let mut ctx = test_ctx();
        let _ = app.event(MAIN, Event::Wake, &mut ctx);
        let props = app.inner.and_then(|ex| ex.props).expect("the sheet is up");
        (props.set.map(|s| s.paths), props.info.path)
    };
    assert_eq!(sheet_of(&[&b, &a]).0, Some(vec![b.clone(), a.clone()]));
    assert_eq!(
        sheet_of(&[&a, &gone]),
        (None, a.clone()),
        "one path that reads gets its own sheet"
    );
}

#[test]
fn bin_properties_shows_recycle_bin_properties_alone_and_ends_with_it() {
    let start = parse_args([std::ffi::OsString::from("--bin-properties")]);
    assert_eq!(start.alone, Some(Alone::BinProperties));
    assert_eq!(start.place, Place::RecycleBin);
    let mut app = Lazy {
        start,
        inner: None,
        units: TextUnits::ONE,
    };
    assert!(repriseapp::Extended::hidden(&app), "no folder window");

    let mut ctx = test_ctx();
    let _ = app.event(MAIN, Event::Wake, &mut ctx);
    let ex = app.inner.as_mut().expect("the explorer");
    wake_until(ex, &mut ctx, |ex| ex.bin_props.is_some());
    let ids: Vec<WinId> = app.children().iter().map(|c| c.id).collect();
    assert_eq!(ids, [crate::bin_props::BIN_PROPS], "the sheet alone");
    let icon = repriseapp::Extended::window_icon(&app, crate::bin_props::BIN_PROPS);
    assert!(
        matches!(icon, Some("user-trash" | "user-trash-full")),
        "the sheet wears the bin, not the program's folder: {icon:?}"
    );
    let reply = app.event(crate::bin_props::BIN_PROPS, Event::CloseRequest, &mut ctx);
    assert!(reply.quit, "closing the sheet ends the process");
}

#[test]
fn open_with_shows_the_chooser_alone_and_ends_with_it() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let file = dir.path().join("a.txt");
    std::fs::write(&file, "x").expect("write");
    let start = parse_args([std::ffi::OsString::from("--open-with"), file.clone().into()]);
    assert_eq!(start.alone, Some(Alone::OpenWith(file.clone())));
    let mut app = Lazy {
        start,
        inner: None,
        units: TextUnits::ONE,
    };
    assert!(repriseapp::Extended::hidden(&app), "no folder window");

    let mut ctx = test_ctx();
    let _ = app.event(MAIN, Event::Wake, &mut ctx);
    assert!(
        app.children()
            .iter()
            .any(|c| c.id == crate::dialogs::DIALOG),
        "the chooser is up"
    );
    let reply = app.event(crate::dialogs::DIALOG, Event::CloseRequest, &mut ctx);
    assert!(reply.quit, "closing the chooser ends the process");
}

/// The start `flag` on `file` with no folder window, its first event given.
fn started_on(flag: &str, file: &std::path::Path, ctx: &mut Ctx) -> Lazy {
    let mut app = Lazy {
        start: parse_args([std::ffi::OsString::from(flag), file.into()]),
        inner: None,
        units: TextUnits::ONE,
    };
    assert!(repriseapp::Extended::hidden(&app), "no folder window");
    let reply = app.event(MAIN, Event::Wake, ctx);
    assert!(!reply.quit && reply.handoffs == 0, "it waits for the file");
    app
}

/// A 64-bit ELF file with a squashfs image after its headers, or `magic` in its place.
fn appimage_in(dir: &std::path::Path, magic: &[u8; 4], mode: u32) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let mut bytes = vec![0u8; 64];
    bytes[..6].copy_from_slice(b"\x7fELF\x02\x01");
    bytes[0x28] = 64;
    bytes.extend(magic);
    let file = dir.join("tool.AppImage");
    std::fs::write(&file, bytes).expect("write");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).expect("chmod");
    file
}

#[test]
fn an_appimage_start_asks_as_a_double_click_does_and_cancel_runs_nothing() {
    use reprisefs::appimage::RUN_FLAG;
    use reprisekit::controls::form;
    for (mode, buttons) in [
        (0o755, ["&Run", "Cancel"]),
        (0o644, ["&Allow and Run", "Cancel"]),
    ] {
        let dir = tempfile::tempdir().expect("a temp dir");
        let file = appimage_in(dir.path(), b"hsqs", mode);
        let mut ctx = test_ctx();
        let mut app = started_on(RUN_FLAG, &file, &mut ctx);
        let ex = app.inner.as_mut().expect("the explorer");
        wake_until(ex, &mut ctx, |ex| ex.dialog().is_some());
        let Some(crate::dialogs::Dialog::Confirm(c)) = ex.dialog() else {
            panic!("the question is up");
        };
        assert!(c.script.is_some(), "the run question");
        assert_eq!(c.buttons(), buttons, "{mode:o}");
        let reply = ex.dialog_outcome(form::Event::Default, &mut ctx);
        assert_eq!(reply.handoffs, 0, "Enter runs nothing");
        assert!(ex.launches.is_empty() && ex.opening.is_empty());
        let reply = app.event(MAIN, Event::Wake, &mut ctx);
        assert!(reply.quit, "the process ends with its question");
        let left = std::os::unix::fs::PermissionsExt::mode(
            &std::fs::metadata(&file).expect("stat").permissions(),
        );
        assert_eq!(left & 0o777, mode, "the file is as it was");
    }
}

#[test]
fn an_appimage_goes_to_the_start_menu_with_no_folder_window_and_no_other_file_does() {
    use reprisefs::appimage::{ADD_FLAG, in_start_menu};
    for (magic, added) in [(b"hsqs", true), (b"none", false)] {
        let dir = tempfile::tempdir().expect("a temp dir");
        let file = appimage_in(dir.path(), magic, 0o644);
        let mut ctx = test_ctx();
        let mut app = started_on(ADD_FLAG, &file, &mut ctx);
        let ex = app.inner.as_mut().expect("the explorer");
        wake_until(ex, &mut ctx, |ex| ex.dialog().is_some());
        assert_eq!(in_start_menu(&file), added, "{magic:?}");
        let reply = app.event(crate::dialogs::DIALOG, Event::CloseRequest, &mut ctx);
        assert!(reply.quit, "closing the box ends the process");
    }
}

#[test]
fn a_start_menu_entrys_file_is_named_and_drawn_as_its_entry() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let apps_dir = dir.path().join("applications");
    std::fs::create_dir_all(apps_dir.join("org")).expect("mkdir");
    let calc = apps_dir.join("org/calc.desktop");
    std::fs::write(&calc, "[Desktop Entry]\nName=Calculator\nExec=calc\n").expect("write");
    let entry = |id: &str, name: &str| reprisefs::apps::AppEntry {
        plain_name: None,
        name: name.into(),
        exec_line: "x".into(),
        terminal: false,
        id: id.parse().unwrap(),
        icon: Some("accessories-calculator".into()),
        startup_wm_class: None,
        categories: Vec::new(),
        mime_types: Vec::new(),
        shown: true,
        path: None,
        actions: Vec::new(),
        dbus_activatable: false,
        origin: None,
        added_from: None,
    };
    let apps = [
        entry("calc.desktop", "Other"),
        entry("org-calc.desktop", "Calculator"),
    ];
    let dirs = [apps_dir.clone()];
    let found = crate::props_host::menu_entry_in(&calc, &apps, &dirs).map(|e| e.name.as_str());
    assert_eq!(found, Some("Calculator"));
    let elsewhere = dir.path().join("calc.desktop");
    std::fs::write(&elsewhere, "x").expect("write");
    assert!(crate::props_host::menu_entry_in(&elsewhere, &apps, &dirs).is_none());
}

#[test]
fn the_file_jobs_read_their_arguments_or_fall_back_to_a_folder_window() {
    let alone = |args: &[&str]| parse_args(args.iter().map(std::ffi::OsString::from)).alone;
    assert_eq!(
        alone(&["--put", "move", "/t", "--", "/a", "/b"]),
        Some(Alone::Put {
            op: DropOp::Move,
            target: PathBuf::from("/t"),
            sources: vec![PathBuf::from("/a"), PathBuf::from("/b")],
        })
    );
    assert_eq!(
        alone(&["--put", "link", "/t", "--", "/a"]).map(|a| matches!(
            a,
            Alone::Put {
                op: DropOp::Shortcut,
                ..
            }
        )),
        Some(true)
    );
    for bad in [
        &["--put", "copy", "t", "--", "/a"][..],
        &["--put", "copy", "/t", "/a"],
        &["--put", "copy", "/t", "--"],
        &["--put", "paste", "/t", "--", "/a"],
        &["--delete"],
        &["--zip", "a.txt"],
        &["--appimage-run"],
        &["--appimage-run", "a.AppImage"],
        &["--appimage-run", "/d/a.AppImage", "/d/b.AppImage"],
        &["--appimage-add", "a.AppImage"],
        &["--print"],
        &["--print", "/d/a.jpg", "b.jpg"],
        &["--play"],
        &["--enqueue", "a.mp3"],
        &["--rotate", "cw"],
        &["--rotate", "left", "/d/a.jpg"],
        &["--rotate", "cw", "a.jpg"],
        &["--extract", "here"],
        &["--extract", "beside", "/a.zip"],
        &["--extract", "to", "a.zip"],
        &["--add-to-zip", "a.zip", "--", "/a"],
        &["--add-to-zip", "/a.zip", "/a"],
        &["--zip-password", "add", "a.zip"],
        &["--zip-password", "lock", "/a.zip"],
        &["--zip-password", "add", "/a.zip", "/b.zip"],
    ] {
        assert_eq!(alone(bad), None, "{bad:?}");
    }
    assert_eq!(
        alone(&["--rotate", "ccw", "/d/a.jpg"]),
        Some(Alone::Rotate {
            paths: vec![PathBuf::from("/d/a.jpg")],
            cw: false
        })
    );
    for (word, enqueue) in [("--play", false), ("--enqueue", true)] {
        let paths = vec![PathBuf::from("/d/a.mp3"), PathBuf::from("/d/b.mp3")];
        assert_eq!(
            alone(&[word, "/d/a.mp3", "/d/b.mp3"]),
            Some(Alone::Play { paths, enqueue })
        );
    }
    use reprisefs::extract::ExtractAt;
    for (word, at) in [
        ("all", ExtractAt::All),
        ("here", ExtractAt::Here),
        ("to", ExtractAt::Folder),
    ] {
        assert_eq!(
            alone(&["--extract", word, "/d/a.zip"]),
            Some(Alone::Extract(at, vec![PathBuf::from("/d/a.zip")]))
        );
    }
    assert_eq!(
        alone(&["--delete", "--erase", "/d/a.txt"]),
        Some(Alone::Delete {
            paths: vec![PathBuf::from("/d/a.txt")],
            erase: true,
        })
    );
    assert_eq!(
        alone(&["--delete", "/d/a.txt"]),
        Some(Alone::Delete {
            paths: vec![PathBuf::from("/d/a.txt")],
            erase: false,
        })
    );
    assert_eq!(alone(&["--empty-bin"]), Some(Alone::EmptyBin));
    let tool = || PathBuf::from("/d/a.AppImage");
    assert_eq!(
        alone(&["--appimage-run", "/d/a.AppImage"]),
        Some(Alone::RunAppImage(tool()))
    );
    assert_eq!(
        alone(&["--appimage-add", "/d/a.AppImage"]),
        Some(Alone::AddAppImage(tool()))
    );
    use reprisefs::zipwrite::Rekey;
    for (word, rekey) in [
        ("add", Rekey::Add),
        ("remove", Rekey::Remove),
        ("change", Rekey::Change),
    ] {
        assert_eq!(
            alone(&["--zip-password", word, "/d/a.zip"]),
            Some(Alone::ZipPassword(rekey, PathBuf::from("/d/a.zip")))
        );
    }
    assert_eq!(
        alone(&["--zip", "/d/a.txt"]),
        Some(Alone::Zip(vec![PathBuf::from("/d/a.txt")]))
    );
    assert_eq!(
        alone(&["--print", "/d/a.jpg"]),
        Some(Alone::Print(vec![PathBuf::from("/d/a.jpg")]))
    );
    assert_eq!(
        alone(&["--add-to-zip", "/d/a.zip", "--", "/s/b.txt"]),
        Some(Alone::AddToZip {
            zip: PathBuf::from("/d/a.zip"),
            sources: vec![PathBuf::from("/s/b.txt")],
        })
    );
    let start = parse_args(["--put", "copy", "/t", "--", "/a"].map(std::ffi::OsString::from));
    assert_eq!(start.place, Place::Folder(PathBuf::from("/t")));
}

#[test]
fn a_folder_window_reopens_at_its_place() {
    use repriseapp::Extended;
    let dir = tempfile::tempdir().expect("a temp dir");
    let server = Place::Network("smb://nas".into());
    for (place, back) in [
        (Place::Folder(dir.path().to_path_buf()), None),
        (Place::Computer, None),
        (Place::RecycleBin, None),
        (Place::network(), None),
        (server, Some(Place::network())),
    ] {
        let arg = reopen_arg(&place).expect("an argument");
        let reopened = parse_args([arg.into()]).place;
        assert_eq!(reopened, back.unwrap_or(place));
    }
    let lazy = |args: &[&str]| Lazy {
        start: parse_args(args.iter().map(std::ffi::OsString::from)),
        inner: None,
        units: TextUnits::ONE,
    };
    let arg = lazy(&["Computer"]).reopen(MAIN).expect("an argument");
    assert!(arg.starts_with("--tabs=0;"), "{arg}");
    let (start, raises) = read_start(vec![arg.into()]);
    assert_eq!(start.place, Place::Computer);
    assert!(!raises, "a restored window opens its own");
    assert_eq!(
        lazy(&["--bin-properties"]).reopen(MAIN),
        None,
        "a sheet alone"
    );
}

#[test]
fn a_window_of_tabs_reopens_each_tab_in_its_view_on_the_one_it_showed() {
    use repriseapp::Extended;
    use shellview::Mode;
    let dir = tempfile::tempdir().expect("a temp dir");
    let [one, two, three] = ["one", "two", "three"].map(|n| dir.path().join(n));
    for d in [&one, &two, &three] {
        std::fs::create_dir(d).expect("mkdir");
    }
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(one.clone()), &mut ctx);
    ex.run(Command::Mode(Mode::Details), &mut ctx);
    for (folder, mode) in [(&two, Mode::List), (&three, Mode::Icons)] {
        ex.run(Command::NewTab, &mut ctx);
        ex.go(Place::Folder(folder.clone()), &mut ctx);
        ex.run(Command::Mode(mode), &mut ctx);
    }
    ex.run(Command::NextTab { back: true }, &mut ctx);
    let arg = ex.restored().arg().expect("an argument");
    assert!(arg.starts_with("--tabs=1;"), "{arg}");

    let mut app = Lazy {
        start: parse_args([arg.clone().into()]),
        inner: None,
        units: TextUnits::ONE,
    };
    assert_eq!(app.reopen(MAIN).as_deref(), Some(arg.as_str()));
    let _ = app.event(MAIN, Event::Resized, &mut ctx);
    let ex = app.inner.as_mut().expect("the window");
    assert_eq!(ex.tabs.strip.labels, ["one", "two", "three"]);
    assert_eq!(ex.tabs.strip.open, 1);
    assert_eq!(ex.place, Place::Folder(two.clone()));
    assert_eq!(ex.sv.mode, Mode::List);
    let modes: Vec<Mode> = ex.restored().list.iter().map(|t| t.1).collect();
    assert_eq!(modes, [Mode::Details, Mode::List, Mode::Icons]);
    assert_eq!(app.reopen(MAIN).as_deref(), Some(arg.as_str()));

    let ex = app.inner.as_mut().expect("the window");
    ex.run(Command::NextTab { back: false }, &mut ctx);
    assert_eq!(ex.place, Place::Folder(three));
    assert_eq!(ex.sv.mode, Mode::Icons);
    ex.run(Command::CloseTab, &mut ctx);
    ex.run(Command::CloseTab, &mut ctx);
    assert_eq!(
        app.reopen(MAIN),
        Some(format!("--tabs=0;details:{}", one.display())),
        "one tab left is still a tabs argument"
    );
}

#[test]
fn a_plain_folder_argument_reopens_one_tab() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let start = parse_args([dir.path().as_os_str().to_os_string()]);
    assert_eq!(start.tabs, None);
    let mut ctx = test_ctx();
    let mut app = Lazy {
        start,
        inner: None,
        units: TextUnits::ONE,
    };
    let _ = app.event(MAIN, Event::Resized, &mut ctx);
    let ex = app.inner.as_ref().expect("the window");
    assert_eq!(ex.tabs.list.len(), 1);
    assert_eq!(ex.place, Place::Folder(dir.path().to_path_buf()));
}

#[test]
fn tab_places_with_semicolons_and_percents_round_trip() {
    use shellview::Mode;
    let tabs = tabs::Restored {
        list: vec![
            (Place::Folder("/a;b%3B;".into()), Mode::Tiles),
            (Place::Folder("/c%25d".into()), Mode::Thumbnails),
            (Place::Computer, Mode::Details),
            (Place::RecycleBin, Mode::List),
        ],
        open: 3,
    };
    let arg = tabs.arg().expect("an argument");
    assert_eq!(tabs::Restored::parse(&arg), Some(tabs));
    let one = parse_args(["--tabs=0;details:/a".into()]);
    assert_eq!(one.place, Place::Folder("/a".into()));
    assert_eq!(one.tabs.map(|t| t.list.len()), Some(1));
}

#[test]
fn tabs_past_1024_bytes_drop_from_the_end_and_the_shown_one_stays() {
    use shellview::Mode;
    let long = |c: &str| Place::Folder(format!("/{}", c.repeat(400)).into());
    let tabs = |open| tabs::Restored {
        list: vec![
            (long("a"), Mode::List),
            (long("b"), Mode::List),
            (long("c"), Mode::List),
        ],
        open,
    };
    let kept = |open| {
        let arg = tabs(open).arg().expect("an argument");
        assert!(arg.len() <= 1024, "{} bytes", arg.len());
        let r = tabs::Restored::parse(&arg).expect("tabs");
        (r.list.into_iter().map(|t| t.0).collect::<Vec<_>>(), r.open)
    };
    assert_eq!(kept(0), (vec![long("a"), long("b")], 0));
    assert_eq!(kept(2), (vec![long("a"), long("c")], 1));
    let wide = tabs::Restored {
        list: vec![
            (long("a"), Mode::List),
            (
                Place::Folder(format!("/{}", "b".repeat(1100)).into()),
                Mode::List,
            ),
        ],
        open: 0,
    };
    assert_eq!(
        wide.arg(),
        Some(format!("--tabs=0;list:/{}", "a".repeat(400)))
    );
    let lone = |list: Vec<(Place, Mode)>| tabs::Restored { list, open: 0 }.arg();
    let deep = Place::Folder(format!("/{}", "c".repeat(1100)).into());
    let deep_arg = Some(format!("--tabs=0;list:/{}", "c".repeat(1100)));
    assert_eq!(
        lone(vec![(deep.clone(), Mode::List)]),
        deep_arg,
        "a lone tab past the limit"
    );
    assert_eq!(
        lone(vec![(deep, Mode::List), (long("a"), Mode::List)]),
        deep_arg,
        "the shown tab alone, when even it is past the limit"
    );
}

#[test]
fn globs_taken_in_the_first_windows_wait_list_its_start_folder_once() {
    let mut ctx = test_ctx();
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !place::globs_landed() {
        assert!(std::time::Instant::now() < until, "the globs read lands");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // A process's first window asks whether the read landed before its wait takes it.
    (ex.globs, ex.globs_landed) = (place::globs(), false);
    std::fs::write(dir.path().join("b.txt"), "1").expect("write");
    assert!(!ex.land_globs(&mut ctx), "the window holds the read");
    assert!(ex.globs_landed, "the read is taken");
    assert!(ex.reading.is_none(), "no read starts");
    assert_eq!(ex.items.len(), 1, "the start folder is not listed again");
}
