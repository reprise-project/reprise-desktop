use super::*;
use reprisekit::pointer::Interaction;
use std::fs;
use std::time::Duration;

fn test_ctx(theme: reprisekit::theme::Theme) -> Ctx {
    Ctx::new(
        theme,
        reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default()).into(),
        reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[])),
        repriseapp::Waker::noop(),
    )
    .with_size(CLIENT)
}

fn counted(root: &Path) -> DiskUsage {
    let mut d = DiskUsage::new(root.to_path_buf());
    let waker = repriseapp::Waker::noop();
    d.trashed = Some(Poster::channel(waker.clone()));
    d.cleaned = Some(Poster::channel(waker.clone()));
    d.waker = Some(waker);
    d.rescan(root.to_path_buf());
    wait_counted(&d);
    d.sync();
    d
}

#[test]
fn a_line_over_the_list_gives_the_disks_size_and_free_space() {
    let t = tempfile::tempdir().unwrap();
    let mut d = counted(t.path());
    wake_until(&mut d, "the disk is read", |d| d.disk.get().is_some());
    d.sync();
    let line = format!("{:?}", d.form.item("disk").unwrap().control);
    assert!(line.contains(" on this disk"), "{line}");
    let size = reprisefs::props::short_size(d.disk.get().unwrap().0);
    assert!(line.contains(&format!("free of {size}")), "{line}");
    let read = d.disk.clone();
    d.rescan(t.path().to_path_buf());
    assert!(!Arc::ptr_eq(&read, &d.disk), "a new count reads it again");
}

fn names(d: &DiskUsage) -> Vec<&str> {
    d.list
        .view
        .rows
        .lines
        .iter()
        .map(|l| l.name.as_str())
        .collect()
}

fn pick(d: &mut DiskUsage, name: &str) {
    let i = names(d).iter().position(|n| *n == name).unwrap();
    d.list.view.selection.set_only(Some(i));
}

/// Whole 4 KiB blocks on every common file system, and noise, which a compressing one stores whole.
fn files(root: &Path) {
    let mut seed = 0x2545_f491_u32;
    for (name, kib) in [("video.mkv", 64), ("notes.txt", 8), ("photo.jpg", 32)] {
        let bytes: Vec<u8> = (0..kib * 1024)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed as u8
            })
            .collect();
        fs::write(root.join(name), bytes).unwrap();
    }
}

#[test]
fn opening_a_folder_goes_in_and_back_and_up_come_out() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path();
    fs::create_dir_all(r.join("a/b")).unwrap();
    fs::write(r.join("a/b/f"), vec![1u8; 8192]).unwrap();
    fs::write(r.join("g"), b"g").unwrap();
    let ctx = test_ctx(reprisekit::theme::Theme::default());
    let mut d = counted(r);
    assert_eq!(names(&d), ["a", "g"]);
    pick(&mut d, "a");
    d.open_picked(&ctx);
    assert_eq!(d.at, r.join("a"));
    assert_eq!(names(&d), ["b"]);
    pick(&mut d, "b");
    d.open_picked(&ctx);
    assert_eq!(d.at, r.join("a/b"));
    d.button("back", &ctx);
    assert_eq!(d.at, r.join("a"));
    d.button("up", &ctx);
    assert_eq!(d.at, r);
    assert_eq!(d.root, r, "inside the count: no new one");
    d.button("up", &ctx);
    assert_eq!(
        d.at,
        r.parent().unwrap(),
        "past the count's top: counted afresh"
    );
    assert_eq!(d.root, d.at);
}

/// The path line's text.
fn shown_path(d: &DiskUsage) -> PathBuf {
    match d.form.item("path").map(|i| &i.control) {
        Some(form::Control::Label { text, .. }) => text.into(),
        c => panic!("the path is a label: {c:?}"),
    }
}

fn status_line(d: &DiskUsage) -> String {
    format!("{:?}", d.form.item("status").unwrap().control)
}

/// A count of `root`, a folder of 300 more, held inside its first level until the sender goes.
fn held_count(root: &Path) -> (Scan, std::sync::mpsc::Sender<()>) {
    let (release, held) = std::sync::mpsc::channel::<()>();
    let held = std::sync::Mutex::new(held);
    let scan = Scan::start(root, 1, move || {
        let _ = held.lock().unwrap().recv();
    });
    // The listing this lock delays ends past the notify interval, so its notify holds the count.
    let t = scan.tree();
    std::thread::sleep(Duration::from_millis(200));
    drop(t);
    let until = Instant::now() + Duration::from_secs(10);
    while scan.tree().node(ROOT).children.is_empty() {
        assert!(Instant::now() < until, "the count starts");
        std::thread::sleep(Duration::from_millis(5));
    }
    (scan, release)
}

fn wait_counted(d: &DiskUsage) {
    let until = Instant::now() + Duration::from_secs(10);
    while !d.scan.as_ref().unwrap().done() {
        assert!(Instant::now() < until, "the count ends");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_refreshed_subfolder_shows_no_rows_until_the_count_reaches_it() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path();
    let sub = r.join("a/b/c");
    fs::create_dir_all(sub.join("target")).unwrap();
    fs::create_dir(r.join("target")).unwrap();
    for i in 0..300 {
        fs::create_dir(r.join(format!("wide{i}"))).unwrap();
    }
    let ctx = test_ctx(reprisekit::theme::Theme::default());
    let mut d = counted(r);
    d.go(sub.clone(), true);
    d.sync();
    pick(&mut d, "target");
    d.button("refresh", &ctx);
    let (scan, release) = held_count(r);
    d.scan = Some(scan);
    d.list.view.rows.lines.clear();
    d.sync();
    assert!(names(&d).is_empty(), "{:?}", names(&d));
    assert_eq!(d.picked_path(), None);
    assert_eq!(shown_path(&d), sub);
    assert!(
        status_line(&d).contains("Counting... "),
        "{}",
        status_line(&d)
    );

    drop(release);
    wait_counted(&d);
    d.sync();
    assert_eq!((shown_path(&d), names(&d)), (sub.clone(), vec!["target"]));
    pick(&mut d, "target");
    assert_eq!(d.picked_path(), Some(sub.join("target")));
}

#[test]
fn a_subfolder_gone_after_a_count_gives_way_to_the_nearest_folder_left() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path();
    fs::create_dir_all(r.join("a/b/target")).unwrap();
    fs::create_dir(r.join("target")).unwrap();
    fs::write(r.join("a/left"), b"l").unwrap();
    let ctx = test_ctx(reprisekit::theme::Theme::default());
    let mut d = counted(r);
    d.go(r.join("a"), true);
    d.go(r.join("a/b"), true);
    d.sync();
    pick(&mut d, "target");
    fs::remove_dir_all(r.join("a/b")).unwrap();
    d.button("refresh", &ctx);
    wait_counted(&d);
    d.sync();
    assert_eq!(d.at, r.join("a"));
    assert_eq!(shown_path(&d), r.join("a"));
    assert_eq!(names(&d), ["left"]);
    assert_eq!(d.picked_path(), None);
    d.button("back", &ctx);
    assert_eq!(d.at, r, "Back leaves the folder shown");
}

fn press(d: &mut DiskUsage, ctx: &mut Ctx, (x, y): (i32, i32)) -> Reply {
    let ev = PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time: 0,
        mods: Default::default(),
    };
    d.event(MAIN, Event::Pointer(ev), ctx)
}

fn release(d: &mut DiskUsage, ctx: &mut Ctx, (x, y): (i32, i32)) -> Reply {
    let ev = PointerInput::Release {
        x,
        y,
        button: BTN_LEFT,
        mods: Default::default(),
    };
    d.event(MAIN, Event::Pointer(ev), ctx)
}

fn centre(r: Rect) -> (i32, i32) {
    (r.x + r.width / 2, r.y + r.height / 2)
}

#[test]
fn a_top_button_acts_on_its_release_and_not_when_let_go_off_it() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path();
    fs::create_dir_all(r.join("a/b")).unwrap();
    let mut d = counted(r);
    let mut ctx = test_ctx(reprisekit::interfaces::theme_for(
        reprisekit::interface::Interface::Classic,
    ));
    pick(&mut d, "a");
    d.open_picked(&ctx);
    d.draw_main(&mut Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32), &ctx);
    let up = centre(d.form.rect("up").unwrap());
    let back = centre(d.form.rect("back").unwrap());
    let list = centre(d.list_rect(&ctx));

    press(&mut d, &mut ctx, up);
    let off = PointerInput::Motion {
        x: list.0,
        y: list.1,
    };
    d.event(MAIN, Event::Pointer(off), &mut ctx);
    release(&mut d, &mut ctx, list);
    assert_eq!(d.at, r.join("a"), "Up let go over the list stays put");

    press(&mut d, &mut ctx, back);
    release(&mut d, &mut ctx, back);
    assert_eq!(d.at, r, "Back clicked goes back");
}

fn motion(d: &mut DiskUsage, ctx: &mut Ctx, (x, y): (i32, i32)) -> Reply {
    d.event(MAIN, Event::Pointer(PointerInput::Motion { x, y }), ctx)
}

#[test]
fn a_pointer_click_on_a_column_title_sorts_by_it_and_a_second_flips_in_every_look() {
    use reprisekit::interface::Interface;
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let t = tempfile::tempdir().unwrap();
        files(t.path());
        let mut d = counted(t.path());
        let mut ctx = test_ctx(reprisekit::interfaces::theme_for(i));
        let r = d.list_rect(&ctx);
        let lay = d.list.layout(r, &ctx);
        let title = (lay.header.x + 4, lay.header.y + lay.header.height / 2);
        assert_eq!(
            d.list.view.hit(&lay, title.0, title.1).column(),
            Some(model::NAME)
        );
        press(&mut d, &mut ctx, title);
        assert_eq!(
            d.list.view.header.of(model::NAME),
            Interaction::Pressed,
            "{i:?}: the pressed title is held"
        );
        assert_eq!(
            names(&d),
            ["video.mkv", "photo.jpg", "notes.txt"],
            "{i:?}: the press alone sorts nothing"
        );
        assert!(release(&mut d, &mut ctx, title).redraw, "{i:?}");
        assert_eq!(names(&d), ["notes.txt", "photo.jpg", "video.mkv"], "{i:?}");
        assert_eq!(
            d.list.view.sort,
            Some((model::NAME, true)),
            "{i:?}: Name A to Z draws the rising arrow"
        );
        press(&mut d, &mut ctx, title);
        release(&mut d, &mut ctx, title);
        assert_eq!(
            names(&d),
            ["video.mkv", "photo.jpg", "notes.txt"],
            "{i:?}: a second click flips"
        );
        assert_eq!(d.list.view.sort, Some((model::NAME, false)), "{i:?}");
    }
}

#[test]
fn a_classic_title_released_off_it_or_a_divider_drag_sorts_nothing() {
    let t = tempfile::tempdir().unwrap();
    files(t.path());
    let mut d = counted(t.path());
    let mut ctx = test_ctx(reprisekit::theme::Theme::default());
    let r = d.list_rect(&ctx);
    let lay = d.list.layout(r, &ctx);
    let y = lay.header.y + lay.header.height / 2;
    let title = (lay.header.x + 4, y);
    let below = (title.0, lay.body.y + lay.body.height - 2);
    press(&mut d, &mut ctx, title);
    assert!(motion(&mut d, &mut ctx, below).redraw, "the title lifts");
    release(&mut d, &mut ctx, below);
    assert_eq!(names(&d), ["video.mkv", "photo.jpg", "notes.txt"]);

    let width = d.list.view.columns[model::NAME].width;
    let edge = (
        lay.header.x + lay.col_w(&d.list.view.columns[model::NAME]),
        y,
    );
    assert_eq!(
        d.list.view.hit(&lay, edge.0, edge.1),
        reprisekit::controls::listview::Hit::Divider(model::NAME)
    );
    press(&mut d, &mut ctx, edge);
    motion(&mut d, &mut ctx, (edge.0 + 30, y));
    release(&mut d, &mut ctx, (edge.0 + 30, y));
    assert!(
        d.list.view.columns[model::NAME].width > width,
        "the drag widens Name"
    );
    assert_eq!(names(&d), ["video.mkv", "photo.jpg", "notes.txt"]);
    assert_eq!(d.list.view.sort, Some((model::SIZE, false)));
}

#[test]
fn a_header_click_sorts_and_a_second_flips() {
    let t = tempfile::tempdir().unwrap();
    files(t.path());
    let mut d = counted(t.path());
    assert_eq!(names(&d), ["video.mkv", "photo.jpg", "notes.txt"]);
    d.sort = (Sort::Name, false);
    d.sync();
    assert_eq!(names(&d), ["notes.txt", "photo.jpg", "video.mkv"]);
    d.sort = (Sort::Size, true);
    d.sync();
    assert_eq!(names(&d), ["notes.txt", "photo.jpg", "video.mkv"]);
    let shares: Vec<f64> = d.list.view.rows.lines.iter().map(|l| l.share).collect();
    assert_eq!(shares, [8.0 / 104.0, 32.0 / 104.0, 64.0 / 104.0]);
    assert_eq!(d.list.view.rows.bar(2, SHARE), Some(64.0 / 104.0));
    assert_eq!(d.list.view.rows.bar(2, model::SIZE), None);
}

/// Held by a test while it points the process's config file at its own.
static CONFIG: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn move_to_recycle_bin_takes_the_entry_out_of_the_count() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path().join("data");
    fs::create_dir(&r).unwrap();
    files(&r);
    let config = t.path().join("config.toml");
    fs::write(&config, "[recycle_bin]\nconfirm = false\n").unwrap();
    let _config = CONFIG.lock().unwrap_or_else(|e| e.into_inner());
    reprisefs::configfile::set_path(Some(config));
    reprisefs::trash::set_home_trash(Some(t.path().join("Trash")));
    reprisefs::trash::set_mount_table(Some("/dev/null".into()));
    let mut d = counted(&r);
    let before = d.scan.as_ref().unwrap().tree().node(ROOT).size;
    pick(&mut d, "photo.jpg");
    d.ask_trash(r.join("photo.jpg"));
    assert!(d.confirm.is_empty(), "asked nothing");
    let until = Instant::now() + Duration::from_secs(10);
    while names(&d).contains(&"photo.jpg") {
        assert!(Instant::now() < until, "the move lands");
        std::thread::sleep(Duration::from_millis(5));
        d.wake();
    }
    assert!(t.path().join("Trash/files/photo.jpg").exists());
    assert!(!r.join("photo.jpg").exists());
    let after = d.scan.as_ref().unwrap().tree().node(ROOT).size;
    assert_eq!(before - after, 32 * 1024);

    fs::write(
        t.path().join("config.toml"),
        "[recycle_bin]\nconfirm = true\n",
    )
    .unwrap();
    pick(&mut d, "notes.txt");
    d.ask_trash(r.join("notes.txt"));
    wake_until(&mut d, "asks first", |d| !d.confirm.is_empty());
    let (b, path) = d.confirm.up().unwrap();
    assert_eq!(path, &r.join("notes.txt"));
    assert_eq!(
        b.fields.text,
        "Are you sure you want to send 'notes.txt' to the Recycle Bin?"
    );

    let removes = "[recycle_bin]\nremove_immediately = true\n";
    fs::write(t.path().join("config.toml"), removes).unwrap();
    let mut d = counted(&r);
    d.ask_trash(r.join("notes.txt"));
    wake_until(&mut d, "the bin refuses", |d| d.note.is_shown());
    assert!(d.confirm.is_empty(), "asked nothing");
    assert!(r.join("notes.txt").exists());
    reprisefs::configfile::set_path(None);
    reprisefs::trash::set_home_trash(None);
    reprisefs::trash::set_mount_table(None);
}

#[test]
fn a_folder_whose_name_is_not_utf8_opens_and_goes_to_the_recycle_bin() {
    use std::os::unix::ffi::OsStrExt;
    let t = tempfile::tempdir().unwrap();
    let r = t.path().join("data");
    let odd = r.join(std::ffi::OsStr::from_bytes(b"caf\xe9"));
    fs::create_dir_all(&odd).unwrap();
    fs::write(odd.join("inner"), b"i").unwrap();
    let config = t.path().join("config.toml");
    fs::write(&config, "[recycle_bin]\nconfirm = false\n").unwrap();
    let _config = CONFIG.lock().unwrap_or_else(|e| e.into_inner());
    reprisefs::configfile::set_path(Some(config));
    reprisefs::trash::set_home_trash(Some(t.path().join("Trash")));
    reprisefs::trash::set_mount_table(Some("/dev/null".into()));
    let mut ctx = test_ctx(reprisekit::theme::Theme::default());
    let mut d = counted(&r);
    pick(&mut d, "caf\u{fffd}");
    d.sync();
    assert!(d.picked().is_some(), "the pick stays on its row");
    d.open_picked(&ctx);
    assert_eq!(d.at, odd);
    assert_eq!(d.root, r, "inside the count: no new one");
    assert_eq!(names(&d), ["inner"]);

    d.button("back", &ctx);
    pick(&mut d, "caf\u{fffd}");
    d.event(MAIN, key(keysym::DELETE), &mut ctx);
    wake_until(&mut d, "the move lands", |d| {
        assert!(!d.note.is_shown(), "nothing failed");
        d.list.view.rows.lines.is_empty()
    });
    assert!(!odd.exists());
    assert_eq!(
        fs::read_dir(t.path().join("Trash/files")).unwrap().count(),
        1
    );
    reprisefs::configfile::set_path(None);
    reprisefs::trash::set_home_trash(None);
    reprisefs::trash::set_mount_table(None);
}

#[test]
fn the_question_before_the_recycle_bin_is_led_by_why_it_comes() {
    let t = tempfile::tempdir().unwrap();
    files(t.path());
    let anna = Others {
        people: vec!["Anna".into()],
        files: 1,
        ..Default::default()
    };
    let unread = "The settings cannot be read.";
    for (confirm, unread, others, lead) in [
        (false, None, anna, "This file belongs to Anna."),
        (true, Some(unread), Others::default(), unread),
    ] {
        let mut d = counted(t.path());
        let mut mode = bincap::delete_mode(confirm, &[bincap::Fate::Recycle], false);
        mode.unread = unread.map(String::from);
        let looked = Trashed::Looked {
            path: t.path().join("notes.txt"),
            kind: ConfirmKind::File,
            mode,
            others,
        };
        d.trashed.as_ref().unwrap().0.post(looked);
        d.wake();
        let (b, _) = d.confirm.up().expect("it asks");
        assert_eq!(
            b.fields.text,
            format!("{lead} Are you sure you want to send 'notes.txt' to the Recycle Bin?")
        );
    }
}

fn cleanup_places(root: &Path) -> Places {
    let cache = root.join("cache");
    fs::create_dir_all(cache.join("thumbnails/normal")).unwrap();
    fs::write(cache.join("thumbnails/normal/a.png"), vec![1u8; 8192]).unwrap();
    fs::write(cache.join("blob"), vec![1u8; 16384]).unwrap();
    let bin = root.join("Trash");
    fs::create_dir(&bin).unwrap();
    let gone = root.join("gone.txt");
    fs::write(&gone, vec![1u8; 4096]).unwrap();
    reprisefs::trash::trash_in(&bin, &gone).unwrap();
    Places {
        cache: Some(cache),
        bins: Some(reprisefs::trash::Bins::new(bin, Vec::new())),
        flatpak: None,
        flatpak_user: None,
        coredumpctl: None,
        pkexec: None,
        packages: None,
        journals: None,
        uid: std::os::unix::fs::MetadataExt::uid(&fs::metadata(root).unwrap()),
        home: Some(root.join("home")),
        kept: Vec::new(),
    }
}

fn wake_until(d: &mut DiskUsage, what: &str, done: impl Fn(&DiskUsage) -> bool) {
    let until = Instant::now() + Duration::from_secs(10);
    while !done(d) {
        assert!(Instant::now() < until, "{what}");
        std::thread::sleep(Duration::from_millis(5));
        d.wake();
    }
}

fn counted_cleanup(d: &mut DiskUsage, places: Places) {
    d.open_cleanup(places, First::Usual);
    wake_until(d, "every part is counted", |d| {
        (d.cleanup.as_ref()).is_some_and(|c| c.parts.iter().all(|(_, f)| f.is_some()))
    });
}

fn on(f: &Form, id: &str) -> bool {
    use reprisekit::controls::form::Control;
    matches!(
        f.item(id).map(|i| &i.control),
        Some(Control::Button { enabled: true, .. } | Control::Check { enabled: true, .. })
    )
}

fn key(sym: u32) -> Event {
    Event::Key(KeyInput {
        sym,
        utf8: None,
        mods: Default::default(),
        edit: None,
    })
}

#[test]
fn delete_with_ctrl_or_alt_held_asks_nothing() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path().join("data");
    fs::create_dir(&r).unwrap();
    files(&r);
    let config = t.path().join("config.toml");
    fs::write(&config, "[recycle_bin]\nconfirm = true\n").unwrap();
    let _config = CONFIG.lock().unwrap_or_else(|e| e.into_inner());
    reprisefs::configfile::set_path(Some(config));
    let mut d = counted(&r);
    let mut ctx = test_ctx(reprisekit::theme::Theme::default());
    pick(&mut d, "notes.txt");
    for sym in [keysym::DELETE, keysym::KP_DELETE] {
        for (ctrl, shift, alt, chord) in [
            (true, false, true, "Ctrl+Alt+Delete"),
            (true, false, false, "Ctrl+Delete"),
            (false, false, true, "Alt+Delete"),
            (true, true, false, "Ctrl+Shift+Delete"),
        ] {
            let mods = repriseapp::Mods { ctrl, shift, alt };
            let press = Event::Key(KeyInput {
                sym,
                utf8: None,
                mods,
                edit: None,
            });
            d.event(MAIN, press, &mut ctx);
            assert!(d.confirm.is_empty() && d.looking.is_empty(), "{chord}");
        }
    }
    d.event(MAIN, key(keysym::DELETE), &mut ctx);
    wake_until(&mut d, "a bare Delete asks", |d| !d.confirm.is_empty());
    let asked = d.confirm.up().map(|(_, p)| p.clone());
    reprisefs::configfile::set_path(None);
    assert_eq!(asked, Some(r.join("notes.txt")), "a bare Delete asks first");
}

#[test]
fn a_second_item_deleted_while_the_first_is_looked_at_is_asked_about_too() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path().join("data");
    fs::create_dir(&r).unwrap();
    files(&r);
    fs::write(r.join("more.txt"), "more").unwrap();
    let config = t.path().join("config.toml");
    fs::write(&config, "[recycle_bin]\nconfirm = true\n").unwrap();
    let _config = CONFIG.lock().unwrap_or_else(|e| e.into_inner());
    reprisefs::configfile::set_path(Some(config));
    let mut d = counted(&r);
    let mut ctx = test_ctx(reprisekit::theme::Theme::default());
    for name in ["notes.txt", "notes.txt", "more.txt"] {
        pick(&mut d, name);
        d.event(MAIN, key(keysym::DELETE), &mut ctx);
    }
    wake_until(&mut d, "every look answered", |d| d.looking.is_empty());
    reprisefs::configfile::set_path(None);
    let mut asked: Vec<PathBuf> = d.confirm.iter().map(|(_, p)| p.clone()).collect();
    asked.sort();
    assert_eq!(asked, [r.join("more.txt"), r.join("notes.txt")]);
}

#[test]
fn clean_up_removes_only_the_checked_parts_and_only_after_a_yes() {
    let t = tempfile::tempdir().unwrap();
    let data = t.path().join("data");
    fs::create_dir(&data).unwrap();
    let mut d = counted(&data);
    let cache = t.path().join("cache");
    counted_cleanup(&mut d, cleanup_places(t.path()));
    let c = d.cleanup.as_ref().unwrap();
    assert!(c.checked(Part::RecycleBin));
    assert!(c.checked(Part::Thumbnails));
    assert!(!c.checked(Part::Caches), "the caches wait for a check");
    let text = c.confirm_text();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[0],
        "Are you sure you want to permanently remove these files?"
    );
    assert!(lines[2].starts_with("Recycle Bin: "));
    let thumbs = cache.join("thumbnails");
    assert!(
        lines[3].starts_with(&format!("Thumbnails ({}): ", thumbs.display())),
        "a folder part names its folder: {}",
        lines[3]
    );
    assert_eq!(lines.len(), 4, "the caches are not named: {text}");

    d.ask_clean();
    let win = d.clean_ask.win().expect("Clean Up asks first");
    assert_eq!(repriseapp::Extended::parent(&d, win), Some(CLEANUP));
    let mut ctx = test_ctx(reprisekit::theme::Theme::default());
    d.event(win, key(keysym::RETURN), &mut ctx);
    assert!(d.clean_ask.is_empty(), "Enter answers No");
    assert!(d.cleanup.is_some(), "No goes back to Clean Up");
    assert!(cache.join("thumbnails/normal/a.png").exists());
    assert_eq!(
        fs::read_dir(t.path().join("Trash/files")).unwrap().count(),
        1
    );

    d.ask_clean();
    let parts = d.clean_ask.close().unwrap();
    let freed = parts.iter().map(|(_, f)| f.size).sum();
    d.clean_answered(parts, Some(0));
    assert!(d.cleanup.is_none() && d.cleaning);
    assert!(!on(&d.form, "cleanup"), "one removal at a time");
    wake_until(&mut d, "the removal ends", |d| !d.cleaning);
    assert_eq!(fs::read_dir(cache.join("thumbnails")).unwrap().count(), 0);
    assert_eq!(
        fs::read_dir(t.path().join("Trash/files")).unwrap().count(),
        0
    );
    assert!(cache.join("blob").exists(), "an unchecked part stays");
    assert!(!d.note.is_shown());
    let (b, _) = d.cleaned_box.up().expect("a box says what went");
    assert_eq!(
        b.fields.text,
        format!("Clean Up freed {}.", reprisefs::props::short_size(freed))
    );
}

#[test]
fn the_box_after_a_removal_names_the_parts_that_failed() {
    let t = tempfile::tempdir().unwrap();
    let data = t.path().join("data");
    fs::create_dir(&data).unwrap();
    let mut d = counted(&data);
    counted_cleanup(&mut d, cleanup_places(t.path()));
    let c = d.cleanup.as_ref().unwrap();
    let mut parts = c.picked();
    let freed = parts.iter().map(|(_, f)| f.size).sum();
    let dumps = Found {
        size: 1 << 20,
        ..Found::default()
    };
    parts.push((Part::Coredumps, dumps));
    d.clean_answered(parts, Some(0));
    wake_until(&mut d, "the removal ends", |d| !d.cleaning);
    let (b, _) = d.cleaned_box.up().expect("a box says what went");
    let text = &b.fields.text;
    let lines: Vec<&str> = text.lines().collect();
    let size = reprisefs::props::short_size(freed);
    assert_eq!(
        lines[..4],
        [
            format!("Clean Up freed {size}.").as_str(),
            "",
            "Some files could not be removed.",
            ""
        ],
        "a failed crash dump part frees nothing: {text}"
    );
    assert!(lines[4].starts_with("Crash dumps: "), "{text}");
}

#[test]
fn a_part_with_nothing_to_remove_greys_and_ok_waits_for_a_check() {
    let t = tempfile::tempdir().unwrap();
    let mut d = counted(t.path());
    fs::create_dir(t.path().join("p")).unwrap();
    let places = Places {
        cache: Some(t.path().join("no-cache")),
        coredumpctl: Some("/bin/false".into()),
        ..cleanup_places(&t.path().join("p"))
    };
    counted_cleanup(&mut d, places);
    let c = d.cleanup.as_mut().unwrap();
    assert!(c.greyed(Part::Thumbnails));
    assert!(!c.checked(Part::Thumbnails));
    c.set_checked(Part::Thumbnails, true);
    c.sync();
    assert!(!c.checked(Part::Thumbnails), "a greyed row stays unchecked");
    assert!(on(&c.form, cleanup::OK));
    c.set_checked(Part::RecycleBin, false);
    c.sync();
    assert!(!on(&c.form, cleanup::OK));
    assert!(c.picked().is_empty());
    let u = reprisekit::theme::TextUnits::new(26, 13);
    let crash_row = u.len(68 + 2 + 2 * 17 + 8);
    assert!(c.greyed(Part::Coredumps));
    assert!(
        c.point(u.len(40), crash_row, u),
        "the crash dumps' row at 200%"
    );
    assert!(
        format!("{:?}", c.form.item("about").unwrap().control).contains("The system keeps them"),
        "a greyed row still tells why"
    );
    c.sync();
    assert!(
        format!("{:?}", c.form.item("about").unwrap().control).contains("The system keeps them"),
        "a check with no focus move keeps the row pointed at"
    );
}

#[test]
fn the_parts_list_checks_rows_by_keyboard_and_describes_the_picked_one() {
    use reprisekit::access::accesskit::Role;
    let t = tempfile::tempdir().unwrap();
    let data = t.path().join("data");
    fs::create_dir(&data).unwrap();
    let mut d = counted(&data);
    counted_cleanup(&mut d, cleanup_places(t.path()));
    let mut ctx = test_ctx(reprisekit::theme::Theme::default());
    let about = |d: &DiskUsage| {
        let c = d.cleanup.as_ref().unwrap();
        format!("{:?}", c.form.item("about").unwrap().control)
    };
    assert!(about(&d).contains("Recycle Bin"), "{}", about(&d));
    let mut tree = Tree::window("Clean Up", (380, 400));
    repriseapp::Extended::access(&mut d, CLEANUP, &mut tree, &ctx);
    assert!(tree.find(Role::ListBox, "Files to remove").is_some());
    assert!(tree.find(Role::ListBoxOption, "Recycle Bin").is_some());
    d.event(CLEANUP, key(keysym::DOWN), &mut ctx);
    assert!(about(&d).contains("Small pictures"), "{}", about(&d));
    assert!(d.cleanup.as_ref().unwrap().checked(Part::Thumbnails));
    let space = Event::Key(KeyInput {
        sym: keysym::SPACE,
        utf8: Some(" ".into()),
        mods: Default::default(),
        edit: Some(reprisekit::textedit::EditKey::Insert(" ".into())),
    });
    d.event(CLEANUP, space, &mut ctx);
    let c = d.cleanup.as_ref().unwrap();
    assert!(!c.checked(Part::Thumbnails));
    assert_eq!(
        c.picked().iter().map(|(p, _)| *p).collect::<Vec<_>>(),
        [Part::RecycleBin]
    );
}

fn root_places(root: &Path, pkexec: PathBuf) -> Places {
    use reprisefs::cleanup::{Journals, Packages};
    Places {
        pkexec: Some(pkexec),
        packages: Some(Packages::Pacman {
            paccache: "/bin/false".into(),
        }),
        journals: Some(Journals {
            journalctl: "/bin/false".into(),
            folders: Vec::new(),
        }),
        ..cleanup_places(root)
    }
}

#[test]
fn parts_that_need_an_administrator_shield_ok_and_say_what_goes() {
    let t = tempfile::tempdir().unwrap();
    let mut c = Cleanup::new(
        root_places(t.path(), "/bin/false".into()),
        First::Usual,
        1,
        false,
    );
    c.admin = false;
    for part in c.places.parts() {
        let found = Found {
            size: 2048,
            removable: true,
            ..Found::default()
        };
        c.found(part, found);
    }
    let shield = |c: &Cleanup| c.form.item(cleanup::OK).unwrap().shield;
    assert!(!c.checked(Part::Packages) && !c.checked(Part::Journals));
    assert!(!shield(&c), "nothing picked needs one");
    for part in [Part::RecycleBin, Part::Thumbnails] {
        c.set_checked(part, false);
    }
    c.set_checked(Part::Packages, true);
    c.set_checked(Part::Journals, true);
    c.sync();
    assert!(shield(&c));
    assert_eq!(
        c.confirm_text(),
        "Are you sure you want to permanently remove these files?\n\n\
         Downloaded packages: 2.00 KB\n- all but the two newest versions of each package\n\
         Old system logs: 2.00 KB\n- log files begun more than 45 days ago"
    );
    assert!(c.shielded(), "the confirm box's Yes wears it too");
    c.admin = true;
    c.sync();
    assert!(!c.shielded());
    assert!(!shield(&c), "an administrator gives their own password");
}

#[test]
fn packages_an_update_needs_grey_and_say_why() {
    let t = tempfile::tempdir().unwrap();
    let mut c = Cleanup::new(
        root_places(t.path(), "/bin/false".into()),
        First::Usual,
        1,
        false,
    );
    let found = Found {
        size: 2048,
        held: true,
        ..Found::default()
    };
    c.found(Part::Packages, found);
    assert!(c.greyed(Part::Packages));
    let row = c
        .parts
        .iter()
        .position(|(p, _)| *p == Part::Packages)
        .unwrap() as i32;
    assert!(c.point(40, 68 + 2 + row * 17 + 8, TextUnits::default()));
    let about = format!("{:?}", c.form.item("about").unwrap().control);
    assert!(
        about.contains("ready to install when you restart"),
        "{about}"
    );
}

#[test]
fn a_refused_password_is_named_in_the_box_after_a_removal_and_a_dismissed_one_is_not() {
    use std::os::unix::fs::PermissionsExt;
    let refused = "echo 'Error executing command as another user: Not authorized' >&2\nexit 127";
    for (says, with_bin, last) in [
        (
            refused,
            false,
            Some("Old system logs: no administrator allowed it"),
        ),
        ("exit 126", false, None),
        ("exit 126", true, Some("Clean Up freed 4.00 KB.")),
    ] {
        let t = tempfile::tempdir().unwrap();
        let mut d = counted(t.path());
        let pkexec = t.path().join("pkexec");
        fs::write(&pkexec, format!("#!/bin/sh\n{says}\n")).unwrap();
        fs::set_permissions(&pkexec, fs::Permissions::from_mode(0o755)).unwrap();
        counted_cleanup(&mut d, root_places(t.path(), pkexec));
        let size = |size| Found {
            size,
            ..Found::default()
        };
        let mut parts = vec![(Part::Journals, size(2048))];
        parts.extend(with_bin.then(|| (Part::Thumbnails, size(4096))));
        d.clean_answered(parts, Some(0));
        wake_until(&mut d, "the removal ends", |d| !d.cleaning);
        let said = (d.cleaned_box.up()).map(|(b, _)| b.fields.text.lines().last().unwrap());
        assert_eq!(said, last, "{says}");
    }
}

/// Clean Up over a cache folder of two programs, `browser` the larger.
fn two_caches(root: &Path) -> (PathBuf, DiskUsage) {
    let data = root.join("data");
    fs::create_dir(&data).unwrap();
    let mut d = counted(&data);
    let places = cleanup_places(root);
    let cache = root.join("cache");
    fs::remove_file(cache.join("blob")).unwrap();
    for (name, kib) in [("browser", 64), ("shaders", 16)] {
        fs::create_dir(cache.join(name)).unwrap();
        fs::write(cache.join(name).join("a"), vec![1u8; kib * 1024]).unwrap();
    }
    counted_cleanup(&mut d, places);
    (cache, d)
}

#[test]
fn a_cache_named_as_the_others_is_quoted_and_a_long_name_ends_in_an_ellipsis() {
    use reprisefs::cleanup::Cache;
    let t = tempfile::tempdir().unwrap();
    let mut c = Cleanup::new(cleanup_places(t.path()), First::Usual, 1, false);
    let cache = |names: &[&str]| Cache {
        names: names.iter().map(|n| n.into()).collect(),
        size: 2048,
    };
    let caches = vec![
        cache(&["Other caches"]),
        cache(&[&"x".repeat(60)]),
        cache(&[&"y".repeat(61)]),
        cache(&["a", "b"]),
    ];
    for part in [Part::RecycleBin, Part::Thumbnails] {
        c.found(part, Found::default());
    }
    let found = Found {
        size: 8192,
        removable: true,
        caches,
        ..Found::default()
    };
    c.found(Part::Caches, found);
    toggle(&mut c, "Program caches");
    let text = c.confirm_text();
    let lines: Vec<&str> = text.lines().skip(3).collect();
    assert_eq!(
        lines,
        [
            "- 'Other caches': 2.00 KB".to_string(),
            format!("- '{}': 2.00 KB", "x".repeat(60)),
            format!("- '{}\u{2026}': 2.00 KB", "y".repeat(59)),
            "- Other caches: 2.00 KB".to_string(),
        ]
    );
}

#[test]
fn the_question_names_a_drive_whose_recycle_bin_could_not_be_read() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let mut places = cleanup_places(t.path());
    let own = t.path().join(format!("STICK/.Trash-{}", places.uid));
    fs::create_dir_all(&own).unwrap();
    let bins = places.bins.as_mut().unwrap();
    bins.mounts.push(t.path().join("STICK"));
    let shut = |mode| fs::set_permissions(&own, fs::Permissions::from_mode(mode)).unwrap();
    shut(0);
    let found = places.measure(Part::RecycleBin, &Default::default());
    shut(0o700);
    let mut c = Cleanup::new(places, First::Usual, 1, false);
    c.found(Part::RecycleBin, found);
    c.found(Part::Thumbnails, Found::default());
    let text = c.confirm_text();
    assert!(
        (text.lines())
            .any(|l| l == "The Recycle Bin of STICK could not be read, so its items stay."),
        "{text:?}"
    );
}

fn toggle(c: &mut Cleanup, label: &str) {
    let Some(form::Control::ListBox { list, .. }) =
        c.form.item_mut("parts").map(|i| &mut i.control)
    else {
        panic!("the parts list");
    };
    let i = list.items.iter().position(|t| t == label).expect(label);
    list.toggle(i);
    c.sync();
}

#[test]
fn one_programs_cache_goes_and_the_others_stay() {
    let t = tempfile::tempdir().unwrap();
    let (cache, mut d) = two_caches(t.path());
    let c = d.cleanup.as_mut().unwrap();
    for other in ["Recycle Bin", "Thumbnails", "Cache: shaders"] {
        toggle(c, other);
    }
    let text = c.confirm_text();
    let lines: Vec<&str> = text.lines().skip(2).collect();
    assert_eq!(lines.len(), 2, "{text}");
    assert!(lines[0].starts_with(&format!("Program caches ({}): ", cache.display())));
    assert!(lines[1].starts_with("- 'shaders': "), "{text}");
    d.ask_clean();
    let parts = d.clean_ask.close().unwrap();
    d.clean_answered(parts, Some(0));
    wake_until(&mut d, "the removal ends", |d| !d.cleaning);
    assert!(!cache.join("shaders").exists());
    assert!(cache.join("browser/a").exists());
}

#[test]
fn program_caches_check_sets_every_caches_and_tells_whether_all_are() {
    let t = tempfile::tempdir().unwrap();
    let (_, mut d) = two_caches(t.path());
    let c = d.cleanup.as_mut().unwrap();
    let on = |c: &Cleanup| {
        c.picked()
            .iter()
            .map(|(_, f)| f.caches.len())
            .sum::<usize>()
    };
    assert_eq!((c.checked(Part::Caches), on(c)), (false, 0));
    toggle(c, "Program caches");
    assert_eq!((c.checked(Part::Caches), on(c)), (true, 2));
    toggle(c, "Cache: browser");
    assert_eq!((c.checked(Part::Caches), on(c)), (false, 1));
    toggle(c, "Cache: browser");
    assert_eq!((c.checked(Part::Caches), on(c)), (true, 2));
    toggle(c, "Program caches");
    assert_eq!((c.checked(Part::Caches), on(c)), (false, 0));
}

#[test]
fn opened_from_an_uninstall_only_the_runtimes_are_checked() {
    let t = tempfile::tempdir().unwrap();
    let places = Places {
        flatpak: Some("/bin/false".into()),
        ..cleanup_places(t.path())
    };
    let checked = |first| {
        let c = Cleanup::new(places.clone(), first, 1, false);
        let on = |p: &Part| c.checked(*p);
        places.parts().into_iter().filter(on).collect::<Vec<_>>()
    };
    assert_eq!(checked(First::Runtimes), [Part::Flatpak]);
    assert_eq!(checked(First::Usual), [Part::RecycleBin, Part::Thumbnails]);
}

#[test]
fn the_confirm_box_names_each_runtime_flatpak_would_remove() {
    use reprisefs::cleanup::Found;
    let t = tempfile::tempdir().unwrap();
    let places = Places {
        flatpak: Some("/bin/false".into()),
        ..cleanup_places(t.path())
    };
    let mut c = Cleanup::new(places, First::Usual, 1, false);
    for p in [Part::RecycleBin, Part::Thumbnails, Part::Caches] {
        c.found(
            p,
            Found {
                removable: true,
                ..Found::default()
            },
        );
    }
    let runtime = reprisefs::cleanup::Runtime {
        id: "org.example.Platform".into(),
        arch: "x86_64".into(),
        branch: "1".into(),
        system: true,
    };
    c.found(
        Part::Flatpak,
        Found {
            size: 2048,
            removable: true,
            items: vec![runtime],
            ..Found::default()
        },
    );
    assert!(!c.checked(Part::Flatpak), "runtimes wait for a check");
    c.set_checked(Part::Flatpak, true);
    assert_eq!(
        c.confirm_text(),
        "Are you sure you want to permanently remove these files?\n\n\
         Unused Flatpak runtimes: 2.00 KB\n- org.example.Platform/x86_64/1 (system installation)"
    );
}

/// The drawn windows' disk line, whatever disk the tests run on.
const DISK: &str = "100 GB free of 255 GB on this disk";

/// Each look's window at 100% over three files, its path fixed, and its Clean Up box, counted.
fn drawn() -> Vec<(reprisekit::interface::Interface, Canvas, Canvas)> {
    use reprisefs::cleanup::Found;
    use reprisekit::interface::Interface;
    let t = tempfile::tempdir().unwrap();
    files(t.path());
    let mut d = counted(t.path());
    d.list.view.selection.set_only(Some(1));
    d.form.set_text("path", "/home/u/Videos");
    let places = Places {
        flatpak: Some("/usr/bin/flatpak".into()),
        coredumpctl: Some("/usr/bin/coredumpctl".into()),
        ..root_places(t.path(), "/usr/bin/pkexec".into())
    };
    let found = |size: u64, removable: bool| Found {
        size,
        removable,
        ..Found::default()
    };
    [Interface::Classic, Interface::Blue, Interface::Glass]
        .into_iter()
        .map(|i| {
            let ctx = test_ctx(reprisekit::interfaces::theme_for(i));
            let banded = reprisekit::look::widgets::dialog_banded(&ctx.forms().paint());
            let mut box_ = Cleanup::new(places.clone(), First::Usual, 1, banded);
            box_.found(Part::RecycleBin, found(48 << 20, true));
            box_.found(Part::Thumbnails, found(12 << 20, true));
            let cache = |name: &str, size| reprisefs::cleanup::Cache {
                names: vec![name.into()],
                size,
            };
            let caches = Found {
                caches: vec![
                    cache("mozilla", 1200 << 20),
                    cache("mesa_shader_cache", 300 << 20),
                    cache("fontconfig", 30 << 20),
                    cache("pip", 6 << 20),
                ],
                ..found(1536 << 20, true)
            };
            box_.found(Part::Caches, caches);
            box_.found(Part::Coredumps, found(300 << 20, false));
            box_.found(Part::Flatpak, found(0, true));
            box_.found(Part::Packages, found(2 << 30, true));
            box_.found(Part::Journals, found(700 << 20, true));
            let size = cleanup::client(box_.parts.len(), banded);
            d.cleanup = Some(box_);
            d.adopt(&ctx.forms());
            d.flow(&ctx);
            d.form.set_text("path", "/home/u/Videos");
            d.form.set_text("disk", DISK);
            let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
            d.draw_main(&mut c, &ctx);
            let mut b = Canvas::new(size.0 as u32, size.1 as u32);
            d.draw_cleanup(&mut b, &ctx);
            (i, c, b)
        })
        .collect()
}

use reprisekit::pins::fnv;

#[test]
fn the_window_and_clean_up_sit_on_their_pixels_in_every_look() {
    reprisekit::pins::fonts();
    let (mut window, mut boxes) = (Vec::new(), Vec::new());
    for (i, c, b) in drawn() {
        window.push((format!("{i:?}"), fnv(&c)));
        boxes.push((format!("{i:?}"), fnv(&b)));
    }
    let dir = reprisekit::crate_dir!().join("tests/pins");
    reprisekit::pins::check_file(&dir.join("window.txt"), &window);
    reprisekit::pins::check_file(&dir.join("cleanup.txt"), &boxes);
}

/// Files only: a folder counts its own blocks, which differ from one file system to another.
#[test]
fn the_list_icons_grow_with_the_text() {
    use reprisekit::art::icons::{TEXT_16, TEXT_32};
    use reprisekit::theme::Color;
    const MARK: Color = Color::rgb(1, 2, 3);
    reprisekit::pins::fonts();
    let t = tempfile::tempdir().unwrap();
    files(t.path());
    let mut d = counted(t.path());
    d.form.set_text("path", "/home/u/Videos");
    d.form.set_text("disk", DISK);
    let mut pins = Vec::new();
    for (pct, px) in [(100, 16), (200, 32)] {
        let theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Classic)
            .with_text_size(pct);
        let mut ctx = test_ctx(theme);
        ctx.size = ctx.theme.text.size(CLIENT);
        let mark = |px: i32| {
            let mut c = Canvas::new(px as u32, px as u32);
            c.fill_rect(c.bounds(), MARK);
            Some(c)
        };
        let names = ["folder", "text-x-generic", "drive-harddisk"];
        let icons = (names.iter())
            .flat_map(|n| [16, 32].map(|px| (n.to_string(), px, mark(px))))
            .collect();
        let cache_theme = ctx.icons.theme();
        ctx.icons.put_icons(&cache_theme, icons);
        d.load_icons(&mut ctx);
        let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
        d.draw_main(&mut c, &ctx);
        let marked = (0..c.height as i32)
            .flat_map(|y| (0..c.width as i32).map(move |x| (x, y)))
            .filter(|&(x, y)| c.get(x, y) == MARK.argb())
            .count();
        assert_eq!(
            marked,
            2 * (px * px) as usize,
            "two {px} px documents at {pct}%"
        );
        let rows = &d.list.view.rows;
        let notes = rows.lines.iter().position(|l| l.name == "notes.txt");
        let page = [TEXT_16.canvas(), TEXT_32.canvas()]
            .into_iter()
            .find(|c| c.width == px as u32);
        assert_eq!(
            rows.icon(notes.unwrap()).cloned(),
            page,
            "the {px} px lined page"
        );
        pins.push((format!("text {pct}"), fnv(&c)));
    }
    let dir = reprisekit::crate_dir!().join("tests/pins");
    reprisekit::pins::check_file(&dir.join("icons.txt"), &pins);
}

#[test]
fn a_file_wears_its_types_icon() {
    use reprisekit::theme::Color;
    let t = tempfile::tempdir().unwrap();
    for name in ["photo.png", "notes.txt", "song.mp3", "README"] {
        fs::write(t.path().join(name), name).unwrap();
    }
    let mut d = counted(t.path());
    d.list.view.rows.globs =
        MimeDb::parse(["50:image/png:*.png\n50:text/plain:*.txt\n50:audio/mpeg:*.mp3\n"]);
    d.list.view.rows.unnamed = true;
    let mut ctx = test_ctx(reprisekit::theme::Theme::default());
    let colours = [
        ("text-x-generic", Color::rgb(1, 1, 1)),
        ("image-x-generic", Color::rgb(2, 2, 2)),
        ("audio-x-generic", Color::rgb(3, 3, 3)),
    ];
    let icons = (colours.iter())
        .map(|&(n, ink)| {
            let mut c = Canvas::new(16, 16);
            c.fill_rect(c.bounds(), ink);
            (n.to_string(), 16, Some(c))
        })
        .collect();
    let cache_theme = ctx.icons.theme();
    ctx.icons.put_icons(&cache_theme, icons);
    d.load_icons(&mut ctx);
    let rows = &d.list.view.rows;
    let worn = |name: &str| {
        let row = rows.lines.iter().position(|l| l.name == name).unwrap();
        let ink = rows.icon(row).map(|c| c.get(0, 0));
        colours
            .iter()
            .find(|c| Some(c.1.argb()) == ink)
            .map(|c| c.0)
    };
    assert_eq!(worn("photo.png"), Some("image-x-generic"));
    assert_eq!(worn("song.mp3"), Some("audio-x-generic"));
    let notes = rows.lines.iter().position(|l| l.name == "notes.txt");
    assert_eq!(
        rows.icon(notes.unwrap()).cloned(),
        Some(reprisekit::art::icons::TEXT_16.canvas()),
        "a text file wears the lined page the theme lacks"
    );
    assert_eq!(
        worn("README"),
        Some("text-x-generic"),
        "an unknown type is a document"
    );
}

fn glass(mode: reprisekit::glass::Mode) -> reprisekit::theme::Theme {
    let g = reprisekit::glass::Settings {
        mode,
        ..Default::default()
    };
    let i = reprisekit::interface::Interface::Glass;
    reprisekit::interfaces::theme_with(i, reprisekit::blue::Variant::Blue, false, &g)
}

fn alt(ch: char) -> Event {
    Event::Key(KeyInput {
        sym: ch as u32,
        utf8: Some(ch.to_string()),
        mods: repriseapp::Mods {
            alt: true,
            ..Default::default()
        },
        edit: Some(reprisekit::textedit::EditKey::Insert(ch.to_string())),
    })
}

fn in_glass(t: &tempfile::TempDir) -> (DiskUsage, Ctx) {
    let r = t.path();
    fs::create_dir_all(r.join("a/b")).unwrap();
    let mut d = counted(r);
    let mut ctx = test_ctx(glass(reprisekit::glass::Mode::Light));
    pick(&mut d, "a");
    d.open_picked(&ctx);
    d.event(MAIN, Event::Resized, &mut ctx);
    (d, ctx)
}

fn bar_labels(d: &DiskUsage) -> Vec<(&str, bool)> {
    (d.cmdbar.bar.left.iter())
        .map(|i| (i.label.as_str(), i.enabled))
        .collect()
}

#[test]
fn under_glass_a_command_bar_holds_the_buttons_commands() {
    let t = tempfile::tempdir().unwrap();
    let (mut d, mut ctx) = in_glass(&t);
    assert!(d.form.rect("up").is_none(), "no push buttons");
    assert!(d.form.rect("path").is_some(), "the path stays");
    let commands = [
        ("Back", true),
        ("Up", true),
        ("Browse...", true),
        ("Refresh", true),
        ("Open in Explorer", true),
        ("Clean Up...", true),
    ];
    assert_eq!(bar_labels(&d), commands);
    d.button("back", &ctx);
    assert_eq!(bar_labels(&d)[0], ("Back", false), "nothing to go back to");
    let l = d.bar_layout(&ctx);
    assert_eq!(
        l.bar.bottom(),
        ctx.forms().text.len(MARGIN + BUTTON_H),
        "where the buttons ended"
    );
    ctx.theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Blue);
    d.event(MAIN, Event::Resized, &mut ctx);
    assert!(d.form.rect("up").is_some(), "Blue takes the buttons back");
}

#[test]
fn a_command_runs_on_its_release_over_it() {
    let t = tempfile::tempdir().unwrap();
    let (mut d, mut ctx) = in_glass(&t);
    let l = d.bar_layout(&ctx);
    let up = centre(l.items[1].main);
    let list = centre(d.list_rect(&ctx));
    press(&mut d, &mut ctx, up);
    assert_eq!(
        d.cmdbar.bar.pressed,
        Some(reprisekit::controls::commandbar::Hit::Item(1))
    );
    release(&mut d, &mut ctx, list);
    assert_eq!(
        d.at,
        t.path().join("a"),
        "Up let go over the list stays put"
    );
    press(&mut d, &mut ctx, up);
    release(&mut d, &mut ctx, up);
    assert_eq!(d.at, t.path(), "Up clicked goes up");
}

#[test]
fn tab_reaches_the_command_bar_and_arrows_walk_it() {
    use reprisekit::controls::commandbar::Hit;
    let t = tempfile::tempdir().unwrap();
    let (mut d, mut ctx) = in_glass(&t);
    d.event(MAIN, key(keysym::TAB), &mut ctx);
    assert_eq!(d.cmdbar.bar.focus, Some(Hit::Item(0)), "Tab lands on Back");
    d.event(MAIN, key(keysym::RIGHT), &mut ctx);
    assert_eq!(d.cmdbar.bar.focus, Some(Hit::Item(1)));
    d.event(MAIN, key(keysym::RETURN), &mut ctx);
    assert_eq!(d.at, t.path(), "Enter on Up goes up");
    d.event(MAIN, key(keysym::TAB), &mut ctx);
    assert!(!d.cmdbar.focused(), "Tab again goes back to the list");
    let mut tree = Tree::window("Disk Usage", CLIENT);
    d.event(MAIN, key(keysym::TAB), &mut ctx);
    repriseapp::Extended::access(&mut d, MAIN, &mut tree, &ctx);
    let focus = tree.get(tree.focus()).expect("a focus");
    assert_eq!(focus.label(), Some("Back"), "the reader hears the command");
}

#[test]
fn alt_and_a_commands_letter_still_runs_it_under_glass() {
    let t = tempfile::tempdir().unwrap();
    let (mut d, mut ctx) = in_glass(&t);
    d.event(MAIN, alt('u'), &mut ctx);
    assert_eq!(d.at, t.path(), "Alt+U goes up");
    d.event(MAIN, alt('b'), &mut ctx);
    assert_eq!(d.at, t.path().join("a"), "Alt+B goes back");
}

#[test]
fn commands_past_a_narrow_window_fold_into_more_whose_menu_runs_them() {
    let t = tempfile::tempdir().unwrap();
    let (mut d, mut ctx) = in_glass(&t);
    ctx.size = (380, CLIENT.1);
    d.event(MAIN, Event::Resized, &mut ctx);
    let l = d.bar_layout(&ctx);
    let more = l.more.expect("»");
    press(&mut d, &mut ctx, centre(more));
    assert!(d.popup.is_some(), "» opens the folded commands");
    let rows = d.cmdbar.folded(&l);
    assert_eq!(
        rows.last().map(|r| r.1),
        Some(Some(5)),
        "Clean Up... folded"
    );
    d.event(MAIN, key(keysym::ESCAPE), &mut ctx);
    assert!(d.popup.is_none());
    assert_eq!(d.cmdbar.bar.pressed, None, "» lets go once its menu closes");
}

/// A state's name, the window's width and what sets the bar in it.
type State = (&'static str, i32, fn(&mut DiskUsage));

fn glass_states() -> Vec<(String, Canvas)> {
    use reprisekit::controls::commandbar::Hit;
    use reprisekit::glass::Mode;
    let t = tempfile::tempdir().unwrap();
    files(t.path());
    let mut d = counted(t.path());
    let mut out = Vec::new();
    for mode in [Mode::Light, Mode::Dark] {
        for s in [1, 2] {
            let states: [State; 4] = [
                ("rest", CLIENT.0, |_| {}),
                ("refresh hot", CLIENT.0, |d| {
                    d.cmdbar.bar.hot = Some(Hit::Item(3))
                }),
                ("up focused", CLIENT.0, |d| {
                    d.cmdbar.bar.focus = Some(Hit::Item(1))
                }),
                ("folded", 380, |d| d.cmdbar.bar.pressed = Some(Hit::More)),
            ];
            for (name, w, set) in states {
                let mut ctx = test_ctx(glass(mode));
                ctx.size = (w, CLIENT.1);
                d.adopt(&ctx.forms());
                d.cmdbar.bar.hot = None;
                d.cmdbar.bar.focus = None;
                d.cmdbar.bar.pressed = None;
                set(&mut d);
                d.flow(&ctx);
                d.form.set_text("path", "/home/u/Videos");
                d.form.set_text("disk", DISK);
                let mut c = Canvas::with_scale(w as u32, CLIENT.1 as u32, s);
                d.draw_main(&mut c, &ctx);
                out.push((format!("{name} {mode:?} {s}"), c));
            }
        }
    }
    out
}

#[test]
fn the_glass_command_bar_sits_on_its_pixels_per_state() {
    reprisekit::pins::fonts();
    let got: Vec<(String, u64)> = (glass_states().iter())
        .map(|(k, c)| (k.clone(), fnv(c)))
        .collect();
    let dir = reprisekit::crate_dir!().join("tests/pins");
    reprisekit::pins::check_file(&dir.join("commandbar.txt"), &got);
}

/// Writes `target/diskusage-{classic,blue,glass}.png` and `cleanup-*.png`.
#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_diskusage_preview() {
    for (i, c, b) in drawn() {
        let name = format!("{i:?}").to_lowercase();
        reprisekit::raster::write_preview(&c, &format!("diskusage-{name}.png"));
        reprisekit::raster::write_preview(&b, &format!("cleanup-{name}.png"));
    }
}

#[test]
fn browse_shows_the_folder_its_dialog_picks() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path();
    fs::create_dir_all(r.join("a")).unwrap();
    fs::create_dir_all(r.join("elsewhere/x")).unwrap();
    let mut ctx = test_ctx(reprisekit::theme::Theme::default());
    let mut d = counted(&r.join("a"));
    d.button("browse", &ctx);
    let dlg = d.pick.as_mut().expect("Browse... opens the folder dialog");
    assert_eq!(dlg.mode(), DlgMode::Folder);
    assert!(d.children().iter().any(|c| c.id == PICK && c.modal));
    let dlg = d.pick.as_mut().unwrap();
    dlg.type_file_name(&r.join("elsewhere").display().to_string());
    let enter = Event::Key(KeyInput {
        sym: keysym::RETURN,
        utf8: None,
        mods: Default::default(),
        edit: None,
    });
    d.event(PICK, enter, &mut ctx);
    assert!(d.pick.is_none(), "the dialog closes on the pick");
    assert_eq!(d.at, r.join("elsewhere"));
    d.button("back", &ctx);
    assert_eq!(d.at, r.join("a"), "Back returns to the folder before");
}

#[test]
fn cleanup_before_the_folder_opens_clean_up() {
    let args = |a: &[&str]| parse_args(a.iter().map(OsString::from).collect());
    let usual = Some(First::Usual);
    assert_eq!(args(&["--cleanup", "/home"]), (usual, Some("/home".into())));
    assert_eq!(args(&["/home"]), (None, Some("/home".into())));
    assert_eq!(args(&["--cleanup"]), (usual, None));
    assert_eq!(args(&["--cleanup=runtimes"]), (Some(First::Runtimes), None));
    assert_eq!(
        args(&["home"]),
        (None, None),
        "a relative folder is not taken"
    );
}

#[test]
fn the_menu_key_and_shift_f10_open_the_picked_rows_menu() {
    let t = tempfile::tempdir().unwrap();
    files(t.path());
    let mut d = counted(t.path());
    let mut ctx = test_ctx(reprisekit::theme::Theme::default());
    d.list.view.selection.set_only(Some(0));
    let mut opens = |sym, shift| {
        let Event::Key(mut k) = key(sym) else {
            unreachable!()
        };
        k.mods.shift = shift;
        d.event(MAIN, Event::Key(k), &mut ctx);
        d.popup.take().is_some()
    };
    assert!(opens(keysym::MENU, false));
    assert!(opens(keysym::F10, true));
    assert!(!opens(keysym::F10, false));
}

#[test]
fn the_list_holding_the_keyboard_rings_its_first_row_and_lets_go_of_it_for_the_form() {
    let t = tempfile::tempdir().unwrap();
    files(t.path());
    let mut d = counted(t.path());
    let mut ctx = test_ctx(reprisekit::theme::Theme::default());
    repriseapp::fake_focus_cues(true);
    d.event(MAIN, Event::Wake, &mut ctx);
    repriseapp::fake_focus_cues(false);
    let v = &d.list.view;
    assert_eq!((v.selection.focus, v.selection.picked()), (Some(0), None));
    assert!(v.focus_ring, "the first row carries the focus rectangle");
    let mut tree = Tree::window("Disk Usage", CLIENT);
    repriseapp::Extended::access(&mut d, MAIN, &mut tree, &ctx);
    let focused = tree.get(tree.focus()).map(|n| n.role());
    assert_eq!(
        focused,
        Some(reprisekit::access::accesskit::Role::ListBoxOption),
        "the reader is on the first row"
    );
    d.event(MAIN, key(keysym::TAB), &mut ctx);
    assert!(d.form.focus().is_some(), "Tab reaches the form");
    assert!(!d.list.view.focus_ring, "the list's rectangle goes");
}

#[test]
fn tab_rings_from_the_list_through_the_live_buttons_and_back() {
    let t = tempfile::tempdir().unwrap();
    files(t.path());
    let mut d = counted(t.path());
    let mut ctx = test_ctx(reprisekit::theme::Theme::default());
    repriseapp::fake_focus_cues(true);
    d.event(MAIN, Event::Wake, &mut ctx);
    let on = |d: &DiskUsage| {
        let ids = ["back", "up", "browse", "refresh", "explore", "cleanup"];
        ids.into_iter()
            .find(|id| d.form.focus().is_some() && d.form.focus() == d.form.index_of(id))
    };
    let walk: Vec<_> = (0..6)
        .map(|_| {
            d.event(MAIN, key(keysym::TAB), &mut ctx);
            on(&d)
        })
        .collect();
    let stops = [Some("up"), Some("browse"), Some("refresh")];
    let rest = [Some("explore"), Some("cleanup"), None];
    assert_eq!(walk, [stops, rest].concat(), "Back is grey");
    assert!(d.list.view.focus_ring, "the list's rectangle is back");

    d.event(MAIN, key(keysym::ISO_LEFT_TAB), &mut ctx);
    assert_eq!(on(&d), Some("cleanup"), "Shift+Tab from the list");
    d.event(MAIN, key(keysym::DOWN), &mut ctx);
    assert_eq!(d.list.selected(), None, "a button keeps Down");
    d.event(MAIN, key(keysym::TAB), &mut ctx);
    assert_eq!(d.form.focus(), None, "past the last button");
    d.event(MAIN, key(keysym::DOWN), &mut ctx);
    repriseapp::fake_focus_cues(false);
    assert_eq!(d.list.selected(), Some(0), "Down picks the ringed row");
}

#[test]
fn the_path_and_status_lines_end_inside_the_window_at_every_text_size() {
    use reprisekit::access::accesskit::Role;
    let t = tempfile::tempdir().unwrap();
    files(t.path());
    for size in [100, 150] {
        let mut d = counted(t.path());
        let mut ctx = test_ctx(reprisekit::theme::Theme::default().with_text_size(size));
        ctx.text_size = size;
        d.event(MAIN, Event::Wake, &mut ctx);
        let mut tree = Tree::window("Disk Usage", CLIENT);
        repriseapp::Extended::access(&mut d, MAIN, &mut tree, &ctx);
        let ends: Vec<i32> = (tree.nodes())
            .filter(|(_, n)| n.role() == Role::Label)
            .filter_map(|(_, n)| n.bounds())
            .map(|b| b.x1 as i32)
            .collect();
        assert!(ends.len() >= 2, "{size}%: the path and the status line");
        assert!(
            ends.iter().all(|&x| x <= CLIENT.0),
            "{size}%: the labels end at {ends:?}"
        );
    }
}

#[test]
fn the_size_column_shows_another_drive_whole_in_every_font_and_text_size() {
    let t = tempfile::tempdir().unwrap();
    files(t.path());
    let classic = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Classic);
    let glass = |size| glass(reprisekit::glass::Mode::Light).with_text_size(size);
    let mut d = counted(t.path());
    for (look, theme) in [
        ("Classic", classic),
        ("Glass", glass(100)),
        ("Glass 150%", glass(150)),
    ] {
        let mut ctx = test_ctx(theme);
        ctx.text = reprisekit::text::TextRenderer::load(&ctx.theme.fonts).into();
        ctx.size = ctx.theme.text.size(CLIENT);
        d.event(MAIN, Event::Wake, &mut ctx);
        let (px, u) = (ctx.theme.fonts.size_px, ctx.theme.text);
        let need = listview::cell_width(&tr!("another-drive"), &ctx.text, px, u);
        let width = d.list.view.columns[model::SIZE].width;
        assert!(
            width >= need,
            "{look}: Size is {width}, the text takes {need}"
        );
    }
}
