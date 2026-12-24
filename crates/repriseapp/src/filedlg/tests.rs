use super::*;
use reprisekit::controls::filedlg::CLIENT;

/// Folder `id` as [`Host::list`] lists it, read on the test's thread.
fn listed(
    folders: &mut FolderTable,
    id: FolderId,
    icons: &mut IconCache,
    folders_only: bool,
    keep: impl Fn(&Item) -> bool,
) -> Folder {
    let path = folders.path(id).expect("the id resolves").to_path_buf();
    let r = read(
        path,
        false,
        picks(folders_only, None, keep),
        icons.scale(),
        reprisekit::icontheme::LISTING_PX,
    );
    let specials = reprisefs::places::special_folders();
    listing(folders, id, r, icons, [true; 4], false, &specials).folder
}

fn host_in(t: &Path) -> Host {
    let mut h = Host::default();
    h.folder = Some(h.folders.id(t));
    h
}

fn tmp(tag: &str) -> PathBuf {
    let t = std::env::temp_dir().join(format!("repriseapp-host-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(t.join("sub")).unwrap();
    std::fs::write(t.join("a.txt"), "").unwrap();
    t
}

fn key(sym: u32, ctrl: bool, utf8: Option<&str>) -> Event {
    let mods = crate::Mods {
        ctrl,
        ..Default::default()
    };
    Event::Key(crate::KeyInput {
        sym,
        utf8: utf8.map(str::to_string),
        mods,
        edit: reprisekit::textedit::key_for(sym, ctrl, false, utf8),
    })
}

#[test]
fn the_next_dialog_opens_in_the_view_and_sort_the_last_one_left() {
    let t = tempfile::tempdir().unwrap();
    let file = t.path().join("state").join("filedialog.toml");
    let fields = || Fields {
        title: "Open".into(),
        accept_label: "Open".into(),
        filters: vec![],
        mode: DlgMode::Open,
        multiple: false,
    };
    let host = || Host {
        memory: Some(Memory {
            file: file.clone(),
            app: "test.app".into(),
        }),
        ..Host::default()
    };
    let theme = Theme::default();
    let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
    let metrics = Metrics::default();

    let mut h = host();
    let mut dlg = h.open(t.path(), fields(), theme.text);
    assert_eq!(dlg.remembered(), Remembered::default(), "no file yet");
    let r = Rect::new(0, 0, CLIENT.0, CLIENT.1);
    dlg.click(r, Some(Hit::ToolBar(3)), Mods::default());
    dlg.click(r, Some(Hit::ViewsItem(5)), Mods::default());
    for _ in 0..2 {
        dlg.click(
            r,
            Some(Hit::Shell(shellview::Hit::Header(3))),
            Mods::default(),
        );
        dlg.release();
    }
    h.event(&mut dlg, &Event::Tick, &text, &theme, CLIENT, &metrics);
    let details = Remembered {
        mode: Mode::Details,
        sort: shellview::Field::Modified,
        ascending: false,
        hidden: false,
    };
    assert_eq!(dlg.remembered(), details);

    let dlg = host().open(t.path(), fields(), theme.text);
    assert_eq!(dlg.remembered(), details, "a Save As opened after");

    std::fs::write(&file, [0xff, 0xfe, 0]).unwrap();
    let dlg = host().open(t.path(), fields(), theme.text);
    assert_eq!(dlg.remembered(), Remembered::default(), "a bad file");
}

#[test]
fn ctrl_h_lists_hidden_entries_faded_and_the_next_dialog_opens_with_them() {
    let t = tempfile::tempdir().unwrap();
    let file = t.path().join("filedialog.toml");
    let dir = t.path().join("docs");
    std::fs::create_dir_all(&dir).unwrap();
    for n in ["a.txt", ".x"] {
        std::fs::write(dir.join(n), "").unwrap();
    }
    let theme = Theme::default();
    let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
    let metrics = Metrics::default();
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut h = host_of(&file, "test.app");
    let mut dlg = h.open(&dir, open_fields(), theme.text);
    let id = h.folder.expect("a folder");
    h.list(&mut dlg, id, &mut icons, &|_: &Item| true);
    assert!(has(&dlg, "a.txt") && !has(&dlg, ".x"));

    let ctrl_h = key(u32::from(b'h'), true, None);
    h.event(&mut dlg, &ctrl_h, &text, &theme, CLIENT, &metrics);
    until(&mut h, &mut dlg, &mut icons, |d| has(d, ".x"));
    assert!(
        dlg.entries().iter().any(|e| e.name == ".x" && e.hidden),
        "the dot file draws faded"
    );

    let mut h = host_of(&file, "test.app");
    let mut dlg = h.open(&dir, open_fields(), theme.text);
    assert!(dlg.show_hidden(), "the next dialog opens with them");
    let id = h.folder.expect("a folder");
    h.list(&mut dlg, id, &mut icons, &|_: &Item| true);
    assert!(has(&dlg, ".x"));
}

fn open_fields() -> Fields {
    Fields {
        title: "Open".into(),
        accept_label: "Open".into(),
        filters: vec![],
        mode: DlgMode::Open,
        multiple: false,
    }
}

fn host_of(file: &Path, app: &str) -> Host {
    Host {
        memory: Some(Memory {
            file: file.to_path_buf(),
            app: app.into(),
        }),
        ..Host::default()
    }
}

/// A fallback for [`Host::open_last`] that names `p`.
fn at(p: &Path) -> impl FnOnce() -> PathBuf + Send + 'static {
    let p = p.to_path_buf();
    move || p
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

fn shown(h: &Host) -> PathBuf {
    let id = h.folder.expect("a folder");
    h.folders.path(id).expect("its path").to_path_buf()
}

#[test]
fn each_app_opens_in_its_own_last_folder_and_view() {
    let t = tempfile::tempdir().unwrap();
    let file = t.path().join("filedialog.toml");
    let (docs, music) = (t.path().join("docs"), t.path().join("music"));
    std::fs::create_dir_all(&docs).unwrap();
    std::fs::create_dir_all(&music).unwrap();
    std::fs::write(docs.join("a.txt"), "").unwrap();
    std::fs::write(music.join("b.ogg"), "").unwrap();
    let u = Theme::default().text;

    let mut editor = host_of(&file, "org.example.Editor");
    editor.open_last(at(t.path()), open_fields(), u);
    editor.folder = Some(editor.folders.id(&docs));
    assert_eq!(
        editor.resolve("a.txt"),
        Ok(Resolved::File(docs.join("a.txt")))
    );
    let mut dlg = editor.open_last(at(t.path()), open_fields(), u);
    dlg.restore(Remembered {
        mode: Mode::Icons,
        ..Remembered::default()
    });
    editor.remember(&dlg);

    let mut player = host_of(&file, "org.example.Player");
    player.open_last(at(t.path()), open_fields(), u);
    player.folder = Some(player.folders.id(&music));
    assert_eq!(
        player.resolve("b.ogg"),
        Ok(Resolved::File(music.join("b.ogg")))
    );

    let mut editor = host_of(&file, "org.example.Editor");
    let dlg = editor.open_last(at(t.path()), open_fields(), u);
    assert_eq!(shown(&editor), docs, "the editor's last folder");
    assert_eq!(dlg.remembered().mode, Mode::Icons, "and its view");
    let mut player = host_of(&file, "org.example.Player");
    let dlg = player.open_last(at(t.path()), open_fields(), u);
    assert_eq!(shown(&player), music, "the player's last folder");
    assert_eq!(dlg.remembered(), Remembered::default(), "and its own view");
    let mut fresh = host_of(&file, "org.example.New");
    fresh.open_last(at(t.path()), open_fields(), u);
    assert_eq!(
        shown(&fresh),
        t.path(),
        "an app with nothing kept opens at the fallback"
    );
}

#[test]
fn a_start_folder_the_caller_names_wins_over_the_last_one() {
    let t = tempfile::tempdir().unwrap();
    let file = t.path().join("filedialog.toml");
    let (docs, own) = (t.path().join("docs"), t.path().join("own"));
    std::fs::create_dir_all(&docs).unwrap();
    std::fs::create_dir_all(&own).unwrap();
    let u = Theme::default().text;
    let mut h = host_of(&file, "test.app");
    h.keep_folder(&docs);
    h.open(&own, open_fields(), u);
    assert_eq!(shown(&h), own);
    h.open_last(at(&own), open_fields(), u);
    assert_eq!(shown(&h), docs);
    std::fs::remove_dir(&docs).unwrap();
    h.open_last(at(&own), open_fields(), u);
    assert_eq!(
        shown(&h),
        own,
        "a last folder since removed opens on the fallback, not the folder above it"
    );
}

#[test]
fn a_document_folder_since_removed_opens_where_a_fresh_dialog_does() {
    let t = tempfile::tempdir().unwrap();
    let file = t.path().join("filedialog.toml");
    let (doc, last, own) = (
        t.path().join("doc"),
        t.path().join("last"),
        t.path().join("own"),
    );
    for d in [&doc, &last, &own] {
        std::fs::create_dir_all(d).unwrap();
    }
    let u = Theme::default().text;
    let mut h = host_of(&file, "test.app");
    h.open_at(Some(&doc), at(&own), open_fields(), u);
    assert_eq!(shown(&h), doc);
    std::fs::remove_dir(&doc).unwrap();
    h.open_at(Some(&doc), at(&own), open_fields(), u);
    assert_eq!(
        shown(&h),
        own,
        "no last folder: the fallback, not the folder above"
    );
    h.keep_folder(&last);
    h.open_at(Some(&doc), at(&own), open_fields(), u);
    assert_eq!(shown(&h), last);
}

/// A document's folder whose check does not answer opens on it, and its first listing goes on
/// without waiting for a read that hangs as the check did.
#[test]
fn a_document_folder_that_does_not_answer_lists_without_waiting_again() {
    use std::time::{Duration, Instant};
    let t = tempfile::tempdir().unwrap();
    let file = t.path().join("filedialog.toml");
    let doc = t.path().join("doc");
    std::fs::create_dir_all(&doc).unwrap();
    let u = Theme::default().text;
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut h = host_of(&file, "test.app");
    let (_hold_check, check_gate) = std::sync::mpsc::channel::<()>();
    let check = Job::spawn(None, move || check_gate.recv().is_ok());
    let wait = Duration::from_millis(20);
    let mut dlg = h.open_checked(&doc, check, wait, at(t.path()), open_fields(), u);
    assert_eq!(shown(&h), doc);

    let id = h.folder.expect("a folder");
    let (_hold_read, read_gate) = std::sync::mpsc::channel::<()>();
    let listed = doc.clone();
    let hung = Job::spawn(None, move || {
        read_gate.recv().ok();
        read(
            listed,
            false,
            |_: &Item| true,
            1,
            reprisekit::icontheme::LISTING_PX,
        )
    });
    h.reading = Some((ReadKey::of(&dlg, id, icons.scale()), hung));
    let start = Instant::now();
    h.list(&mut dlg, id, &mut icons, &|_: &Item| true);
    assert!(start.elapsed() < Duration::from_secs(5), "the list waited");
    assert!(h.reading.is_some(), "the read goes on");
}

/// The last folder sits on a mount that stopped answering: the dialog opens on home and keeps
/// the check, a dialog on a named folder leaves it alone, and the next open takes its answer.
#[test]
fn a_last_folder_that_does_not_answer_opens_on_home() {
    let t = tempfile::tempdir().unwrap();
    let file = t.path().join("filedialog.toml");
    let (docs, own) = (t.path().join("docs"), t.path().join("own"));
    std::fs::create_dir_all(&docs).unwrap();
    std::fs::create_dir_all(&own).unwrap();
    let u = Theme::default().text;
    let mut h = host_of(&file, "test.app");
    h.keep_folder(&docs);
    let (answer, gate) = std::sync::mpsc::channel::<()>();
    let docs_answer = docs.clone();
    h.last_probe = Some((
        Some(docs.clone()),
        Job::spawn(None, move || {
            gate.recv().ok();
            docs_answer
        }),
    ));
    let start = std::time::Instant::now();
    h.open_last(at(&own), open_fields(), u);
    assert_eq!(shown(&h), home(), "home, unchecked");
    assert!(start.elapsed() < std::time::Duration::from_secs(30));
    assert!(h.last_probe.is_some(), "the check is kept");

    h.open(&own, open_fields(), u);
    assert!(
        h.last_probe
            .as_ref()
            .is_some_and(|(p, _)| *p == Some(docs.clone())),
        "a named folder leaves the last one's check alone"
    );

    answer.send(()).unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        h.open_last(at(&own), open_fields(), u);
        if shown(&h) == docs {
            break;
        }
        assert!(h.last_probe.is_some(), "the check is kept until it answers");
        assert!(
            std::time::Instant::now() < until,
            "the check never answered"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(h.last_probe.is_none(), "an open takes the check's answer");
}

/// The memory file sits on a mount that stopped answering: the dialog opens at once on its last
/// read, and once the file answers again a store and the next open go through it in order.
#[test]
fn a_memory_file_that_does_not_answer_keeps_the_last_read() {
    use std::time::Duration;
    let t = tempfile::tempdir().unwrap();
    let file = t.path().join("filedialog.toml");
    let (docs, own) = (t.path().join("docs"), t.path().join("own"));
    std::fs::create_dir_all(&docs).unwrap();
    std::fs::create_dir_all(&own).unwrap();
    let u = Theme::default().text;
    let mut h = host_of(&file, "test.app");
    let own_worker = Box::new(reprisexdg::worker::Worker::new("test"));
    h.home_files = Some(Box::leak(own_worker));
    std::fs::write(&file, "[\"test.app\"]\nview = \"list\"\n").unwrap();
    let list = h.open_last(at(&own), open_fields(), u).remembered();
    assert_eq!(list.mode, Mode::List);

    // A FIFO blocks its reader as a file on a stopped network mount does; an earlier open's read
    // went out to it and never came back.
    std::fs::remove_file(&file).unwrap();
    let made = std::process::Command::new("mkfifo").arg(&file).status();
    assert!(made.is_ok_and(|s| s.success()), "mkfifo");
    let fifo = file.clone();
    let out = h
        .home_files()
        .send(move || repriseconf::filedialog::load_from(&fifo));
    assert_eq!(out.wait(Duration::ZERO), None);
    let (opened, ended) = std::sync::mpsc::channel::<()>();
    let fifo = file.clone();
    std::thread::spawn(move || {
        if ended.recv_timeout(Duration::from_secs(10)).is_err() {
            std::fs::write(&fifo, "").ok();
        }
    });
    let start = std::time::Instant::now();
    let dlg = h.open_last(at(&own), open_fields(), u);
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "the open waited on the memory file"
    );
    assert_eq!(dlg.remembered(), list, "the last read");
    assert_eq!(shown(&h), own);
    opened.send(()).unwrap();

    std::fs::write(&file, "").unwrap();
    let until = std::time::Instant::now() + Duration::from_secs(30);
    while h.home_files().stuck() {
        assert!(std::time::Instant::now() < until, "the read never finished");
        std::thread::yield_now();
    }
    std::fs::remove_file(&file).unwrap();
    h.keep_folder(&docs);
    h.open_last(at(&own), open_fields(), u);
    assert_eq!(shown(&h), docs, "the store landed before the read");
}

#[test]
fn every_host_shares_one_worker_for_the_files_under_home() {
    let (a, b) = (Host::default(), Host::default());
    assert!(std::ptr::eq(a.home_files(), b.home_files()));
}

/// `user-dirs.dirs` sits on a mount that stopped answering: a folder still lists at once, its
/// folders' icons matched against the last read of the user folders. Reruns in a child process,
/// whose test session gives it a home of its own, as the FIFO would block every other test.
#[test]
fn a_user_dirs_file_that_does_not_answer_leaves_listing_alone() {
    use std::time::{Duration, Instant};
    const CHILD: &str = "REPRISEAPP_DEAD_USER_DIRS_CHILD";
    const HANG: Duration = Duration::from_secs(30);
    let name = "filedlg::tests::a_user_dirs_file_that_does_not_answer_leaves_listing_alone";
    if std::env::var_os(CHILD).is_none() {
        let out = tempfile::NamedTempFile::new().unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--test-threads=1"])
            .env(CHILD, "1")
            .stdout(out.reopen().unwrap())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let until = Instant::now() + HANG;
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() > until {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the listing hung on user-dirs.dirs");
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let printed = std::fs::read_to_string(out.path()).unwrap_or_default();
        assert!(status.success(), "the child failed:\n{printed}");
        assert!(printed.contains("1 passed"), "the child ran the test");
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let own = t.path().join("own");
    std::fs::create_dir_all(own.join("sub")).unwrap();
    let mut h = host_of(&t.path().join("filedialog.toml"), "test.app");
    let file = reprisefs::places::user_dirs_file();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let made = std::process::Command::new("mkfifo").arg(&file).status();
    assert!(made.is_ok_and(|s| s.success()), "mkfifo");
    // An earlier open's read went out to the FIFO and never came back.
    let out = h.home_files().send(UserDirs::read);
    assert!(out.wait(Duration::ZERO).is_none());

    let start = Instant::now();
    let mut dlg = h.open_last(at(&own), open_fields(), Theme::default().text);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let id = h.folder.expect("a folder");
    h.list(&mut dlg, id, &mut icons, &|_: &Item| true);
    assert!(
        start.elapsed() < HANG / 4,
        "the open waited on user-dirs.dirs"
    );
    assert!(has(&dlg, "sub"), "the folder listed");
    assert_eq!(shown(&h), own);
}

#[test]
fn an_open_with_no_last_folder_looks_up_its_own_fallback() {
    let t = tempfile::tempdir().unwrap();
    let file = t.path().join("filedialog.toml");
    let own = t.path().join("own");
    std::fs::create_dir_all(&own).unwrap();
    let mut h = host_of(&file, "test.app");
    let (_answer, gate) = std::sync::mpsc::channel::<()>();
    h.last_probe = Some((
        None,
        Job::spawn(None, move || {
            gate.recv().ok();
            PathBuf::from("/another/fallback")
        }),
    ));
    h.open_last(at(&own), open_fields(), Theme::default().text);
    assert_eq!(shown(&h), own);
}

#[test]
fn the_fallback_folder_is_looked_up_off_the_loop() {
    let t = tempfile::tempdir().unwrap();
    let file = t.path().join("filedialog.toml");
    let own = t.path().to_path_buf();
    let mut h = host_of(&file, "test.app");
    let (tx, asked_on) = std::sync::mpsc::channel();
    h.open_last(
        move || {
            tx.send(std::thread::current().id()).unwrap();
            own
        },
        open_fields(),
        Theme::default().text,
    );
    assert_eq!(shown(&h), t.path());
    assert_ne!(asked_on.recv().unwrap(), std::thread::current().id());
}

#[test]
fn a_fallback_that_does_not_answer_is_waited_for_off_the_loop() {
    let (answer, gate) = std::sync::mpsc::channel::<()>();
    let job = folder_or(None, move || {
        gate.recv().ok();
        PathBuf::from("/fallback")
    });
    assert_eq!(job.wait(std::time::Duration::from_millis(20)), None);
    answer.send(()).unwrap();
    assert_eq!(
        job.wait(std::time::Duration::from_secs(30)),
        Some(PathBuf::from("/fallback"))
    );
}

#[test]
fn a_last_folder_still_there_skips_the_fallback() {
    let t = tempfile::tempdir().unwrap();
    let job = folder_or(Some(t.path().to_path_buf()), || {
        panic!("the fallback is not looked up")
    });
    assert_eq!(
        job.wait(std::time::Duration::from_secs(30)),
        Some(t.path().to_path_buf())
    );
}

#[test]
fn a_text_size_change_lays_the_dialog_out_for_the_new_size() {
    let mut h = Host::default();
    let base = Theme::default();
    let mut dlg = h.icons.dialog(Fields {
        title: String::new(),
        accept_label: String::new(),
        filters: vec![],
        mode: DlgMode::Open,
        multiple: false,
    });
    dlg.set_text(base.text);
    let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
    let metrics = Metrics::default();
    let grown = base.with_form_text(200);
    let step = h.event(&mut dlg, &Event::Resized, &text, &grown, CLIENT, &metrics);
    assert!(matches!(step, Step::Refit), "a refit, got {step:?}");
    let big = grown.text.size(CLIENT);
    assert_eq!(
        dlg.client(),
        big,
        "the old window size does not hold it back"
    );
    let held = (CLIENT.0 + 100, CLIENT.1 + 50);
    h.event(&mut dlg, &Event::Resized, &text, &grown, held, &metrics);
    assert_eq!(dlg.client(), held, "a window its screen holds back");
    h.event(&mut dlg, &Event::Resized, &text, &grown, big, &metrics);
    assert_eq!(dlg.client(), big, "the window's resize to it stands");

    h.event(&mut dlg, &Event::Resized, &text, &base, big, &metrics);
    assert_eq!(dlg.client(), CLIENT, "at 100% it takes its own size again");
    let wide = (CLIENT.0 + 300, CLIENT.1 + 200);
    h.event(&mut dlg, &Event::Resized, &text, &base, wide, &metrics);
    h.event(&mut dlg, &Event::Resized, &text, &grown, wide, &metrics);
    assert_eq!(
        dlg.client(),
        (wide.0.max(big.0), wide.1.max(big.1)),
        "a dialog sized by hand keeps its size, no smaller than its minimum"
    );
}

#[test]
fn thumb_buttons_step_back_and_forward() {
    use reprisekit::controls::filedlg::{Crumb, Event as E, Folder};
    let listing = |id| Folder {
        id,
        parent: None,
        crumbs: vec![Crumb {
            id,
            label: "Folder".into(),
            depth: 0,
            icon: None,
        }],
        entries: vec![],
    };
    let mut h = Host::default();
    let mut dlg = h.icons.dialog(Fields {
        title: String::new(),
        accept_label: String::new(),
        filters: vec![],
        mode: DlgMode::Open,
        multiple: false,
    });
    dlg.set_listing(listing(1));
    dlg.set_listing(listing(2));
    let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
    let thumb = |button| {
        Event::Pointer(PointerInput::Press {
            x: 0,
            y: 0,
            button,
            time: 0,
            mods: crate::Mods::default(),
        })
    };
    assert!(matches!(
        h.event(
            &mut dlg,
            &thumb(0x113),
            &text,
            &Theme::default(),
            CLIENT,
            &Metrics::default()
        ),
        Step::Out(E::NeedListing(1))
    ));
    dlg.set_listing(listing(1));
    assert!(matches!(
        h.event(
            &mut dlg,
            &thumb(0x114),
            &text,
            &Theme::default(),
            CLIENT,
            &Metrics::default()
        ),
        Step::Out(E::NeedListing(2))
    ));
}

#[test]
fn ctrl_space_toggles_a_file_into_a_multiple_pick() {
    use reprisekit::controls::filedlg::{Crumb, Folder, Hit};
    use reprisekit::controls::shellview;
    let mut dlg = FileDlg::new(
        Fields {
            title: "Open".into(),
            accept_label: "Open".into(),
            filters: vec!["All Files".into()],
            mode: DlgMode::Open,
            multiple: true,
        },
        vec![],
    );
    let file = |name: &str| Entry {
        name: name.into(),
        ..Default::default()
    };
    dlg.set_listing(Folder {
        id: 1,
        parent: None,
        crumbs: vec![Crumb {
            id: 1,
            label: "Folder".into(),
            depth: 0,
            icon: None,
        }],
        entries: vec![file("a.txt"), file("b.txt")],
    });
    let (w, h) = dlg.client();
    let r = Rect::new(0, 0, w, h);
    dlg.click(
        r,
        Some(Hit::Shell(shellview::Hit::Entry(0))),
        Mods::default(),
    );
    let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
    let mut host = Host::default();
    host.event(
        &mut dlg,
        &key(keysym::DOWN, true, None),
        &text,
        &Theme::default(),
        CLIENT,
        &Metrics::default(),
    );
    assert_eq!(dlg.file_name(), "a.txt", "Ctrl+Down moves the focus alone");
    host.event(
        &mut dlg,
        &key(keysym::SPACE, true, Some(" ")),
        &text,
        &Theme::default(),
        CLIENT,
        &Metrics::default(),
    );
    assert_eq!(dlg.file_name(), "\"b.txt\" \"a.txt\"");
}

#[test]
fn resolve_a_plain_name_in_the_open_folder() {
    let t = tmp("plain");
    assert_eq!(
        host_in(&t).resolve("new.txt"),
        Ok(Resolved::File(t.join("new.txt")))
    );
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn resolve_a_folder_name_opens_it() {
    let t = tmp("folder");
    let mut h = host_in(&t);
    match h.resolve("sub") {
        Ok(Resolved::Folder(id, p)) => {
            assert_eq!(p, t.join("sub"));
            assert_eq!(h.folders.path(id), Some(t.join("sub").as_path()));
        }
        r => panic!("expected a folder, got {r:?}"),
    }
    assert!(matches!(h.resolve("."), Ok(Resolved::Folder(_, p)) if p == t));
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn resolve_relative_parent_and_absolute_paths() {
    let t = tmp("rel");
    let mut h = host_in(&t.join("sub"));
    assert_eq!(h.resolve("../a.txt"), Ok(Resolved::File(t.join("a.txt"))));
    assert_eq!(
        h.resolve("../sub/x.txt"),
        Ok(Resolved::File(t.join("sub/x.txt")))
    );
    let abs = t.join("a.txt");
    assert_eq!(
        h.resolve(abs.to_str().unwrap()),
        Ok(Resolved::File(abs.clone()))
    );
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn resolve_expands_the_home_folder() {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap();
    let t = tmp("home");
    let mut h = host_in(&t);
    assert!(matches!(h.resolve("~"), Ok(Resolved::Folder(_, p)) if p == home));
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn a_typed_path_that_does_not_answer_is_checked_once() {
    let t = tmp("dead");
    let mut h = host_in(&t);
    let (answer, gate) = std::sync::mpsc::channel::<()>();
    h.probing = Some((
        t.join("gone"),
        Job::spawn(None, move || {
            gate.recv().ok();
            Probed {
                folder: true,
                parent: true,
                file: Some(true),
            }
        }),
    ));
    let start = std::time::Instant::now();
    assert_eq!(
        h.resolve("gone"),
        Err(format!("{} is not responding.", t.join("gone").display()))
    );
    assert!(start.elapsed() < std::time::Duration::from_secs(30));
    answer.send(()).unwrap();
    assert!(
        matches!(h.resolve("gone"), Ok(Resolved::Folder(_, p)) if p == t.join("gone")),
        "the second Enter takes the first probe's answer"
    );
    assert!(h.probing.is_none());
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn resolve_refuses_a_missing_parent() {
    let t = tmp("missing");
    assert!(host_in(&t).resolve("nope/x.txt").is_err());
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn resolve_in_recent_documents() {
    let t = tmp("recent");
    let mut h = host_in(Path::new(reprisefs::places::RECENT));
    h.alias("a.txt".into(), t.join("a.txt").into_os_string());
    assert_eq!(h.resolve("a.txt"), Ok(Resolved::File(t.join("a.txt"))));
    assert!(h.resolve("new.txt").is_err());
    assert_eq!(
        h.resolve(&t.join("b.txt").to_string_lossy()),
        Ok(Resolved::File(t.join("b.txt"))),
        "a full path still works"
    );
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn a_places_tile_gives_its_folder() {
    let mut h = Host::default();
    let id = h.place(5).expect("Computer has a folder");
    assert_eq!(h.folders.path(id), Some(Path::new("/")));
}

#[test]
fn a_listed_name_that_is_not_utf8_resolves_to_its_real_bytes() {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let t = tmp("latin1");
    let raw = t.join(std::ffi::OsStr::from_bytes(b"caf\xe9.txt"));
    std::fs::write(&raw, "").unwrap();
    let mut h = host_in(&t);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let id = h.folder.unwrap();
    let mut dlg = h.icons.dialog(Fields {
        title: String::new(),
        accept_label: String::new(),
        filters: vec![],
        mode: DlgMode::Open,
        multiple: false,
    });
    h.list(&mut dlg, id, &mut icons, &|_| true);
    let shown = dlg
        .entries()
        .iter()
        .find(|e| e.name.starts_with("caf"))
        .expect("listed")
        .name
        .clone();
    assert_eq!(h.resolve(&shown), Ok(Resolved::File(raw.clone())));
    h.alias(
        "caf?.pdf".into(),
        std::ffi::OsString::from_vec(b"caf\xe9.pdf".to_vec()),
    );
    assert_eq!(
        h.resolve("caf?.pdf"),
        Ok(Resolved::File(
            t.join(std::ffi::OsStr::from_bytes(b"caf\xe9.pdf"))
        ))
    );
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn a_dangling_symlink_is_taken() {
    let t = tmp("link");
    std::os::unix::fs::symlink(t.join("gone"), t.join("dangling")).unwrap();
    assert!(taken(&t.join("dangling")));
    assert!(!taken(&t.join("free.txt")));
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn a_filter_keeps_folders_and_folder_mode_keeps_only_folders() {
    let t = tmp("filter");
    let mut folders = FolderTable::default();
    let id = folders.id(&t);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let names = |f: Folder| f.entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
    let none = |_: &reprisefs::listing::Item| false;
    let f = listed(&mut folders, id, &mut icons, false, none);
    assert_eq!(
        names(f),
        vec!["sub"],
        "a filter that keeps nothing still keeps folders"
    );
    let all = |_: &reprisefs::listing::Item| true;
    let f = listed(&mut folders, id, &mut icons, true, all);
    assert_eq!(names(f), vec!["sub"], "folder mode lists folders only");
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn the_picked_type_filters_the_listing() {
    let t = tmp("types");
    std::fs::write(t.join("bash"), "").unwrap();
    std::fs::write(t.join("b.conf"), "").unwrap();
    let mut h = host_in(&t);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = h.icons.dialog(Fields {
        title: "Open".into(),
        accept_label: "Open".into(),
        filters: vec!["Text Documents (*.txt)".into(), "All Files (*.*)".into()],
        mode: DlgMode::Open,
        multiple: false,
    });
    let names = |d: &FileDlg| {
        let mut n: Vec<String> = d.entries().iter().map(|e| e.name.clone()).collect();
        n.sort();
        n
    };
    let keep = type_keep(&dlg);
    h.ensure_listed(&mut dlg, &mut icons, &keep);
    assert_eq!(names(&dlg), ["a.txt", "sub"]);
    dlg.set_filter(1);
    let id = h.folder.unwrap();
    let keep = type_keep(&dlg);
    h.list(&mut dlg, id, &mut icons, &keep);
    assert_eq!(names(&dlg), ["a.txt", "b.conf", "bash", "sub"]);
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn a_paste_that_moves_files_of_type_lists_its_rows_before_the_next_event() {
    use reprisekit::controls::filedlg::Hit;
    use reprisekit::controls::shellview;
    let t = tmp("pasted");
    for f in ["a.png", "b.png", "c.jpg"] {
        std::fs::write(t.join(f), "").unwrap();
    }
    let mut h = host_in(&t);
    let mut ctx = ctx();
    let mut dlg = h.icons.dialog(Fields {
        title: "Save As".into(),
        accept_label: "Save".into(),
        filters: vec!["PNG (*.png)".into(), "JPEG (*.jpg;*.jpeg)".into()],
        mode: DlgMode::Save,
        multiple: false,
    });
    let names = |d: &FileDlg| {
        d.entries()
            .iter()
            .map(|e| e.name.clone())
            .collect::<Vec<_>>()
    };
    let keep = type_keep(&dlg);
    h.ensure_listed(&mut dlg, &mut ctx.icons, &keep);
    assert!(names(&dlg).contains(&"a.png".to_string()));
    dlg.ask_paste();
    assert!(dlg.paste("x.jpg"), "File name has the focus");
    assert_eq!(dlg.filter(), 1);
    assert!(h.type_moved(&dlg), "the rows are still the PNG listing");

    let changed = Event::FieldDropped(reprisekit::controls::form::Event::Changed(
        crate::fielddrop::FILE_NAME,
    ));
    let (text, theme) = (ctx.text.clone(), ctx.forms());
    h.drive(&mut dlg, &changed, &text, &theme, &mut ctx);
    assert!(!h.type_moved(&dlg));
    let rows = names(&dlg);
    assert!(!rows.iter().any(|n| n.ends_with(".png")), "{rows:?}");
    let jpg = rows
        .iter()
        .position(|n| n == "c.jpg")
        .expect("c.jpg listed");
    let (w, hh) = dlg.client();
    let hit = Some(Hit::Shell(shellview::Hit::Entry(jpg)));
    dlg.click(Rect::new(0, 0, w, hh), hit, Mods::default());
    assert_eq!(dlg.file_name(), "c.jpg", "a click lands on the row drawn");
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn a_metadata_change_in_the_folder_shown_reads_it_again() {
    let t = tmp("gvfs");
    let mut h = host_in(&t);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = h.icons.dialog(Fields {
        title: "Open".into(),
        accept_label: "Open".into(),
        filters: vec![],
        mode: DlgMode::Open,
        multiple: false,
    });
    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
    let none = BTreeSet::new();
    h.read_again(
        &none,
        &BTreeSet::from([PathBuf::from("/srv/elsewhere/sub")]),
    );
    assert!(h.reading.is_none(), "a change in another folder is left");
    h.read_again(&none, &BTreeSet::from([t.join("sub")]));
    assert!(
        h.reading.is_some(),
        "a change to a subfolder reads the folder again"
    );
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn a_typed_pattern_lists_through_it() {
    use reprisekit::controls::filedlg::Event as E;
    let t = tmp("wildcard");
    std::fs::write(t.join("bash"), "").unwrap();
    std::fs::write(t.join("sub/x.conf"), "").unwrap();
    std::fs::write(t.join("sub/y.txt"), "").unwrap();
    let mut h = host_in(&t);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = h.icons.dialog(Fields {
        title: "Open".into(),
        accept_label: "Open".into(),
        filters: vec!["Text Documents (*.txt)".into(), "All Files (*.*)".into()],
        mode: DlgMode::Open,
        multiple: false,
    });
    let keep = type_keep(&dlg);
    h.ensure_listed(&mut dlg, &mut icons, &keep);
    let names = |d: &FileDlg| {
        let mut n: Vec<String> = d.entries().iter().map(|e| e.name.clone()).collect();
        n.sort();
        n
    };
    let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
    let accept = |h: &mut Host, dlg: &mut FileDlg, typed: &str| {
        dlg.type_file_name(typed);
        h.event(
            dlg,
            &key(keysym::RETURN, false, None),
            &text,
            &Theme::default(),
            CLIENT,
            &Metrics::default(),
        )
    };
    let Step::Out(E::NeedListing(id)) = accept(&mut h, &mut dlg, "*") else {
        panic!("a bare pattern relists the open folder");
    };
    assert_eq!(Some(id), h.folder);
    h.list(&mut dlg, id, &mut icons, &keep);
    assert_eq!(names(&dlg), ["a.txt", "bash", "sub"], "* shows every file");
    let Step::Out(E::NeedListing(id)) =
        accept(&mut h, &mut dlg, &format!("{}/sub/*.conf", t.display()))
    else {
        panic!("a folder part lists that folder");
    };
    h.list(&mut dlg, id, &mut icons, &keep);
    assert_eq!(names(&dlg), ["x.conf"]);
    assert_eq!(dlg.file_name(), "*.conf");
    match accept(&mut h, &mut dlg, "nowhere/*.txt") {
        Step::Out(E::Accept(n)) => assert_eq!(n, ["nowhere/*.txt"]),
        s => panic!("expected Accept, got {s:?}"),
    }
    assert_eq!(dlg.file_name(), "nowhere/*.txt", "the field as typed");
    assert_eq!(dlg.wildcard(), Some("*.conf"), "the filter stays");
    assert_eq!(names(&dlg), ["x.conf"], "the listing stays");
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn place_icons_land_on_the_tiles_in_order() {
    let one = || Some(Canvas::new(1, 1));
    let icons = Icons {
        places: [one(), None, one(), None, one(), None],
        ..Icons::default()
    };
    let places = icons.places();
    let got: Vec<bool> = places.iter().map(|p| p.icon.is_some()).collect();
    assert_eq!(got, [true, false, true, false, true, false]);
}

#[test]
fn a_listed_subfolder_carries_a_resolvable_id_and_hidden_entries_are_left_out() {
    let t = std::env::temp_dir().join(format!("repriseapp-filedlg-{}", std::process::id()));
    std::fs::create_dir_all(t.join("sub")).unwrap();
    std::fs::write(t.join("a.txt"), "").unwrap();
    std::fs::write(t.join(".hidden"), "").unwrap();
    let mut folders = FolderTable::default();
    let id = folders.id(&t);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let f = listed(&mut folders, id, &mut icons, false, |_| true);
    let mut names: Vec<_> = f.entries.iter().map(|e| e.name.as_str()).collect();
    names.sort();
    assert_eq!(names, ["a.txt", "sub"]);
    let sub = f.entries.iter().find(|e| e.is_dir).expect("sub");
    assert_eq!(folders.path(sub.id), Some(t.join("sub").as_path()));
    assert_eq!(f.parent.and_then(|p| folders.path(p)), t.parent());
    let mut h = Host::default();
    let mut dlg = open_dlg(&mut h);
    h.list(&mut dlg, 99, &mut icons, &|_: &Item| true);
    assert!(
        dlg.folder().is_none(),
        "an id that does not resolve lists nothing"
    );
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn the_wheel_scrolls_the_view_under_the_pointer() {
    use reprisekit::controls::filedlg::{Crumb, Folder, Hit};
    use reprisekit::controls::shellview::{self, Entry};
    use reprisekit::pointer::WHEEL_ROWS;
    let mut dlg = FileDlg::new(
        Fields {
            title: "Open".into(),
            accept_label: "Open".into(),
            filters: vec!["All Files".into()],
            mode: DlgMode::Open,
            multiple: false,
        },
        vec![],
    );
    dlg.set_listing(Folder {
        id: 1,
        parent: None,
        crumbs: vec![Crumb {
            id: 1,
            label: "Folder".into(),
            depth: 0,
            icon: None,
        }],
        entries: (0..60)
            .map(|i| Entry {
                name: format!("f{i:02}.txt"),
                ..Default::default()
            })
            .collect(),
    });
    let (w, h) = dlg.client();
    let r = Rect::new(0, 0, w, h);
    dlg.click(r, Some(Hit::ToolBar(3)), Mods::default());
    dlg.click(r, Some(Hit::ViewsItem(5)), Mods::default());
    let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
    let (x, y) = (0..h)
        .step_by(4)
        .flat_map(|y| (0..w).step_by(4).map(move |x| (x, y)))
        .find(|&(x, y)| {
            matches!(
                dlg.hit(&text, 11, r, x, y),
                Some(Hit::Shell(shellview::Hit::Entry(_)))
            )
        })
        .expect("an entry is on screen");
    let wheel = |x, y, rows| Event::Pointer(PointerInput::Scroll { x, y, rows });
    let mut host = Host::default();
    assert!(matches!(
        host.event(
            &mut dlg,
            &wheel(x, y, -WHEEL_ROWS),
            &text,
            &Theme::default(),
            CLIENT,
            &Metrics::default()
        ),
        Step::None
    ));
    assert!(matches!(
        host.event(
            &mut dlg,
            &wheel(x, y, WHEEL_ROWS),
            &text,
            &Theme::default(),
            CLIENT,
            &Metrics::default()
        ),
        Step::Redraw
    ));
    assert!(matches!(
        host.event(
            &mut dlg,
            &wheel(1, 1, WHEEL_ROWS),
            &text,
            &Theme::default(),
            CLIENT,
            &Metrics::default()
        ),
        Step::None
    ));
}

const FOLDER: u32 = 0xff20_40c0;
const TEXT: u32 = 0xffc0_4020;
/// The generic document, apart from TEXT: a theme's text-plain that is a copy of it does not count.
const GENERIC: u32 = 0xff40_4040;
const PICTURE: u32 = 0xff20_a040;
const PIXELS: u32 = 0xffe0_c000;
const PROGRAM: u32 = 0xff80_80ff;

fn png(path: &Path, w: u32, h: u32, argb: u32) {
    let [a, r, g, b] = argb.to_be_bytes();
    image::RgbaImage::from_pixel(w, h, image::Rgba([r, g, b, a]))
        .save(path)
        .unwrap();
}

/// An icon theme drawing "folder", "text-x-generic", "text-plain", "image-x-generic" and
/// "application-x-executable" in flat colours at
/// 16, 32 and 48 px.
fn flat_icons(t: &Path) -> IconCache {
    let root = t.join("icons");
    let theme = root.join("flat");
    let dirs = ["16x16/places", "32x32/places", "48x48/places"];
    let mut index = format!("[Icon Theme]\nName=Flat\nDirectories={}\n", dirs.join(","));
    for (d, px) in dirs.iter().zip([16, 32, 48]) {
        index += &format!("\n[{d}]\nSize={px}\nType=Fixed\n");
        std::fs::create_dir_all(theme.join(d)).unwrap();
        for (name, argb) in [
            ("folder", FOLDER),
            ("text-x-generic", GENERIC),
            ("text-plain", TEXT),
            ("image-x-generic", PICTURE),
            ("application-x-executable", PROGRAM),
            ("computer", FOLDER),
            ("go-up", FOLDER),
        ] {
            png(&theme.join(d).join(format!("{name}.png")), px, px, argb);
        }
    }
    std::fs::write(theme.join("index.theme"), index).unwrap();
    IconCache::new(reprisekit::icontheme::IconTheme::load("flat", &[root]))
}

/// `t` holds a folder, a 2 KB text file and a 40x30 picture.
fn pictures_folder() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("list");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("notes.txt"), [b'x'; 2048]).unwrap();
    png(&dir.join("pic.png"), 40, 30, PIXELS);
    t
}

fn open_dlg(h: &mut Host) -> FileDlg {
    h.icons.dialog(Fields {
        title: "Open".into(),
        accept_label: "Open".into(),
        filters: vec!["All Files".into()],
        mode: DlgMode::Open,
        multiple: false,
    })
}

fn entry<'a>(dlg: &'a FileDlg, name: &str) -> &'a Entry {
    dlg.entries().iter().find(|e| e.name == name).expect(name)
}

fn colour(icon: &Option<std::rc::Rc<Canvas>>) -> Option<(u32, u32)> {
    icon.as_ref()
        .map(|c| (c.width, c.get(c.width as i32 / 2, c.height as i32 / 2)))
}

/// Picks `mode` from Views the way a click does.
fn view(h: &mut Host, dlg: &mut FileDlg, mode: Mode) {
    let i = [
        Mode::LargeThumbnails,
        Mode::Thumbnails,
        Mode::Tiles,
        Mode::Icons,
        Mode::List,
        Mode::Details,
    ]
    .iter()
    .position(|m| *m == mode)
    .unwrap();
    let (w, ht) = dlg.client();
    let r = Rect::new(0, 0, w, ht);
    dlg.click(r, Some(Hit::ToolBar(3)), Mods::default());
    dlg.click(r, Some(Hit::ViewsItem(i)), Mods::default());
    h.ask_thumbs(dlg);
}

/// Takes thumbnails and icon files until some are in.
fn settle_thumbs(h: &mut Host, dlg: &mut FileDlg, icons: &mut IconCache) {
    for _ in 0..500 {
        if h.take_thumbs(dlg, icons) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("nothing arrived");
}

fn thumbs_without_cache(h: &mut Host) {
    h.thumbs = Some(Thumbs::new(
        std::sync::Arc::new(crate::decode::Decoders::default_set()),
        None,
        false,
        crate::Waker::noop(),
    ));
}

#[test]
fn a_listing_gives_entries_their_icons_at_every_size_and_tiles_lines() {
    let t = pictures_folder();
    let mut icons = flat_icons(t.path());
    let mut h = host_in(&t.path().join("list"));
    let mut dlg = open_dlg(&mut h);
    h.ensure_listed(&mut dlg, &mut icons, &|_| true);
    let sizes = |e: &Entry| [&e.icon, &e.icon32, &e.icon48].map(colour);
    let folder = entry(&dlg, "sub");
    assert_eq!(
        sizes(folder),
        [Some((16, FOLDER)), Some((32, FOLDER)), Some((48, FOLDER))]
    );
    assert!(folder.detail.is_empty(), "a folder's tile names it alone");
    let notes = entry(&dlg, "notes.txt");
    assert_eq!(
        sizes(notes),
        [Some((16, TEXT)), Some((32, TEXT)), Some((48, TEXT))]
    );
    assert_eq!(notes.detail, [notes.kind.clone(), "2 KB".into()]);
    let pic = entry(&dlg, "pic.png");
    assert_eq!(
        sizes(pic),
        [
            Some((16, PICTURE)),
            Some((32, PICTURE)),
            Some((48, PICTURE))
        ]
    );
    assert!(pic.thumb.is_none(), "no thumbnail before it is decoded");
    assert_eq!(pic.detail[0], pic.kind);
}

#[test]
fn with_exec_icon_every_file_with_an_execute_bit_wears_the_program_icon() {
    use std::os::unix::fs::PermissionsExt;
    let t = pictures_folder();
    let dir = t.path().join("list");
    let notes = dir.join("notes.txt");
    std::fs::set_permissions(&notes, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut icons = flat_icons(t.path());
    for exec_icon in [false, true] {
        let mut h = host_in(&dir);
        h.exec_icon = exec_icon;
        let mut dlg = open_dlg(&mut h);
        h.ensure_listed(&mut dlg, &mut icons, &|_| true);
        let want = if exec_icon { PROGRAM } else { TEXT };
        assert_eq!(colour(&entry(&dlg, "notes.txt").icon), Some((16, want)));
        assert_eq!(colour(&entry(&dlg, "sub").icon), Some((16, FOLDER)));
        assert_eq!(colour(&entry(&dlg, "pic.png").icon), Some((16, PICTURE)));
    }
}

/// A theme of SVGs drawing `names` in flat colours, plus `folder-music`, an SVG that never
/// decodes.
fn svg_icons(t: &Path, names: &[(&str, u32)]) -> IconCache {
    let root = t.join("svgicons");
    let dir = root.join("svg/scalable/places");
    std::fs::create_dir_all(&dir).unwrap();
    let index = "[Icon Theme]\nName=Svg\nDirectories=scalable/places\n\n[scalable/places]\nSize=48\nMinSize=8\nMaxSize=512\nType=Scalable\n";
    std::fs::write(root.join("svg/index.theme"), index).unwrap();
    for (name, argb) in names {
        let rgb = argb & 0xff_ffff;
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"48\"><rect width=\"48\" height=\"48\" fill=\"#{rgb:06x}\"/></svg>"
        );
        std::fs::write(dir.join(format!("{name}.svg")), svg).unwrap();
    }
    std::fs::write(dir.join("folder-music.svg"), "<svg").unwrap();
    IconCache::new(reprisekit::icontheme::IconTheme::load("svg", &[root]))
}

/// A folder of cold SVG icons lists before any decode: its entries, the places and the toolbar
/// wear blank stand-ins, then their icons once they land. A folder whose own icon decodes at no
/// size is read again and wears the plain folder.
#[test]
fn cold_svg_icons_land_on_the_dialog_and_a_broken_own_icon_gives_way() {
    let t = pictures_folder();
    let dir = t.path().join("list");
    std::fs::create_dir(dir.join("music")).unwrap();
    reprisefs::meta::set_folder_icon(&dir.join("music"), Some("folder-music")).unwrap();
    let mut icons = svg_icons(
        t.path(),
        &[
            ("folder", FOLDER),
            ("text-x-generic", GENERIC),
            ("text-plain", TEXT),
            ("image-x-generic", PICTURE),
            ("application-x-executable", PROGRAM),
            ("computer", FOLDER),
            ("go-up", FOLDER),
        ],
    );
    let mut h = host_in(&dir);
    h.icons.prime(&mut icons);
    let mut dlg = open_dlg(&mut h);
    h.ensure_listed(&mut dlg, &mut icons, &|_| true);
    let sizes = |dlg: &FileDlg, name: &str| {
        let e = entry(dlg, name);
        [&e.icon, &e.icon32, &e.icon48].map(colour)
    };
    let each = |c| [Some((16, c)), Some((32, c)), Some((48, c))];
    for name in ["sub", "music", "notes.txt"] {
        assert_eq!(sizes(&dlg, name), each(0), "{name} wears a blank stand-in");
    }
    let up = |h: &Host| h.icons.toolbar[1].as_ref().map(|c| c.get(8, 8));
    assert_eq!(up(&h), Some(0), "Up wears a blank stand-in");
    assert!(!h.take_thumbs(&mut dlg, &mut icons), "nothing landed yet");

    assert!(crate::iconjobs::decode_now(&mut icons));
    for _ in 0..500 {
        crate::iconjobs::decode_now(&mut icons);
        h.take_thumbs(&mut dlg, &mut icons);
        if sizes(&dlg, "music") == each(FOLDER) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(sizes(&dlg, "sub"), each(FOLDER));
    assert_eq!(sizes(&dlg, "notes.txt"), each(TEXT));
    assert_eq!(sizes(&dlg, "music"), each(FOLDER), "the plain folder");
    assert_eq!(up(&h), Some(FOLDER));
    let want = open_dlg(&mut h);
    assert_eq!(
        dlg.places()
            .iter()
            .map(|p| p.icon.clone())
            .collect::<Vec<_>>(),
        want.places()
            .iter()
            .map(|p| p.icon.clone())
            .collect::<Vec<_>>(),
        "the places wear their landed icons"
    );
    assert!(!h.icons.waiting);
}

/// A program primes its icons on every event, the wake a landed icon sends included, so the
/// places take the icon its prime fetched.
#[test]
fn a_place_icon_the_program_fetched_first_still_lands_on_the_dialog() {
    let t = pictures_folder();
    let mut icons = svg_icons(t.path(), &[("computer", FOLDER), ("folder", FOLDER)]);
    let mut h = host_in(&t.path().join("list"));
    h.icons.prime(&mut icons);
    let mut dlg = open_dlg(&mut h);
    let worn = |dlg: &FileDlg| {
        dlg.places()
            .iter()
            .map(|p| p.icon.clone())
            .collect::<Vec<_>>()
    };
    let blank = worn(&dlg);
    assert!(crate::iconjobs::decode_now(&mut icons));
    h.icons.prime(&mut icons);
    assert!(
        h.take_thumbs(&mut dlg, &mut icons),
        "the landed icons are taken"
    );
    assert_ne!(worn(&dlg), blank);
    assert_eq!(worn(&dlg), worn(&open_dlg(&mut h)));
}

/// The box over the dialog wears a blank stand-in while its cold SVG icon decodes, then the icon.
/// An icon that decodes at no size leaves the box without one.
#[test]
fn a_box_icon_lands_off_the_loop_and_a_broken_one_leaves_none() {
    let t = tempfile::tempdir().unwrap();
    let mut icons = svg_icons(t.path(), &[("user-trash-full", TEXT)]);
    let broken = t
        .path()
        .join("svgicons/svg/scalable/places/dialog-error.svg");
    std::fs::write(broken, "<svg").unwrap();
    let mut h = host_in(t.path());
    let mid = |h: &Host| {
        let icon = h.asking().and_then(|m| m.fields.icon.as_ref());
        icon.map(|c| c.get(16, 16))
    };
    for (icon, want) in [("user-trash-full", Some(TEXT)), ("dialog-error", None)] {
        h.ask.drain();
        h.ask.ask(ok_box("Text"), Pending::new(icon, Then::Nothing));
        assert!(h.prime_box(&mut icons));
        assert_eq!(mid(&h), Some(0), "{icon}: a blank stand-in");
        assert!(!h.prime_box(&mut icons) && !h.box_landed(&mut icons));
        assert!(crate::iconjobs::decode_now(&mut icons));
        assert!(
            h.box_landed(&mut icons),
            "{icon}: the landing asks for the box"
        );
        assert!(h.prime_box(&mut icons));
        assert_eq!(mid(&h), want, "{icon}");
        assert!(!h.box_landed(&mut icons));
    }
}

/// A new icon theme gives the listed entries its icons without listing the folder again,
/// each named anew: a folder whose own icon the old theme lacked wears it now.
#[test]
fn a_new_icon_theme_gives_the_listed_entries_its_icons() {
    let t = pictures_folder();
    let dir = t.path().join("list");
    std::fs::create_dir(dir.join("music")).unwrap();
    reprisefs::meta::set_folder_icon(&dir.join("music"), Some("folder-music")).unwrap();
    let mut icons = flat_icons(t.path());
    let mut h = host_in(&dir);
    let mut dlg = open_dlg(&mut h);
    h.ensure_listed(&mut dlg, &mut icons, &|_| true);
    let wake = crate::Waker::noop();
    h.follow_scale(&mut dlg, 1, &mut icons, &wake);
    let sizes = |dlg: &FileDlg, name: &str| {
        let e = entry(dlg, name);
        [&e.icon, &e.icon32, &e.icon48].map(colour)
    };
    assert_eq!(sizes(&dlg, "sub")[0], Some((16, FOLDER)));
    assert_eq!(
        sizes(&dlg, "music")[0],
        Some((16, FOLDER)),
        "flat has no folder-music"
    );
    view(&mut h, &mut dlg, Mode::List);
    let shown = dlg.entries().to_vec();

    let other = t.path().join("other");
    let theme = other.join("dark");
    let dirs = ["16x16/places", "32x32/places", "48x48/places"];
    let mut index = format!("[Icon Theme]\nName=Dark\nDirectories={}\n", dirs.join(","));
    for (d, px) in dirs.iter().zip([16, 32, 48]) {
        index += &format!("\n[{d}]\nSize={px}\nType=Fixed\n");
        std::fs::create_dir_all(theme.join(d)).unwrap();
        png(&theme.join(d).join("folder.png"), px, px, PICTURE);
        png(&theme.join(d).join("folder-music.png"), px, px, TEXT);
    }
    std::fs::write(theme.join("index.theme"), index).unwrap();
    let mut dark = IconCache::new(reprisekit::icontheme::IconTheme::load("dark", &[other]));
    h.follow_scale(&mut dlg, 1, &mut dark, &wake);
    settle_thumbs(&mut h, &mut dlg, &mut dark);
    let each = |c| [Some((16, c)), Some((32, c)), Some((48, c))];
    assert_eq!(sizes(&dlg, "sub"), each(PICTURE));
    assert_eq!(sizes(&dlg, "music"), each(TEXT));
    let names = |e: &[Entry]| e.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(dlg.entries()), names(&shown), "the same entries");
    assert_eq!(dlg.view(), Mode::List, "the view stays");
    assert!(h.reading.is_none(), "no listing to show");
}

#[test]
fn tiles_show_a_pictures_size_and_thumbnails_its_thumbnail() {
    let t = pictures_folder();
    let mut icons = flat_icons(t.path());
    let mut h = host_in(&t.path().join("list"));
    thumbs_without_cache(&mut h);
    let mut dlg = open_dlg(&mut h);
    h.ensure_listed(&mut dlg, &mut icons, &|_| true);
    let path = t.path().join("list/pic.png");
    let asked = |h: &Host| h.thumbs.as_ref().unwrap().asked(&path, 1);
    assert!(!asked(&h), "List decodes nothing");
    view(&mut h, &mut dlg, Mode::Tiles);
    assert!(asked(&h));
    settle_thumbs(&mut h, &mut dlg, &mut icons);
    let pic = entry(&dlg, "pic.png");
    assert!(pic.thumb.is_none(), "Tiles draws the 48 px icon");
    assert_eq!(pic.detail, ["40 x 30".to_string(), pic.kind.clone()]);
    h.ask_thumbs(&dlg);
    assert!(!asked(&h), "the size is not asked for again");

    view(&mut h, &mut dlg, Mode::Thumbnails);
    assert!(asked(&h));
    settle_thumbs(&mut h, &mut dlg, &mut icons);
    let pic = entry(&dlg, "pic.png");
    let thumb = pic.thumb.as_ref().expect("the picture's thumbnail");
    assert_eq!((thumb.width, thumb.height), (40, 30), "never upscaled");
    assert_eq!(thumb.get(20, 15), PIXELS);
    assert_eq!(pic.detail, ["40 x 30".to_string(), pic.kind.clone()]);
    assert!(entry(&dlg, "notes.txt").thumb.is_none());

    view(&mut h, &mut dlg, Mode::LargeThumbnails);
    assert!(entry(&dlg, "pic.png").thumb.is_none(), "of the other size");
    assert!(asked(&h), "asked for at the larger size");
    settle_thumbs(&mut h, &mut dlg, &mut icons);
    assert!(entry(&dlg, "pic.png").thumb.is_some());
}

#[test]
fn a_relist_in_tiles_keeps_a_pictures_size() {
    let t = pictures_folder();
    let mut icons = flat_icons(t.path());
    let mut h = host_in(&t.path().join("list"));
    thumbs_without_cache(&mut h);
    let mut dlg = open_dlg(&mut h);
    h.ensure_listed(&mut dlg, &mut icons, &|_| true);
    view(&mut h, &mut dlg, Mode::Tiles);
    settle_thumbs(&mut h, &mut dlg, &mut icons);

    std::fs::write(t.path().join("list/new.txt"), "").unwrap();
    let id = h.folder.unwrap();
    h.list(&mut dlg, id, &mut icons, &|_| true);
    assert!(has(&dlg, "new.txt"), "the folder is listed again");
    assert_eq!(entry(&dlg, "pic.png").detail[0], "40 x 30");
    let path = t.path().join("list/pic.png");
    assert!(
        !h.thumbs.as_ref().unwrap().asked(&path, 1),
        "the size is not asked for again"
    );
}

#[test]
fn thumbnail_requests_follow_the_dialogs_view() {
    use reprisekit::controls::filedlg::Event as E;
    const PICTURES: usize = 5000;
    let t = tempfile::tempdir().unwrap();
    for i in 0..PICTURES {
        std::fs::write(t.path().join(format!("{i:04}.png")), "x").unwrap();
    }
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut h = host_in(t.path());
    thumbs_without_cache(&mut h);
    let mut dlg = open_dlg(&mut h);
    h.ensure_listed(&mut dlg, &mut icons, &|_| true);
    view(&mut h, &mut dlg, Mode::Thumbnails);
    let paths = h.pictures.paths.clone();
    assert_eq!(paths.len(), PICTURES);
    let asked = |h: &Host| -> Vec<PathBuf> {
        let worker = h.thumbs.as_ref().unwrap();
        (paths.iter())
            .filter(|p| worker.asked(p, 1))
            .cloned()
            .collect()
    };
    let near = dlg.near_view().len();
    assert!(near < PICTURES / 10, "{near} entries near the view");
    let first = asked(&h).len();
    assert!(first > 0 && first <= near, "{first} asked");

    let (w, ht) = dlg.client();
    let r = Rect::new(0, 0, w, ht);
    let held = |dlg: &FileDlg| -> usize {
        (dlg.entries().iter())
            .filter_map(|e| e.thumb.as_ref())
            .map(|t| std::mem::size_of_val(t.pixels.as_slice()))
            .sum()
    };
    let mut held_most = 0;
    loop {
        for path in asked(&h) {
            h.thumbs.as_ref().unwrap().deliver(crate::thumbs::Done {
                sized: true,
                path,
                thumb: Canvas::new(94, 71),
                dims: (800, 600),
                generation: h.pictures.generation,
                scale: 1,
            });
        }
        h.take_thumbs(&mut dlg, &mut icons);
        held_most = held_most.max(held(&dlg));
        let hit = Some(Hit::Shell(shellview::Hit::Background));
        if matches!(
            dlg.wheel(r, hit, 4 * reprisekit::pointer::WHEEL_ROWS),
            E::None
        ) {
            break;
        }
        h.ask_thumbs(&dlg);
        let now = asked(&h).len();
        assert!(now <= dlg.near_view().len(), "{now} asked after a scroll");
    }
    let last = &dlg.entries()[PICTURES - 1];
    assert!(last.thumb.is_some(), "the last picture shows");
    assert!(
        held_most <= shellview::THUMB_BUDGET,
        "{held_most} bytes of thumbnails held"
    );
    assert!(
        dlg.entries()[1].thumb.is_none(),
        "the second picture's went"
    );
}

#[test]
fn a_new_draw_scale_replaces_the_thumbnails_made_at_the_old_one() {
    let t = pictures_folder();
    let mut icons = flat_icons(t.path());
    let mut h = host_in(&t.path().join("list"));
    thumbs_without_cache(&mut h);
    let mut dlg = open_dlg(&mut h);
    h.ensure_listed(&mut dlg, &mut icons, &|_| true);
    view(&mut h, &mut dlg, Mode::Thumbnails);
    settle_thumbs(&mut h, &mut dlg, &mut icons);
    let wake = crate::Waker::noop();
    h.follow_scale(&mut dlg, 1, &mut icons, &wake);
    assert!(h.thumbs.as_mut().unwrap().drain().is_empty(), "same scale");

    icons.set_scale(2);
    h.follow_scale(&mut dlg, 2, &mut icons, &wake);
    let kept = entry(&dlg, "pic.png").thumb.as_ref().expect("still shown");
    assert_eq!(kept.scale(), 1);
    settle_thumbs(&mut h, &mut dlg, &mut icons);
    let thumb = entry(&dlg, "pic.png").thumb.as_ref().expect("the new one");
    assert_eq!((thumb.scale(), thumb.device_size()), (2, (80, 60)));
}

#[test]
fn a_new_draw_scale_fetches_the_places_and_toolbar_icons_again() {
    let t = pictures_folder();
    let mut icons = flat_icons(t.path());
    let mut h = host_in(&t.path().join("list"));
    h.icons.prime(&mut icons);
    let mut dlg = open_dlg(&mut h);
    let wake = crate::Waker::noop();
    let fresh = |icons: &mut IconCache| {
        let mut f = Host::default();
        f.icons.prime(icons);
        let scales =
            [&f.icons.places[5], &f.icons.toolbar[1]].map(|c| c.as_ref().map(Canvas::scale));
        (open_dlg(&mut f), scales)
    };

    h.follow_scale(&mut dlg, 1, &mut icons, &wake);
    icons.set_scale(2);
    h.icons.prime(&mut icons);
    h.follow_scale(&mut dlg, 2, &mut icons, &wake);
    let (mut want, scales) = fresh(&mut icons);
    h.wear_drives(&mut want);
    assert_eq!(scales, [Some(2), Some(2)], "Computer's tile and Up");
    assert!(dlg == want, "the dialog wears the scale 2 icons");

    icons.set_scale(1);
    h.follow_scale(&mut dlg, 1, &mut icons, &wake);
    let mut want = fresh(&mut icons).0;
    h.wear_drives(&mut want);
    assert!(dlg == want, "and the scale 1 ones again");
}

/// At 200% text the places tiles wear 64 px icons and the toolbar 32 px ones, Views too
/// (the theme's grown or the drawn one); back at 100% they are 32 and 16 px again.
#[test]
fn a_text_size_change_fetches_the_places_and_toolbar_icons_grown() {
    let t = pictures_folder();
    let mut icons = flat_icons(t.path());
    let mut h = host_in(&t.path().join("list"));
    h.icons.prime(&mut icons);
    let mut dlg = open_dlg(&mut h);
    let wake = crate::Waker::noop();
    let widths = |h: &Host| {
        [&h.icons.places[5], &h.icons.toolbar[1], &h.icons.toolbar[3]]
            .map(|c| c.as_ref().map(|c| c.width))
    };
    h.follow_scale(&mut dlg, 1, &mut icons, &wake);
    assert_eq!(widths(&h), [Some(32), Some(16), Some(16)], "at 100%");

    dlg.set_text(TextUnits::new(22, 11));
    h.follow_scale(&mut dlg, 1, &mut icons, &wake);
    assert_eq!(widths(&h), [Some(64), Some(32), Some(32)], "at 200%");
    let mut grown = open_dlg(&mut h);
    grown.set_text(TextUnits::new(22, 11));
    h.wear_drives(&mut grown);
    assert!(dlg == grown, "the dialog wears the grown icons");

    dlg.set_text(TextUnits::ONE);
    h.follow_scale(&mut dlg, 1, &mut icons, &wake);
    assert_eq!(widths(&h), [Some(32), Some(16), Some(16)], "at 100% again");
}

/// The Look in field wears the folder icon whether the folder lists before or after the
/// dialog first draws, grown to 32 px at 200% text.
#[test]
fn the_look_in_field_wears_a_folder_icon() {
    let t = pictures_folder();
    let mut icons = flat_icons(t.path());
    let wake = crate::Waker::noop();
    let worn = |h: &Host, dlg: &FileDlg| {
        let mut want = dlg.clone();
        want.set_folder_icon(h.icons.folder.clone());
        *dlg == want
    };
    let mut h = host_in(&t.path().join("list"));
    let mut dlg = open_dlg(&mut h);
    h.ensure_listed(&mut dlg, &mut icons, &|_| true);
    h.follow_scale(&mut dlg, 1, &mut icons, &wake);
    let folder = h.icons.folder.as_ref().map(|c| (c.width, c.get(8, 8)));
    assert_eq!(folder, Some((16, FOLDER)));
    assert!(worn(&h, &dlg), "listed before the first draw");

    h.list(&mut dlg, h.folder.unwrap(), &mut icons, &|_| true);
    assert!(worn(&h, &dlg), "listed again after it");

    dlg.set_text(TextUnits::new(22, 11));
    h.follow_scale(&mut dlg, 1, &mut icons, &wake);
    assert_eq!(h.icons.folder.as_ref().map(|c| c.width), Some(32));
    assert!(worn(&h, &dlg), "grown at 200%");
}

#[test]
fn a_look_in_drive_wears_its_kinds_icon() {
    use reprisefs::places::{DriveKind, Gadget};
    let mut icons = Icons::default();
    for (i, icon) in icons.links.iter_mut().enumerate() {
        *icon = Some(Canvas::new(i as u32 + 1, 1));
    }
    let width = |d: DriveKind| icons.link(LinkKind::Drive(d)).map(|c| c.width);
    let at = |name: &str| {
        LINK_ICONS
            .iter()
            .position(|&n| n == name)
            .map(|i| i as u32 + 1)
    };
    assert_eq!(width(DriveKind::Local), at("drive-harddisk"));
    assert_eq!(width(DriveKind::Optical), at("media-optical"));
    assert_eq!(width(DriveKind::Network), at("folder-remote"));
    assert_eq!(width(DriveKind::Removable), at("drive-removable-media"));
    assert_eq!(width(DriveKind::Server), at("network-server"));
    assert_eq!(width(DriveKind::Portable(Gadget::Phone)), at("phone"));
    assert_eq!(
        width(DriveKind::Portable(Gadget::Camera)),
        at("camera-photo")
    );
    assert_eq!(
        width(DriveKind::Portable(Gadget::Player)),
        at("multimedia-player")
    );
}

#[test]
fn a_new_icon_theme_gives_the_places_and_toolbar_its_icons() {
    let t = pictures_folder();
    let mut icons = flat_icons(t.path());
    let mut h = host_in(&t.path().join("list"));
    h.icons.prime(&mut icons);
    let mut dlg = open_dlg(&mut h);
    let wake = crate::Waker::noop();
    h.follow_scale(&mut dlg, 1, &mut icons, &wake);

    let other = t.path().join("other");
    let theme = other.join("dark");
    let dir = theme.join("32x32/places");
    std::fs::create_dir_all(&dir).unwrap();
    png(&dir.join("computer.png"), 32, 32, TEXT);
    let index = "[Icon Theme]\nName=Dark\nDirectories=32x32/places\n\n[32x32/places]\nSize=32\nType=Fixed\n";
    std::fs::write(theme.join("index.theme"), index).unwrap();
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("dark", &[other]));
    h.follow_scale(&mut dlg, 1, &mut icons, &wake);

    let mut fresh = Host::default();
    fresh.icons.prime(&mut icons);
    let computer = fresh.icons.places[5].as_ref().expect("the dark Computer");
    assert_eq!(
        computer.get(16, 16),
        TEXT,
        "Computer's tile from the dark theme"
    );
    assert!(fresh.icons.toolbar[1].is_none(), "the dark theme has no Up");
    let mut want = open_dlg(&mut fresh);
    h.wear_drives(&mut want);
    assert!(dlg == want, "the open dialog wears the dark theme's icons");
}

/// Each size's canvas scale, device width and middle colour.
fn icon_sizes(e: &Entry) -> [Option<(i32, u32, u32)>; 3] {
    [&e.icon, &e.icon32, &e.icon48].map(|c| {
        c.as_ref().map(|c| {
            let mid = c.get(c.width as i32 / 2, c.height as i32 / 2);
            (c.scale(), c.device_size().0, mid)
        })
    })
}

#[test]
fn a_new_draw_scale_swaps_the_list_icons_without_listing_again() {
    const OWN: u32 = 0xff80_20a0;
    let t = pictures_folder();
    let dir = t.path().join("list");
    let own = t.path().join("own.png");
    png(&own, 96, 96, OWN);
    let directory = format!("[Desktop Entry]\nIcon={}\n", own.display());
    std::fs::write(dir.join("sub/.directory"), directory).unwrap();
    let mut icons = flat_icons(t.path());
    let mut h = host_in(&dir);
    let mut dlg = open_dlg(&mut h);
    h.ensure_listed(&mut dlg, &mut icons, &|_| true);
    let listing = h.pictures.generation;
    let wake = crate::Waker::noop();
    assert_eq!(
        icon_sizes(entry(&dlg, "notes.txt")),
        [
            Some((1, 16, TEXT)),
            Some((1, 32, TEXT)),
            Some((1, 48, TEXT))
        ]
    );

    icons.set_scale(2);
    h.follow_scale(&mut dlg, 2, &mut icons, &wake);
    assert_eq!(
        icon_sizes(entry(&dlg, "notes.txt")),
        [
            Some((2, 32, TEXT)),
            Some((2, 64, TEXT)),
            Some((2, 96, TEXT))
        ]
    );
    assert_eq!(
        icon_sizes(entry(&dlg, "sub"))[0],
        Some((1, 16, OWN)),
        "an icon file keeps its old canvas until its thread decodes it"
    );
    settle_thumbs(&mut h, &mut dlg, &mut icons);
    assert_eq!(
        icon_sizes(entry(&dlg, "sub")),
        [Some((2, 32, OWN)), Some((2, 64, OWN)), Some((2, 96, OWN))]
    );
    assert_eq!(
        h.pictures.generation, listing,
        "the folder is not listed again"
    );

    icons.set_scale(1);
    h.follow_scale(&mut dlg, 1, &mut icons, &wake);
    assert_eq!(
        icon_sizes(entry(&dlg, "sub")),
        [Some((1, 16, OWN)), Some((1, 32, OWN)), Some((1, 48, OWN))],
        "the cache still holds the icon file at scale 1"
    );

    std::fs::remove_file(&own).unwrap();
    icons.set_scale(2);
    h.follow_scale(&mut dlg, 2, &mut icons, &wake);
    assert_eq!(
        icon_sizes(entry(&dlg, "sub")),
        [Some((2, 32, OWN)), Some((2, 64, OWN)), Some((2, 96, OWN))],
        "the cache kept the icon file the thread decoded at scale 2"
    );
}

/// At 125% and 150% text List and Details' icons are fetched at their grown column, 20 and
/// 25 px, and Icons' at 41 and 49, without listing the folder again: theme icons at once, icon
/// files once their thread decodes them. A listing made there wears them too.
#[test]
fn a_text_size_change_fetches_the_list_icons_at_the_grown_column() {
    const OWN: u32 = 0xff80_20a0;
    let t = pictures_folder();
    let dir = t.path().join("list");
    let own = t.path().join("own.png");
    png(&own, 96, 96, OWN);
    let directory = format!("[Desktop Entry]\nIcon={}\n", own.display());
    std::fs::write(dir.join("sub/.directory"), directory).unwrap();
    let mut icons = flat_icons(t.path());
    let mut h = host_in(&dir);
    let mut dlg = open_dlg(&mut h);
    h.ensure_listed(&mut dlg, &mut icons, &|_| true);
    let wake = crate::Waker::noop();
    h.follow_scale(&mut dlg, 1, &mut icons, &wake);
    let listing = h.pictures.generation;
    let list = |dlg: &FileDlg, name: &str| icon_sizes(entry(dlg, name))[0];
    assert_eq!(list(&dlg, "notes.txt"), Some((1, 16, TEXT)));

    for (u, side, grid) in [
        (TextUnits::new(14, 11), 20, 41),
        (TextUnits::new(17, 11), 25, 49),
    ] {
        dlg.set_text(u);
        h.follow_scale(&mut dlg, 1, &mut icons, &wake);
        assert_eq!(list(&dlg, "notes.txt"), Some((1, side, TEXT)));
        settle_thumbs(&mut h, &mut dlg, &mut icons);
        assert_eq!(list(&dlg, "sub"), Some((1, side, OWN)), "the icon file");
        assert_eq!(icon_sizes(entry(&dlg, "sub"))[1], Some((1, grid, OWN)));
    }
    assert_eq!(
        h.pictures.generation, listing,
        "the folder is not listed again"
    );

    h.list(&mut dlg, h.folder.unwrap(), &mut icons, &|_| true);
    assert_eq!(
        list(&dlg, "notes.txt"),
        Some((1, 25, TEXT)),
        "listed at 150%"
    );
    assert_eq!(list(&dlg, "sub"), Some((1, 25, OWN)));

    dlg.set_text(TextUnits::ONE);
    h.follow_scale(&mut dlg, 1, &mut icons, &wake);
    assert_eq!(list(&dlg, "notes.txt"), Some((1, 16, TEXT)));
}

/// A folder still being read leaves the dialog as it was and its loop free; the listing
/// lands once the read answers, wearing the folder icon and icon file its thread read though
/// both are gone by then.
#[test]
fn a_late_listing_lands_with_the_icons_its_thread_read() {
    const OWN: u32 = 0xff80_20a0;
    let t = pictures_folder();
    let dir = t.path().join("list");
    let own = t.path().join("own.png");
    png(&own, 96, 96, OWN);
    let directory = format!("[Desktop Entry]\nIcon={}\n", own.display());
    std::fs::write(dir.join("sub/.directory"), directory).unwrap();
    let mut icons = flat_icons(t.path());
    let mut h = host_in(&dir);
    let mut dlg = open_dlg(&mut h);
    let id = h.folder.unwrap();
    let read = read(
        dir.clone(),
        false,
        |_: &Item| true,
        icons.scale(),
        reprisekit::icontheme::LISTING_PX,
    );
    std::fs::remove_file(dir.join("sub/.directory")).unwrap();
    std::fs::remove_file(&own).unwrap();
    let (answer, gate) = std::sync::mpsc::channel::<()>();
    h.reading = Some((
        ReadKey::of(&dlg, id, icons.scale()),
        Job::spawn(None, move || {
            gate.recv().ok();
            read
        }),
    ));

    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
    assert!(dlg.folder().is_none(), "the dialog waits for the read");
    assert!(!h.take_thumbs(&mut dlg, &mut icons), "nothing has landed");

    answer.send(()).unwrap();
    settle_thumbs(&mut h, &mut dlg, &mut icons);
    assert_eq!(dlg.folder(), Some(id));
    assert_eq!(
        icon_sizes(entry(&dlg, "sub")),
        [Some((1, 16, OWN)), Some((1, 32, OWN)), Some((1, 48, OWN))]
    );
    assert_eq!(icon_sizes(entry(&dlg, "notes.txt"))[0], Some((1, 16, TEXT)));
}

#[test]
fn a_relist_of_a_folder_being_read_waits_on_that_read() {
    let t = tmp("join");
    let mut h = host_in(&t);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = open_dlg(&mut h);
    let id = h.folder.unwrap();
    let in_flight = |h: &mut Host, key: ReadKey| {
        let before = read(
            t.clone(),
            false,
            |_: &Item| true,
            1,
            reprisekit::icontheme::LISTING_PX,
        );
        h.reading = Some((key, Job::spawn(None, move || before)));
    };
    let names =
        |dlg: &FileDlg| -> Vec<String> { dlg.entries().iter().map(|e| e.name.clone()).collect() };
    in_flight(&mut h, ReadKey::of(&dlg, id, icons.scale()));
    std::fs::write(t.join("late.txt"), "").unwrap();

    h.list(&mut dlg, id, &mut icons, &|_| true);
    assert_eq!(names(&dlg), ["sub", "a.txt"], "the read in flight answers");
    assert!(h.reading.is_none());

    in_flight(&mut h, ReadKey::of(&dlg, id, icons.scale() + 1));
    h.list(&mut dlg, id, &mut icons, &|_| true);
    assert_eq!(
        names(&dlg),
        ["sub", "a.txt", "late.txt"],
        "another scale reads again"
    );
    std::fs::remove_dir_all(&t).ok();
}

/// A program with a file dialog in window `DLG`, until `closed`, that does nothing for its
/// thumbnails.
struct Program {
    host: Host,
    dlg: FileDlg,
    closed: bool,
}

const DLG: crate::WinId = crate::WinId::named("open");

impl crate::App for Program {
    fn title(&self) -> String {
        String::new()
    }
    fn app_id(&self) -> String {
        String::new()
    }
    fn initial_size(&self) -> (i32, i32) {
        CLIENT
    }
    fn event(&mut self, _: crate::WinId, ev: Event, ctx: &mut crate::Ctx) -> crate::Reply {
        let (text, theme) = (ctx.text.clone(), ctx.forms());
        match (self.host).drive(&mut self.dlg, &ev, &text, &theme, ctx) {
            Driven::Reply(r) => *r,
            _ => crate::Reply::default(),
        }
    }
    fn draw(&mut self, _: crate::WinId, c: &mut Canvas, ctx: &crate::Ctx) {
        let theme = ctx.forms();
        let px = theme.fonts.size_px;
        self.dlg.draw(c, &ctx.text, &theme.paint(), c.bounds(), px);
    }
}

impl crate::Extended for Program {
    fn drop_file_dialog(&mut self, win: crate::WinId) -> Option<crate::fielddrop::FileDrop<'_>> {
        (win == DLG && !self.closed).then_some(crate::fielddrop::FileDrop {
            dlg: &mut self.dlg,
            host: &mut self.host,
        })
    }
}

#[test]
fn the_dialogs_caret_blinks_alone_in_file_name_and_in_a_rename_box() {
    let t = tmp("blink");
    let mut ctx = ctx();
    let mut host = host_in(&t);
    let mut dlg = open_dlg(&mut host);
    host.ensure_listed(&mut dlg, &mut ctx.icons, &|_| true);
    let mut app = Program {
        host,
        dlg,
        closed: false,
    };
    let (whole, blink) = crate::check_blink_for_tests(&mut app, DLG, &mut ctx);
    assert!(blink * 50 < whole, "File name: {blink} of {whole} px");

    assert!(app.dlg.resume_rename("a.txt", "b.txt"));
    let (whole, blink) = crate::check_blink_for_tests(&mut app, DLG, &mut ctx);
    assert!(blink * 50 < whole, "a rename box: {blink} of {whole} px");
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn every_programs_file_dialog_shows_thumbnails_without_wiring() {
    let t = pictures_folder();
    let mut icons = flat_icons(t.path());
    let mut host = host_in(&t.path().join("list"));
    let dlg = open_dlg(&mut host);
    let mut app = Program {
        host,
        dlg,
        closed: false,
    };
    thumbs_on(&mut app, crate::MAIN, &crate::Waker::noop());
    assert!(
        app.host.thumbs.is_none(),
        "a window without a dialog starts nothing"
    );
    thumbs_on(&mut app, DLG, &crate::Waker::noop());
    assert!(
        app.host.thumbs.is_some(),
        "the dialog's window starts the worker"
    );
    thumbs_without_cache(&mut app.host);
    thumbs_on(&mut app, DLG, &crate::Waker::noop());
    let Program { host, dlg, .. } = &mut app;
    host.ensure_listed(dlg, &mut icons, &|_| true);
    view(host, dlg, Mode::Thumbnails);
    let mut redrawn = Vec::new();
    for _ in 0..500 {
        redrawn = take_thumbs(&mut app, [crate::MAIN, DLG], &mut icons);
        if !redrawn.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(redrawn, [DLG], "the dialog's window redraws");
    assert!(entry(&app.dlg, "pic.png").thumb.is_some());
    assert!(
        take_thumbs(&mut app, [DLG], &mut icons).is_empty(),
        "nothing new to show"
    );
}

#[test]
fn a_changed_cache_setting_restarts_the_worker_at_the_next_dialog() {
    use repriseconf::ThumbnailCache;
    let off = ThumbnailCache {
        enabled: false,
        ..ThumbnailCache::DEFAULT
    };
    let mut h = Host::default();
    h.follow_cache(off);
    thumbs_without_cache(&mut h);
    h.follow_cache(off);
    assert!(h.thumbs.is_some(), "the same setting keeps the worker");
    h.follow_cache(ThumbnailCache::DEFAULT);
    assert!(h.thumbs.is_none(), "a new setting stops it");
    h.thumbs_on(&crate::Waker::noop());
    assert!(h.thumbs.is_some());
    assert_eq!(h.cache, Some(ThumbnailCache::DEFAULT));
}

/// Where a colour lands in the drawn dialog: its bounding box.
fn found(c: &Canvas, argb: u32) -> Option<Rect> {
    let mut hit: Option<(i32, i32, i32, i32)> = None;
    for y in 0..c.height as i32 {
        for x in 0..c.width as i32 {
            if c.get(x, y) == argb {
                let b = hit.get_or_insert((x, y, x, y));
                *b = (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y));
            }
        }
    }
    hit.map(|(l, t, r, b)| Rect::new(l, t, r - l + 1, b - t + 1))
}

fn drawn(dlg: &FileDlg) -> Canvas {
    let (w, h) = dlg.client();
    let mut c = Canvas::new(w as u32, h as u32);
    let theme = reprisekit::theme::Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    dlg.draw(
        &mut c,
        &text,
        &theme.paint(),
        Rect::new(0, 0, w, h),
        theme.fonts.size_px,
    );
    c
}

#[test]
fn the_dialog_draws_tiles_icons_and_thumbnails_pictures() {
    let t = pictures_folder();
    let mut icons = flat_icons(t.path());
    let mut h = host_in(&t.path().join("list"));
    thumbs_without_cache(&mut h);
    let mut dlg = open_dlg(&mut h);
    h.ensure_listed(&mut dlg, &mut icons, &|_| true);
    view(&mut h, &mut dlg, Mode::Tiles);
    let tiles = drawn(&dlg);
    for argb in [FOLDER, TEXT, PICTURE] {
        let r = found(&tiles, argb).expect("a 48 px icon");
        assert_eq!((r.width, r.height), (48, 48));
    }
    let mut bare = dlg.clone();
    for e in bare.entries_mut() {
        e.detail.clear();
    }
    assert_ne!(drawn(&bare), tiles, "the kind and size lines are drawn");
    settle_thumbs(&mut h, &mut dlg, &mut icons);
    assert!(
        found(&drawn(&dlg), PICTURE).is_some(),
        "Tiles keeps the icon"
    );
    assert!(
        dlg.entries().iter().all(|e| e.thumb_icon.is_none()),
        "no theme icon is held at the Thumbnails frame's size outside Thumbnails"
    );
    view(&mut h, &mut dlg, Mode::Thumbnails);
    h.follow_view(&mut dlg, &mut icons);
    settle_thumbs(&mut h, &mut dlg, &mut icons);
    let thumbnails = drawn(&dlg);
    let pic = found(&thumbnails, PIXELS).expect("the picture");
    assert_eq!((pic.width, pic.height), (40, 30), "at its own size");
    assert!(
        found(&thumbnails, PICTURE).is_none(),
        "the picture stands for its icon"
    );
    let r = found(&thumbnails, TEXT).expect("an icon filling the frame");
    assert_eq!((r.width, r.height), (94, 94));
}

/// Calls [`Host::take_thumbs`] until `done` holds of the dialog, as the program's loop does on
/// each wake.
fn until(h: &mut Host, dlg: &mut FileDlg, icons: &mut IconCache, done: impl Fn(&FileDlg) -> bool) {
    for _ in 0..1000 {
        h.take_thumbs(dlg, icons);
        if done(dlg) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the dialog never caught up with the folder");
}

/// Waits for the folder watch's add, which runs on a listing thread, to have the folder shown
/// and every folder above it in hand: a watch the kernel holds but the add has not recorded
/// drops its events.
fn until_watched(h: &Host) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !h.watch.as_ref().is_some_and(|w| w.added()) {
        assert!(
            std::time::Instant::now() < until,
            "the folder was never watched"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn has(dlg: &FileDlg, name: &str) -> bool {
    dlg.entries().iter().any(|e| e.name == name)
}

#[test]
fn a_folder_made_or_removed_in_the_folder_shown_lists_without_a_refresh() {
    let t = tempfile::tempdir().unwrap();
    std::fs::create_dir(t.path().join("sub")).unwrap();
    std::fs::write(t.path().join("a.txt"), "").unwrap();
    let mut h = host_in(t.path());
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = open_dlg(&mut h);
    h.thumbs_on(&crate::Waker::noop());
    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
    until_watched(&h);
    assert!(dlg.select_named("sub"));

    std::fs::create_dir(t.path().join("made")).unwrap();
    until(&mut h, &mut dlg, &mut icons, |d| has(d, "made"));
    let picked: Vec<&str> = dlg.selected().iter().map(|e| e.name.as_str()).collect();
    assert_eq!(picked, ["sub"], "the selection stays on its entry");

    std::fs::remove_file(t.path().join("a.txt")).unwrap();
    until(&mut h, &mut dlg, &mut icons, |d| !has(d, "a.txt"));
    std::fs::rename(t.path().join("made"), t.path().join("renamed")).unwrap();
    until(&mut h, &mut dlg, &mut icons, |d| {
        has(d, "renamed") && !has(d, "made")
    });
}

#[test]
fn a_press_before_and_one_after_a_new_listing_are_no_double_click() {
    let t = tempfile::tempdir().unwrap();
    std::fs::write(t.path().join("m.txt"), "").unwrap();
    let mut h = host_in(t.path());
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = open_dlg(&mut h);
    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
    let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
    let r = Rect::new(0, 0, CLIENT.0, CLIENT.1);
    let (x, y) = (0..r.height)
        .flat_map(|y| (0..r.width).map(move |x| (x, y)))
        .find(|&(x, y)| {
            matches!(
                dlg.hit(&text, 11, r, x, y),
                Some(Hit::Shell(reprisekit::controls::shellview::Hit::Entry(0)))
            )
        })
        .expect("the file is on screen");
    let click = Event::Pointer(PointerInput::Press {
        x: x + 8,
        y: y + 8,
        button: crate::BTN_LEFT,
        time: 100,
        mods: crate::Mods::default(),
    });
    let picked = |d: &FileDlg| d.selected().first().map(|e| e.name.clone());
    send(&mut h, &mut dlg, &click);
    assert_eq!(picked(&dlg).as_deref(), Some("m.txt"));

    std::fs::write(t.path().join("a.txt"), "").unwrap();
    let id = dlg.folder().unwrap();
    h.list(&mut dlg, id, &mut icons, &|_: &Item| true);
    assert!(has(&dlg, "a.txt"));
    assert!(!matches!(
        send(&mut h, &mut dlg, &click),
        Step::Out(reprisekit::controls::filedlg::Event::Accept(_))
    ));
    assert_eq!(picked(&dlg).as_deref(), Some("a.txt"));
    assert!(matches!(
        send(&mut h, &mut dlg, &click),
        Step::Out(reprisekit::controls::filedlg::Event::Accept(_))
    ));
}

#[test]
fn the_folder_shown_renamed_lists_under_its_new_name() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("old");
    std::fs::create_dir_all(dir.join("inside")).unwrap();
    let mut h = host_in(&dir);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = open_dlg(&mut h);
    h.thumbs_on(&crate::Waker::noop());
    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
    until_watched(&h);

    let old = dlg.folder();
    let new = t.path().join("new");
    std::fs::rename(&dir, &new).unwrap();
    until(&mut h, &mut dlg, &mut icons, |d| d.folder() != old);
    let shown = h.folders.path(dlg.folder().unwrap()).unwrap().to_path_buf();
    assert_eq!(shown, new);
    assert!(has(&dlg, "inside"));
    assert!(h.asking().is_none(), "no box for the old name");
}

#[test]
fn the_folder_shown_deleted_lists_the_nearest_folder_above_it() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("a").join("b");
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = host_in(&dir);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = open_dlg(&mut h);
    h.thumbs_on(&crate::Waker::noop());
    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
    until_watched(&h);

    let old = dlg.folder();
    std::fs::remove_dir_all(t.path().join("a")).unwrap();
    until(&mut h, &mut dlg, &mut icons, |d| d.folder() != old);
    let shown = h.folders.path(dlg.folder().unwrap()).unwrap().to_path_buf();
    assert_eq!(shown, t.path());
    assert!(h.asking().is_none(), "no box for the folder deleted");
}

fn press(sym: u32, ctrl: bool, shift: bool, utf8: Option<&str>) -> Event {
    Event::Key(crate::KeyInput {
        sym,
        utf8: utf8.map(str::to_string),
        mods: crate::Mods {
            ctrl,
            shift,
            alt: false,
        },
        edit: reprisekit::textedit::key_for(sym, ctrl, shift, utf8),
    })
}

/// [`Host::event`] with the test's renderer and theme, in a client its opening size.
fn send(h: &mut Host, dlg: &mut FileDlg, ev: &Event) -> Step {
    let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
    let theme = Theme::default();
    h.event(dlg, ev, &text, &theme, CLIENT, &theme.metrics)
}

/// The Recycle Bins and `[recycle_bin]` settings a test deletes under: the home trash in `t`, no
/// other drive, `settings` in a config of its own. One test holds them at a time.
struct FakeBins(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

fn fake_bins(t: &Path, settings: &str) -> FakeBins {
    static HELD: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    let config = t.join("config.toml");
    std::fs::write(&config, format!("[recycle_bin]\n{settings}")).unwrap();
    reprisefs::configfile::set_path(Some(config));
    reprisefs::trash::set_mount_table(Some(PathBuf::from("/dev/null")));
    reprisefs::trash::set_home_trash(Some(t.join("trash")));
    FakeBins(held)
}

impl Drop for FakeBins {
    fn drop(&mut self) {
        reprisefs::configfile::set_path(None);
        reprisefs::trash::set_home_trash(None);
        reprisefs::trash::set_mount_table(None);
    }
}

/// Takes the host's work off the loop until `done` holds.
fn settle(h: &mut Host, dlg: &mut FileDlg, icons: &mut IconCache, done: impl Fn(&Host) -> bool) {
    for _ in 0..1000 {
        h.take_thumbs(dlg, icons);
        if done(h) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the host never got there");
}

/// The box's title and text, once it is up. A box a step off the loop puts up tells the
/// runtime to look at the dialog's window again.
fn asked(h: &mut Host, dlg: &mut FileDlg, icons: &mut IconCache) -> (String, String) {
    for _ in 0..1000 {
        if h.asking().is_some() {
            break;
        }
        let woke = h.take_thumbs(dlg, icons);
        if h.asking().is_some() {
            assert!(
                woke,
                "the step that put the box up asks for the window again"
            );
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let m = h.asking().expect("a box");
    (m.title.clone(), m.fields.text.clone())
}

/// A press on the list's background, which takes the keyboard there.
fn focus_list(h: &mut Host, dlg: &mut FileDlg) {
    let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
    dlg.draw(
        &mut Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32),
        &text,
        &Theme::default().paint(),
        Rect::new(0, 0, CLIENT.0, CLIENT.1),
        11,
    );
    let press = Event::Pointer(PointerInput::Press {
        x: 300,
        y: 300,
        button: crate::BTN_LEFT,
        time: 0,
        mods: crate::Mods::default(),
    });
    send(h, dlg, &press);
}

/// A key on the box over the dialog.
fn answer(h: &mut Host, sym: u32) -> Outcome {
    box_key(h, press(sym, false, false, None))
}

/// Alt+Y on the box over the dialog: Yes, whichever button Enter presses.
fn answer_yes(h: &mut Host) -> Outcome {
    let Event::Key(mut k) = press('y' as u32, false, false, Some("y")) else {
        unreachable!()
    };
    k.mods.alt = true;
    box_key(h, Event::Key(k))
}

/// `ev` on the window of the box up.
fn box_key(h: &mut Host, ev: Event) -> Outcome {
    let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
    let win = h.ask.win().expect("a box is up");
    h.box_event(win, &ev, &text, &Theme::default())
}

/// An OK box saying `text`.
fn ok_box(text: &str) -> MsgBox {
    MsgBox::new("Title", box_fields(text.into(), &["OK"]))
}

#[test]
fn new_folder_rename_and_delete_work_on_the_folder_shown() {
    use reprisekit::textedit::keysym;
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("docs");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "").unwrap();
    let _bins = fake_bins(t.path(), "");
    let mut h = host_in(&dir);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = open_dlg(&mut h);
    h.thumbs_on(&crate::Waker::noop());
    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);

    send(&mut h, &mut dlg, &press('N' as u32, true, true, Some("N")));
    assert!(
        dir.join("New Folder").is_dir(),
        "Ctrl+Shift+N makes the folder"
    );
    until(&mut h, &mut dlg, &mut icons, |d| {
        d.focused_edit().is_some_and(|e| e.text() == "New Folder")
    });
    for ch in ["P", "a", "p", "e", "r", "s"] {
        send(
            &mut h,
            &mut dlg,
            &press(ch.chars().next().unwrap() as u32, false, false, Some(ch)),
        );
    }
    send(&mut h, &mut dlg, &press(keysym::RETURN, false, false, None));
    assert!(dir.join("Papers").is_dir(), "Enter renames it");
    until(&mut h, &mut dlg, &mut icons, |d| {
        d.selected().iter().map(|e| e.name.as_str()).eq(["Papers"])
    });

    send(&mut h, &mut dlg, &press(keysym::DELETE, false, false, None));
    assert_eq!(
        asked(&mut h, &mut dlg, &mut icons),
        (
            "Confirm Folder Delete".to_string(),
            "Are you sure you want to remove the folder 'Papers' and move all its contents to \
             the Recycle Bin?"
                .to_string()
        )
    );
    assert!(matches!(
        answer(&mut h, keysym::RETURN),
        Outcome::Closed(Some(0))
    ));
    settle(&mut h, &mut dlg, &mut icons, |h| h.deleting.is_none());
    assert!(!dir.join("Papers").exists());
    assert!(
        t.path().join("trash/files/Papers").is_dir(),
        "Yes moves it to the Recycle Bin"
    );
    until(&mut h, &mut dlg, &mut icons, |d| !has(d, "Papers"));

    assert!(dlg.select_named("a.txt"));
    send(&mut h, &mut dlg, &press(keysym::F2, false, false, None));
    send(&mut h, &mut dlg, &press(keysym::END, false, false, None));
    send(
        &mut h,
        &mut dlg,
        &press('/' as u32, false, false, Some("/")),
    );
    send(&mut h, &mut dlg, &press(keysym::RETURN, false, false, None));
    assert_eq!(
        dlg.focused_edit().map(|e| e.text()),
        Some("a.txt/"),
        "a refused name comes back in the box"
    );
    let (title, text) = asked(&mut h, &mut dlg, &mut icons);
    assert_eq!(title, "Rename");
    assert!(text.starts_with("A file name cannot contain"), "{text}");
    assert!(dir.join("a.txt").is_file());
}

#[test]
fn delete_of_a_folder_holding_files_of_others_says_whose_they_are() {
    let t = tempfile::tempdir().unwrap();
    let mut h = host_in(t.path());
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = open_dlg(&mut h);
    let others = reprisefs::owners::Others {
        people: vec!["Anna".into()],
        files: 3,
        ..Default::default()
    };
    h.deleted(Deleting::Mode {
        paths: vec![t.path().join("docs")],
        name: "docs".into(),
        mode: bincap::delete_mode(others.ask(), &[bincap::Fate::Recycle], false),
        others,
        is_dir: true,
    });
    let text = asked(&mut h, &mut dlg, &mut icons).1;
    assert!(
        text.starts_with("3 files in this folder belong to Anna. Are you sure"),
        "{text}"
    );
}

#[test]
fn shift_delete_asks_then_deletes_for_good_and_a_failure_says_why() {
    use reprisekit::textedit::keysym;
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("docs");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "a").unwrap();
    std::fs::write(dir.join("b.txt"), "b").unwrap();
    let _bins = fake_bins(t.path(), "");
    let mut h = host_in(&dir);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = open_dlg(&mut h);
    h.thumbs_on(&crate::Waker::noop());
    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
    let shift_delete = press(keysym::DELETE, false, true, None);
    focus_list(&mut h, &mut dlg);

    assert!(dlg.select_named("a.txt"));
    send(&mut h, &mut dlg, &shift_delete);
    assert_eq!(
        asked(&mut h, &mut dlg, &mut icons),
        (
            "Confirm File Delete".to_string(),
            "Are you sure you want to permanently delete 'a.txt'?".to_string()
        ),
        "Shift+Delete asks to delete for good"
    );
    assert_eq!(answer(&mut h, keysym::ESCAPE), Outcome::Closed(None));
    assert!(h.asking().is_none());
    assert!(dir.join("a.txt").is_file(), "No keeps it");

    send(&mut h, &mut dlg, &shift_delete);
    asked(&mut h, &mut dlg, &mut icons);
    assert_eq!(answer(&mut h, keysym::RETURN), Outcome::Closed(Some(1)));
    assert!(dir.join("a.txt").is_file(), "Enter presses No and keeps it");

    send(&mut h, &mut dlg, &shift_delete);
    asked(&mut h, &mut dlg, &mut icons);
    answer_yes(&mut h);
    settle(&mut h, &mut dlg, &mut icons, |h| h.deleting.is_none());
    assert!(!dir.join("a.txt").exists());
    assert!(
        !t.path().join("trash/files/a.txt").exists(),
        "Yes deletes it for good"
    );

    assert!(dlg.select_named("b.txt"));
    send(&mut h, &mut dlg, &shift_delete);
    asked(&mut h, &mut dlg, &mut icons);
    std::fs::remove_file(dir.join("b.txt")).unwrap();
    answer_yes(&mut h);
    let (title, text) = asked(&mut h, &mut dlg, &mut icons);
    assert_eq!(title, "Error Deleting File or Folder");
    assert!(text.starts_with("Cannot delete b.txt: "), "{text}");
}

#[test]
fn delete_asks_before_deleting_for_good_what_the_recycle_bin_cannot_take() {
    use reprisekit::textedit::keysym;
    let t = tempfile::tempdir().unwrap();
    std::fs::write(t.path().join("big.iso"), "big").unwrap();
    std::fs::write(t.path().join("now.txt"), "now").unwrap();
    let _bins = fake_bins(t.path(), "confirm = false\nmax_percent = 0\n");
    let mut h = host_in(t.path());
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = open_dlg(&mut h);
    h.thumbs_on(&crate::Waker::noop());
    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
    let delete = press(keysym::DELETE, false, false, None);
    focus_list(&mut h, &mut dlg);

    assert!(dlg.select_named("big.iso"));
    send(&mut h, &mut dlg, &delete);
    assert_eq!(
        asked(&mut h, &mut dlg, &mut icons).1,
        "'big.iso' is too big for the Recycle Bin. Do you want to delete it permanently?"
    );
    answer(&mut h, keysym::ESCAPE);
    assert!(t.path().join("big.iso").is_file(), "Escape keeps it");
    send(&mut h, &mut dlg, &delete);
    asked(&mut h, &mut dlg, &mut icons);
    answer(&mut h, keysym::RETURN);
    settle(&mut h, &mut dlg, &mut icons, |h| h.deleting.is_none());
    assert!(
        t.path().join("big.iso").is_file(),
        "Enter presses No and keeps it"
    );
    send(&mut h, &mut dlg, &delete);
    asked(&mut h, &mut dlg, &mut icons);
    answer_yes(&mut h);
    settle(&mut h, &mut dlg, &mut icons, |h| h.deleting.is_none());
    assert!(!t.path().join("big.iso").exists(), "Yes deletes it");
    assert!(!t.path().join("trash/files/big.iso").exists());

    std::fs::write(
        t.path().join("config.toml"),
        "[recycle_bin]\nremove_immediately = true\n",
    )
    .unwrap();
    assert!(dlg.select_named("now.txt"));
    send(&mut h, &mut dlg, &delete);
    assert_eq!(
        asked(&mut h, &mut dlg, &mut icons).1,
        "Are you sure you want to permanently delete 'now.txt'?",
        "a bin set to delete at once asks to delete for good"
    );
}

#[test]
fn a_question_raised_while_an_error_is_up_waits_behind_it_and_each_answer_runs_its_own_step() {
    use reprisekit::textedit::keysym;
    let t = tempfile::tempdir().unwrap();
    std::fs::write(t.path().join("big.iso"), "big").unwrap();
    std::fs::write(t.path().join("now.txt"), "now").unwrap();
    let _bins = fake_bins(t.path(), "confirm = false\nmax_percent = 0\n");
    let mut h = host_in(t.path());
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = open_dlg(&mut h);
    h.thumbs_on(&crate::Waker::noop());
    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
    focus_list(&mut h, &mut dlg);

    assert!(dlg.select_named("big.iso"));
    send(&mut h, &mut dlg, &press(keysym::DELETE, false, false, None));
    assert!(dlg.select_named("now.txt"));
    for key in [keysym::F2, keysym::END] {
        send(&mut h, &mut dlg, &press(key, false, false, None));
    }
    send(
        &mut h,
        &mut dlg,
        &press('/' as u32, false, false, Some("/")),
    );
    send(&mut h, &mut dlg, &press(keysym::RETURN, false, false, None));
    let rename = h.asking().map(|m| m.title.clone());
    assert_eq!(
        rename.as_deref(),
        Some("Rename"),
        "the refused name says why"
    );
    let error_win = h.ask.win();

    settle(&mut h, &mut dlg, &mut icons, |h| h.deleting.is_none());
    assert_eq!(
        h.asking().map(|m| m.title.as_str()),
        Some("Rename"),
        "the question about big.iso waits behind the error"
    );
    assert_eq!(answer(&mut h, keysym::RETURN), Outcome::Closed(Some(0)));
    assert!(
        t.path().join("big.iso").is_file(),
        "OK on the error deletes nothing"
    );
    assert_eq!(
        asked(&mut h, &mut dlg, &mut icons).1,
        "'big.iso' is too big for the Recycle Bin. Do you want to delete it permanently?"
    );
    assert_ne!(
        h.ask.win(),
        error_win,
        "the question maps a window of its own"
    );
    answer_yes(&mut h);
    settle(&mut h, &mut dlg, &mut icons, |h| h.deleting.is_none());
    assert!(
        !t.path().join("big.iso").exists(),
        "Yes deletes it for good"
    );
    assert!(h.asking().is_none());
}

/// A [`crate::Ctx`] at the default theme with no icons.
fn ctx() -> crate::Ctx {
    crate::Ctx::new(
        Theme::default(),
        std::rc::Rc::new(TextRenderer::load(&reprisekit::theme::FontConfig::default())),
        IconCache::new(IconTheme::load("test", &[])),
        crate::Waker::noop(),
    )
    .with_size(CLIENT)
}

/// A program whose file dialog has two OK boxes raised, "First" up.
fn two_boxes(t: &Path) -> Program {
    let mut host = host_in(t);
    let dlg = open_dlg(&mut host);
    host.tell("First", "first".into());
    host.tell("Second", "second".into());
    Program {
        host,
        dlg,
        closed: false,
    }
}

#[test]
fn the_box_after_another_takes_the_other_window_over_the_dialog_and_gets_its_events_draw_and_tree()
{
    use crate::filebox;
    use reprisekit::textedit::keysym;
    let t = tempfile::tempdir().unwrap();
    let mut app = two_boxes(t.path());
    let mut ctx = ctx();
    let key = |sym| press(sym, false, false, None);

    let first = filebox::follow(&mut app, DLG, &mut ctx).0.expect("a box");
    assert_eq!(first.title, "First");
    assert!(first.modal);
    assert!(filebox::owns(first.id) && !filebox::owns(DLG) && !filebox::owns(crate::MAIN));
    let shown = Some((DLG, first.clone()));
    assert_eq!(filebox::owner(&shown, first.id), Some(DLG));
    assert_eq!(
        filebox::owner(&shown, DLG),
        None,
        "the dialog is the program's"
    );
    assert_eq!(
        filebox::event(&mut app, DLG, first.id, &key(keysym::RETURN), &ctx),
        Outcome::Closed(Some(0))
    );

    let second = filebox::follow(&mut app, DLG, &mut ctx)
        .0
        .expect("the next box");
    assert_eq!(second.title, "Second");
    assert_ne!(second.id, first.id, "the next box maps a window of its own");
    let shown = Some((DLG, second.clone()));
    assert_eq!(
        filebox::owner(&shown, second.id),
        Some(DLG),
        "the box names the dialog's window as its parent and its host takes the box"
    );
    let mut c = Canvas::new(second.size.0 as u32, second.size.1 as u32);
    crate::Host::draw_file_box(&mut app, DLG, &mut c, &ctx);
    assert!(c.pixels.iter().any(|&p| p != c.pixels[0]), "the box draws");
    let mut tree = reprisekit::access::Tree::window(&second.title, second.size);
    crate::Host::access_file_box(&mut app, DLG, &mut tree, &ctx);
    assert!(
        (tree.nodes()).any(|(_, n)| n.label().or(n.value()) == Some("second")),
        "the reader reads the second box"
    );
    assert_eq!(
        filebox::event(&mut app, DLG, first.id, &key(keysym::ESCAPE), &ctx),
        Outcome::None,
        "the first box's window took its answer and is gone"
    );
    assert_eq!(
        filebox::event(&mut app, DLG, second.id, &key(keysym::ESCAPE), &ctx),
        Outcome::Closed(None)
    );
    assert_eq!(filebox::follow(&mut app, DLG, &mut ctx).0, None);
}

#[test]
fn the_boxes_over_a_file_dialog_leave_with_it_and_stay_away_from_the_next() {
    let t = tempfile::tempdir().unwrap();
    let mut app = two_boxes(t.path());
    let mut ctx = ctx();
    assert!(crate::filebox::follow(&mut app, DLG, &mut ctx).0.is_some());
    app.closed = true;
    assert_eq!(
        crate::filebox::follow(&mut app, DLG, &mut ctx).0,
        None,
        "the box leaves with its dialog"
    );
    app.dlg = app.host.open(t.path(), open_fields(), ctx.theme.text);
    app.closed = false;
    assert!(app.host.asking().is_none(), "neither box comes back");
    assert_eq!(crate::filebox::follow(&mut app, DLG, &mut ctx).0, None);
}

#[test]
fn f5_and_ctrl_r_read_the_folder_again_and_a_right_press_opens_the_list_menu() {
    use reprisekit::textedit::keysym;
    let t = tempfile::tempdir().unwrap();
    std::fs::write(t.path().join("a.txt"), "").unwrap();
    let mut h = host_in(t.path());
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = open_dlg(&mut h);
    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
    std::fs::write(t.path().join("b.txt"), "").unwrap();
    for key in [
        press(keysym::F5, false, false, None),
        press('r' as u32, true, false, Some("r")),
    ] {
        send(&mut h, &mut dlg, &key);
        assert!(h.reading.is_some(), "{key:?} reads the folder again");
        for _ in 0..1000 {
            h.take_thumbs(&mut dlg, &mut icons);
            if h.reading.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(has(&dlg, "b.txt"));
    }

    let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
    dlg.draw(
        &mut Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32),
        &text,
        &Theme::default().paint(),
        Rect::new(0, 0, CLIENT.0, CLIENT.1),
        11,
    );
    let (x, y) = (300, 300);
    let right = Event::Pointer(PointerInput::Press {
        x,
        y,
        button: crate::BTN_RIGHT,
        time: 0,
        mods: crate::Mods::default(),
    });
    assert!(matches!(send(&mut h, &mut dlg, &right), Step::Redraw));
    let popped = reprisekit::controls::filedlg::Popped {
        dlg: &mut dlg,
        text: std::rc::Rc::new(text),
        px: 11,
    };
    use reprisekit::controls::hosted::Hosted;
    assert_eq!(popped.spots().len(), 1, "the background's menu is up");
}

#[test]
fn a_host_given_its_owners_pins_reads_and_edits_through_them() {
    let t = tmp("shared-pins");
    let file = t.join("gtk-3.0/bookmarks");
    let work = t.join("sub");
    reprisefs::pins::edit_at(&file, |b| b.pin(&work)).unwrap();
    let owner = Pins::start_at(file.clone(), || {});
    owner.wait_first(std::time::Duration::from_secs(10));
    let mut h = host_in(&t);
    h.share_pins(owner.share());
    let mut dlg = h.open(&t, open_fields(), TextUnits::ONE);
    let built_in = places().len();
    assert_eq!(
        dlg.places().get(built_in).map(|p| p.label.as_str()),
        Some("sub")
    );
    h.outcome(
        &mut dlg,
        reprisekit::controls::filedlg::Event::UnpinPlace(built_in),
    );
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while owner.busy() {
        assert!(
            std::time::Instant::now() < end,
            "the owner's thread writes it"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!reprisefs::pins::load(&file).has(&work));
}

/// A connected share stands under Computer by its name and is on the way to its folders in Look
/// in; its typed address opens it, and one that is not connected says so.
#[test]
fn a_connected_share_is_listed_and_opens_from_its_address() {
    let t = tmp("share");
    let share = t.join("gvfs/smb-share:server=nas,share=public");
    std::fs::create_dir_all(share.join("Letters")).unwrap();
    let mut h = host_in(&t);
    let (tx, rx) = std::sync::mpsc::channel();
    h.share_changes = Some(rx);
    tx.send(Snapshot {
        gio: true,
        shares: vec![Share {
            name: "public on nas".into(),
            icon: "folder-remote".into(),
            path: share.clone(),
            backend: "smb-share".into(),
            host: "nas".into(),
        }],
    })
    .unwrap();
    h.open(&share.join("Letters"), open_fields(), TextUnits::ONE);
    let rows: Vec<String> = (h.computer_drives().iter().map(|d| d.name())).collect();
    assert_eq!(rows.last().map(String::as_str), Some("public on nas"));
    let chain = reprisefs::places::dialog_chain(&share.join("Letters"), None, &h.computer_drives());
    let way: Vec<(&str, usize)> = (chain.iter().rev().take(2))
        .map(|l| (l.label.as_str(), l.depth))
        .collect();
    assert_eq!(way, [("Letters", 2), ("public on nas", 1)]);

    let Ok(Resolved::Folder(_, path)) = h.resolve("smb://NAS/public/Letters/") else {
        panic!("the address opens the share's folder");
    };
    assert_eq!(path, share.join("Letters"));
    assert_eq!(
        h.resolve("smb://bob:secret@nas/other").err().as_deref(),
        Some("smb://bob@nas/other is not connected. Open it in Explorer first, then try again.")
    );
    assert_eq!(
        h.resolve("smb://nas/public/..%2F..%2Fx").err().as_deref(),
        Some(
            "smb://nas/public/..%2F..%2Fx is not connected. Open it in Explorer first, then try again."
        ),
        "an escaped `/` leads nowhere"
    );
}

#[test]
fn a_listed_file_named_like_an_address_is_picked_as_itself() {
    let name = String::from(r"\\nas\public\x.txt");
    let t = tmp("address-name");
    std::fs::write(t.join(&name), "").unwrap();
    let mut h = host_in(&t);
    assert!(h.resolve(&name).is_err(), "an address while not listed");
    let mut dlg = h.open(&t, open_fields(), TextUnits::ONE);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let id = h.folder.expect("a folder");
    h.list(&mut dlg, id, &mut icons, &|_: &Item| true);
    until(&mut h, &mut dlg, &mut icons, |d| !d.entries().is_empty());
    let Ok(Resolved::File(path)) = h.resolve(&name) else {
        panic!("the listed file is picked");
    };
    assert_eq!(path, t.join(&name));
}

/// A pinned folder follows the built-in tiles, opens from its tile, and Pin, Unpin and Move
/// write the bookmarks file the dialog reads, on the pins thread.
#[test]
fn pinned_folders_tile_after_the_built_in_places() {
    use reprisekit::controls::filedlg::Event as E;
    let t = tmp("pins");
    let file = t.join("gtk-3.0/bookmarks");
    let (work, gone) = (t.join("sub"), t.join("gone"));
    reprisefs::pins::edit_at(&file, |b| b.pin(&work) | b.pin(&gone)).unwrap();
    let mut h = host_in(&t);
    h.pins_at = Some(file.clone());
    let mut dlg = h.open(&t, open_fields(), TextUnits::ONE);
    let built_in = places().len();
    let tiles: Vec<(&str, bool, bool)> = (dlg.places().iter())
        .map(|p| (p.label.as_str(), p.enabled, p.pinned))
        .collect();
    assert_eq!(tiles.len(), built_in + 2);
    assert_eq!(
        tiles[built_in..],
        [("sub", true, true), ("gone", false, true)]
    );
    assert_eq!(h.place(built_in), Some(h.folders.id(&work)));
    assert_eq!(
        h.place(built_in + 1),
        None,
        "a missing folder does not open"
    );

    let read = || reprisefs::pins::load(&file);
    let written = |h: &Host| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while h.pins.as_ref().is_some_and(|p| p.busy()) {
            assert!(
                std::time::Instant::now() < end,
                "the pins thread writes the edit"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    h.outcome(
        &mut dlg,
        E::ShiftPlace {
            tile: built_in,
            up: false,
        },
    );
    written(&h);
    let order: Vec<PathBuf> = read().folders().map(|(p, _)| p.to_path_buf()).collect();
    assert_eq!(order, [gone.clone(), work.clone()]);
    h.outcome(&mut dlg, E::UnpinPlace(built_in + 1));
    written(&h);
    assert!(
        !read().has(&gone),
        "the tile read before the move still names its folder"
    );
    h.outcome(
        &mut dlg,
        E::PinEntry {
            name: "a.txt".into(),
            pin: true,
        },
    );
    written(&h);
    assert!(read().has(&t.join("a.txt")));
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn accept_on_a_typed_folder_lists_it_and_empties_the_name() {
    let t = tmp("accept-folder");
    std::fs::write(t.join("sub/inner.txt"), "").unwrap();
    let mut h = host_in(&t);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = h.icons.dialog(open_fields());
    let keep = type_keep(&dlg);
    h.ensure_listed(&mut dlg, &mut icons, &keep);
    dlg.set_file_name("sub");
    assert_eq!(
        h.accept(&mut dlg, "sub", &mut icons, &keep),
        Driven::Reply(Box::new(crate::Reply::redraw()))
    );
    let names: Vec<&str> = dlg.entries().iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["inner.txt"]);
    assert_eq!(dlg.file_name(), "", "the name field is emptied");
    assert_eq!(
        h.accept(&mut dlg, "inner.txt", &mut icons, &keep),
        Driven::Picked(t.join("sub/inner.txt"))
    );
    assert!(h.asking().is_none());
    assert_eq!(
        h.accept(&mut dlg, "nowhere/x.txt", &mut icons, &keep),
        Driven::Reply(Box::new(crate::Reply::redraw()))
    );
    let msg = h.asking().expect("a box over the dialog");
    assert_eq!(msg.title, open_fields().title, "titled like the dialog");
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn open_on_a_name_that_is_not_there_says_so_and_stays_up_while_save_picks_it() {
    let t = tmp("accept-missing");
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut h = host_in(&t);
    let mut dlg = h.icons.dialog(open_fields());
    let keep = type_keep(&dlg);
    h.ensure_listed(&mut dlg, &mut icons, &keep);
    assert_eq!(
        h.accept(&mut dlg, "g", &mut icons, &keep),
        Driven::Reply(Box::new(crate::Reply::redraw()))
    );
    let msg = h.asking().expect("a box over the dialog");
    assert_eq!(
        msg.fields.text,
        reprisefs::dialogops::not_found_text(&t.join("g"))
    );
    let mut h = host_in(&t);
    let mut save = h.icons.dialog(Fields {
        mode: DlgMode::Save,
        ..open_fields()
    });
    h.ensure_listed(&mut save, &mut icons, &keep);
    assert_eq!(
        h.accept(&mut save, "g", &mut icons, &keep),
        Driven::Picked(t.join("g"))
    );
    assert!(h.asking().is_none());
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn save_refuses_a_name_the_types_extension_takes_past_the_disks_limit() {
    let t = tmp("accept-long");
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut h = host_in(&t);
    let mut save = h.icons.dialog(Fields {
        mode: DlgMode::Save,
        filters: vec!["Text Documents (*.txt)".into()],
        ..open_fields()
    });
    let keep = type_keep(&save);
    h.ensure_listed(&mut save, &mut icons, &keep);
    let name = "c".repeat(251);
    assert_eq!(
        h.accept(&mut save, &name, &mut icons, &keep),
        Driven::Picked(t.join(format!("{name}.txt"))),
        "255 bytes with .txt"
    );
    let name = "c".repeat(252);
    assert_eq!(
        h.accept(&mut save, &name, &mut icons, &keep),
        Driven::Reply(Box::new(crate::Reply::redraw()))
    );
    let msg = h.asking().expect("a box over the dialog");
    assert_eq!(
        msg.fields.text,
        "The file name is too long. Type a shorter name."
    );
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn a_folder_that_cannot_be_read_says_why_and_leaves_the_one_shown() {
    use std::os::unix::fs::PermissionsExt;
    let t = tmp("unreadable");
    let shut = t.join("shut");
    std::fs::create_dir_all(&shut).unwrap();
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut h = host_in(&t);
    let mut dlg = h.icons.dialog(open_fields());
    let id = h.folder.expect("a folder");
    h.list(&mut dlg, id, &mut icons, &|_: &Item| true);
    assert!(has(&dlg, "a.txt"));
    let shut_id = h.folders.id(&shut);
    h.list(&mut dlg, shut_id, &mut icons, &|_: &Item| true);
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o700)).unwrap();
    let msg = h.asking().expect("a box over the dialog");
    let denied = std::io::Error::from_raw_os_error(libc::EACCES);
    assert_eq!(
        msg.fields.text,
        reprisefs::dialogops::unreadable_text(&shut, &denied)
    );
    assert_eq!(dlg.folder(), Some(id), "the folder shown stays");
    assert!(has(&dlg, "a.txt"));
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn a_dialog_opened_in_a_folder_that_cannot_be_read_says_so_once_and_lists_it_empty() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let shut = t.path().join("shut");
    std::fs::create_dir(&shut).unwrap();
    std::fs::write(shut.join("a.txt"), "").unwrap();
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut h = host_in(&shut);
    let mut dlg = h.icons.dialog(open_fields());
    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(h.ask.len(), 1, "one box");
    assert_eq!(dlg.folder(), Some(h.folders.id(&shut)));
    assert!(dlg.entries().is_empty());
}

#[test]
fn open_hands_a_file_it_may_not_look_at_to_the_program() {
    use std::os::unix::fs::PermissionsExt;
    let t = tmp("accept-locked");
    std::fs::create_dir_all(t.join("locked")).unwrap();
    std::fs::set_permissions(t.join("locked"), std::fs::Permissions::from_mode(0o600)).unwrap();
    // Root looks into any folder, so there is nothing to check.
    if t.join("locked/a.png").try_exists().is_ok() {
        std::fs::remove_dir_all(&t).ok();
        return;
    }
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut h = host_in(&t);
    let mut dlg = h.icons.dialog(open_fields());
    let keep = type_keep(&dlg);
    assert_eq!(
        h.accept(&mut dlg, "locked/a.png", &mut icons, &keep),
        Driven::Picked(t.join("locked/a.png")),
        "the program says why it cannot read it"
    );
    assert!(h.asking().is_none());
    std::fs::set_permissions(t.join("locked"), std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn open_on_a_path_that_does_not_answer_says_so_without_waiting() {
    let t = tmp("accept-dead");
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut h = host_in(&t);
    let mut dlg = h.icons.dialog(open_fields());
    let keep = type_keep(&dlg);
    let (answer, gate) = std::sync::mpsc::channel::<()>();
    h.probing = Some((
        t.join("slow.png"),
        Job::spawn(None, move || {
            gate.recv().ok();
            Probed {
                folder: false,
                parent: true,
                file: Some(false),
            }
        }),
    ));
    let start = std::time::Instant::now();
    assert_eq!(
        h.accept(&mut dlg, "slow.png", &mut icons, &keep),
        Driven::Reply(Box::new(crate::Reply::redraw()))
    );
    assert!(start.elapsed() < std::time::Duration::from_secs(30));
    let msg = h.asking().expect("a box over the dialog");
    assert_eq!(
        msg.fields.text,
        format!("{} is not responding.", t.join("slow.png").display())
    );
    answer.send(()).unwrap();
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn accept_in_folder_mode_picks_a_folder_and_closes_on_a_file() {
    let t = tmp("accept-folder-mode");
    std::fs::create_dir_all(t.join("sub")).unwrap();
    std::fs::write(t.join("a.txt"), "").unwrap();
    let mut h = host_in(&t);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = h.icons.dialog(Fields {
        mode: DlgMode::Folder,
        ..open_fields()
    });
    let keep = type_keep(&dlg);
    assert_eq!(
        h.accept(&mut dlg, "sub", &mut icons, &keep),
        Driven::Picked(t.join("sub"))
    );
    assert_eq!(
        h.accept(&mut dlg, "a.txt", &mut icons, &keep),
        Driven::Cancelled
    );
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn a_folder_with_a_picture_wears_it_in_thumbnails_view_only() {
    const COVER: u32 = 0xff40_c0e0;
    let t = pictures_folder();
    let sub = t.path().join("list/sub");
    png(&sub.join("cover.png"), 50, 20, COVER);
    let look = reprisefs::meta::FolderLook {
        picture: Some(Some(&sub.join("cover.png"))),
        ..Default::default()
    };
    reprisefs::meta::set_folder_look(&sub, look).unwrap();
    let mut icons = flat_icons(t.path());
    let mut h = host_in(&t.path().join("list"));
    thumbs_without_cache(&mut h);
    let mut dlg = open_dlg(&mut h);
    h.ensure_listed(&mut dlg, &mut icons, &|_| true);
    let cover = sub.join("cover.png");
    let asked = |h: &Host| h.thumbs.as_ref().unwrap().asked(&cover, 1);
    view(&mut h, &mut dlg, Mode::Tiles);
    settle_thumbs(&mut h, &mut dlg, &mut icons);
    assert!(entry(&dlg, "pic.png").detail[0].contains(" x "));
    assert!(!asked(&h), "Tiles draws a folder's icon");
    assert!(entry(&dlg, "sub").thumb.is_none());

    view(&mut h, &mut dlg, Mode::Thumbnails);
    assert!(asked(&h));
    until(&mut h, &mut dlg, &mut icons, |d| {
        entry(d, "sub").thumb.is_some()
    });
    let e = entry(&dlg, "sub");
    let thumb = e.thumb.as_ref().unwrap();
    let inner = shellview::THUMB_INNER;
    assert_eq!(
        (thumb.width, thumb.height),
        (inner, inner),
        "the folder fills the square"
    );
    assert!(
        e.detail.iter().all(|l| !l.contains(" x ")),
        "no picture size"
    );
    let c = drawn(&dlg);
    let cover = found(&c, COVER).expect("the folder's picture is drawn");
    assert_eq!(
        (cover.width, cover.height),
        (50, 20),
        "the picture at its own size"
    );
    let frame = shellview::THUMB_FRAME;
    let (cx, cy) = (cover.x + cover.width / 2, cover.y + cover.height / 2);
    let (x0, y0) = (cx - frame / 2, cy - frame / 2);
    let hash = reprisekit::pins::fnv_in(&c, Rect::new(x0, y0, frame, frame));
    let file = reprisekit::crate_dir!().join("tests/pins/folder_picture_cell.txt");
    reprisekit::pins::check_file(&file, &[("scale 1".into(), hash)]);
}

/// A chevron's folders are read on a listing thread: the dialog takes them once they land while
/// that chevron is open, and Cancel closes the dialog while a read that never answers is held.
#[test]
fn a_chevrons_folders_land_off_the_loop_and_a_held_read_holds_nothing_up() {
    let t = tmp("chevron");
    std::fs::create_dir_all(t.join(".hidden")).unwrap();
    std::fs::create_dir_all(t.join("Alpha")).unwrap();
    let names =
        |found: &[(String, PathBuf)]| found.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
    assert_eq!(names(&subfolders(&t, false)), ["Alpha", "sub"]);
    assert_eq!(names(&subfolders(&t, true)), [".hidden", "Alpha", "sub"]);

    let mut h = host_in(&t);
    let mut dlg = h.icons.dialog(open_fields());
    let id = h.folders.id(&t);
    h.list_chevron(id, false);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while h.chevron.is_some() {
        assert!(
            !h.land_chevron(&mut dlg),
            "no chevron is open on the folder"
        );
        assert!(std::time::Instant::now() < end, "the read answers");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    let (gate, held) = std::sync::mpsc::channel::<()>();
    h.chevron = Some((
        id,
        Job::spawn(None, move || {
            held.recv().ok();
            Vec::new()
        }),
    ));
    let started = std::time::Instant::now();
    assert!(
        !h.land_chevron(&mut dlg) && h.chevron.is_some(),
        "still reading"
    );
    drop(dlg);
    drop(h);
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    gate.send(()).ok();
    let _ = std::fs::remove_dir_all(&t);
}

/// A path typed into the address lists its folder, or the folder of a typed file with the file
/// selected; one that leads nowhere says so in a box.
#[test]
fn a_typed_address_goes_to_its_folder_or_selects_its_file() {
    use reprisekit::controls::filedlg::Event as E;
    let t = tmp("address");
    let mut h = host_in(&t);
    let mut dlg = h.icons.dialog(open_fields());
    let sub = h.folders.id(&t.join("sub"));
    assert!(
        matches!(h.outcome(&mut dlg, E::GoTo("sub".into())), Step::Out(E::NeedListing(id)) if id == sub)
    );
    let dir = h.folders.id(&t);
    let typed = t.join("a.txt").to_string_lossy().into_owned();
    assert!(
        matches!(h.outcome(&mut dlg, E::GoTo(typed)), Step::Out(E::NeedListing(id)) if id == dir)
    );
    assert!(matches!(
        h.outcome(&mut dlg, E::GoTo("nowhere/x".into())),
        Step::Redraw
    ));
    assert!(h.asking().is_some());
    let _ = std::fs::remove_dir_all(&t);
}

/// Folders dropped on the navigation pane are pinned; a file dropped with them is not.
#[test]
fn folders_dropped_on_the_pane_are_pinned() {
    let t = tmp("pane-drop");
    let file = t.join("gtk-3.0/bookmarks");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "").unwrap();
    let mut h = host_in(&t);
    h.pins_at = Some(file.clone());
    let _dlg = h.open(&t, open_fields(), TextUnits::ONE);
    h.pin_dropped(&[t.join("sub"), t.join("a.txt")]);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while h.dropped.is_some() || h.pins.as_ref().is_some_and(|p| p.busy()) {
        h.land_dropped();
        assert!(std::time::Instant::now() < end, "the pins thread writes it");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let b = reprisefs::pins::load(&file);
    assert!(b.has(&t.join("sub")) && !b.has(&t.join("a.txt")));
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn a_drop_on_the_list_goes_to_the_folder_or_names_the_file_there() {
    let t = tempfile::tempdir().unwrap();
    let at = |name: &str| t.path().join(name);
    for dir in ["docs", "other"] {
        std::fs::create_dir(at(dir)).unwrap();
    }
    for file in ["other/one.txt", "other/two.txt", "docs/here.txt"] {
        std::fs::write(at(file), "mine").unwrap();
    }
    for mode in [DlgMode::Save, DlgMode::Open] {
        let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
        let mut h = host_in(&at("docs"));
        let mut dlg = h.open(
            &at("docs"),
            Fields {
                mode,
                ..open_fields()
            },
            TextUnits::ONE,
        );
        let id = h.folder.expect("a folder");
        h.list(&mut dlg, id, &mut icons, &|_: &Item| true);
        dlg.set_file_name("typed.txt");
        let mut drop = |h: &mut Host, dlg: &mut FileDlg, paths: &[PathBuf]| {
            h.go_to_dropped(paths);
            settle(h, dlg, &mut icons, |h| {
                h.went.is_none() && h.reading.is_none()
            });
            let shown = dlg
                .folder()
                .and_then(|id| h.folders.path(id))
                .expect("a folder");
            let shown = shown.strip_prefix(t.path()).expect("below").to_path_buf();
            (shown, dlg.file_name().to_string())
        };
        let said = |dir: &str, name: &str| (PathBuf::from(dir), name.to_string());
        assert_eq!(
            drop(&mut h, &mut dlg, &[at("docs/here.txt")]),
            said("docs", "here.txt")
        );
        let two = [at("other/one.txt"), at("other/two.txt")];
        assert_eq!(drop(&mut h, &mut dlg, &two), said("other", "one.txt"));
        assert_eq!(
            drop(&mut h, &mut dlg, &[at("docs")]),
            said("docs", "one.txt")
        );
        assert!(h.asking().is_none(), "the drop accepts nothing");
        assert_eq!(
            std::fs::read_to_string(at("other/one.txt")).unwrap(),
            "mine"
        );
    }
}

#[test]
fn a_drop_on_the_list_that_leads_nowhere_says_so_and_stays() {
    let t = tempfile::tempdir().unwrap();
    let dead = t.path().join("dead link.txt");
    std::os::unix::fs::symlink(t.path().join("gone.txt"), &dead).unwrap();
    for dropped in [dead, t.path().join("gone/x.txt")] {
        let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
        let mut h = host_in(t.path());
        let mut dlg = h.open(t.path(), open_fields(), TextUnits::ONE);
        let id = h.folder.expect("a folder");
        h.list(&mut dlg, id, &mut icons, &|_: &Item| true);
        dlg.set_file_name("typed.txt");
        h.go_to_dropped(std::slice::from_ref(&dropped));
        let said = reprisefs::dialogops::not_found_text(&dropped);
        assert_eq!(
            asked(&mut h, &mut dlg, &mut icons),
            ("Open".to_string(), said)
        );
        assert_eq!((dlg.folder(), dlg.file_name()), (Some(id), "typed.txt"));
    }
}

#[test]
fn a_drop_on_the_list_is_forgotten_once_another_folder_or_dialog_opens() {
    let t = tempfile::tempdir().unwrap();
    for dir in ["docs", "other"] {
        std::fs::create_dir(t.path().join(dir)).unwrap();
    }
    let file = t.path().join("docs/a.txt");
    std::fs::write(&file, "a").unwrap();
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut h = host_in(t.path());
    let mut dlg = h.open(t.path(), open_fields(), TextUnits::ONE);
    let id = h.folder.expect("a folder");
    let keep = |_: &Item| true;
    h.list(&mut dlg, id, &mut icons, &keep);
    h.go_to_dropped(std::slice::from_ref(&file));
    h.list(&mut dlg, id, &mut icons, &keep);
    assert!(h.went.is_some(), "the same folder listed again");
    let other = h.folders.id(&t.path().join("other"));
    h.list(&mut dlg, other, &mut icons, &keep);
    assert!(h.went.is_none(), "the user went elsewhere");
    h.go_to_dropped(&[file]);
    h.dropped_names = Some((id, vec!["a.txt".into()]));
    h.open(t.path(), open_fields(), TextUnits::ONE);
    assert!(h.went.is_none(), "a new dialog stays where it opened");
    assert!(h.dropped_names.is_none(), "and names nothing");
}

#[test]
fn a_dropped_files_name_is_left_out_when_its_folder_does_not_list_or_another_is_opened() {
    let t = tempfile::tempdir().unwrap();
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut h = host_in(t.path());
    let mut dlg = h.open(t.path(), open_fields(), TextUnits::ONE);
    let id = h.folder.expect("a folder");
    h.list(&mut dlg, id, &mut icons, &|_: &Item| true);
    dlg.set_file_name("typed.txt");
    let gone = t.path().join("gone");
    let gone_id = h.folders.id(&gone);
    h.dropped_names = Some((gone_id, vec!["x.txt".into()]));
    h.read_instead(gone);
    settle(&mut h, &mut dlg, &mut icons, |h| h.reading.is_none());
    assert_eq!((dlg.folder(), dlg.file_name()), (Some(id), "typed.txt"));
    assert!(h.dropped_names.is_none());
    h.dropped_names = Some((gone_id, vec!["x.txt".into()]));
    h.list(&mut dlg, id, &mut icons, &|_: &Item| true);
    assert!(h.dropped_names.is_none(), "the user went elsewhere");
}

#[test]
fn a_first_view_opens_the_dialog_until_a_view_is_kept() {
    let t = tempfile::tempdir().unwrap();
    let mut h = host_of(&t.path().join("filedialog.toml"), "org.example.Faces");
    h.first_view = Some(Mode::Thumbnails);
    let mut dlg = h.open(t.path(), open_fields(), TextUnits::ONE);
    assert_eq!(dlg.view(), Mode::Thumbnails);
    dlg.restore(Remembered {
        mode: Mode::List,
        ..Remembered::default()
    });
    h.remember(&dlg);
    let dlg = h.open(t.path(), open_fields(), TextUnits::ONE);
    assert_eq!(dlg.view(), Mode::List, "the kept view wins");
}

/// A dialog opened in a look handed over before any is published, as the portal opens one, takes
/// the shell's layout and, with no view remembered, Details.
#[test]
fn a_glass_dialog_opened_before_a_look_is_published_opens_in_details() {
    let t = tmp("glass-details");
    let mut h = host_in(&t);
    let glass = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Glass);
    h.set_forms(glass);
    let dlg = h.open(&t, open_fields(), TextUnits::ONE);
    assert!(dlg.has_chrome());
    assert_eq!(dlg.view(), Mode::Details);
    let _ = std::fs::remove_dir_all(&t);
}

/// A Glass dialog on `t` whose search runs `run`, with what a test drives it by.
fn glass_search(t: &Path, run: Runner) -> (Host, FileDlg, IconCache, TextRenderer, Theme, Metrics) {
    let mut h = host_in(t);
    let glass = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Glass);
    h.set_forms(glass.clone());
    h.search_run = Some(run);
    let dlg = h.open(t, open_fields(), TextUnits::ONE);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = dlg;
    let id = h.folder.expect("a folder");
    h.list(&mut dlg, id, &mut icons, &|_: &Item| true);
    let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
    (h, dlg, icons, text, glass, Metrics::default())
}

/// Ctrl+E, `text` and Enter in the search: what the host was handed, run through it.
fn enter_search(
    h: &mut Host,
    dlg: &mut FileDlg,
    icons: &mut IconCache,
    text: &TextRenderer,
    forms: &Theme,
    metrics: &Metrics,
    typed: &str,
) {
    let mut keys = vec![key(u32::from(b'e'), true, None)];
    keys.extend(typed.chars().map(|c| {
        let s = c.to_string();
        key(u32::from(c), false, Some(&s))
    }));
    keys.push(key(reprisekit::textedit::keysym::RETURN, false, None));
    for k in keys {
        if let Step::Out(out) = h.event(dlg, &k, text, forms, CLIENT, metrics) {
            h.handle(dlg, out, icons);
        }
    }
}

#[test]
fn enter_in_the_search_lists_what_the_search_tool_finds_below_the_folder() {
    let t = tmp("deep-search");
    std::fs::create_dir_all(t.join("sub/deeper")).unwrap();
    std::fs::write(t.join("sub/deeper/plan.txt"), "").unwrap();
    let asked = Arc::new(std::sync::Mutex::new(None));
    let seen = asked.clone();
    let found = t.join("sub/deeper/plan.txt");
    let run: Runner = Arc::new(move |q: &Query, _: &AtomicBool| {
        *seen.lock().unwrap() = Some((q.root.clone(), q.text.clone()));
        Some(vec![found.clone()])
    });
    let (mut h, mut dlg, mut icons, text, forms, metrics) = glass_search(&t, run);
    enter_search(
        &mut h, &mut dlg, &mut icons, &text, &forms, &metrics, "plan",
    );
    until(&mut h, &mut dlg, &mut icons, |d| has(d, "plan.txt"));
    assert_eq!(
        *asked.lock().unwrap(),
        Some((t.clone(), "plan".to_string()))
    );
    let e = dlg.entries().iter().find(|e| e.name == "plan.txt").unwrap();
    assert_eq!(e.folder, t.join("sub/deeper").display().to_string());
    assert_eq!(dlg.entries().len(), 1, "the folder's own entries give way");
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn a_press_before_and_one_after_search_results_are_no_double_click() {
    let t = tempfile::tempdir().unwrap();
    for name in ["m.txt", "z.txt"] {
        std::fs::write(t.path().join(name), "").unwrap();
    }
    let (answer, gate) = std::sync::mpsc::channel::<()>();
    let (gate, found) = (std::sync::Mutex::new(gate), t.path().join("z.txt"));
    let run: Runner = Arc::new(move |_: &Query, _: &AtomicBool| {
        gate.lock().unwrap().recv().ok();
        Some(vec![found.clone()])
    });
    let (mut h, mut dlg, mut icons, text, forms, metrics) = glass_search(t.path(), run);
    enter_search(&mut h, &mut dlg, &mut icons, &text, &forms, &metrics, "m");
    let r = Rect::new(0, 0, CLIENT.0, CLIENT.1);
    let (x, y) = (0..r.height)
        .flat_map(|y| (0..r.width).map(move |x| (x, y)))
        .find(|&(x, y)| {
            matches!(
                dlg.hit(&text, forms.fonts.size_px, r, x, y),
                Some(Hit::Shell(reprisekit::controls::shellview::Hit::Entry(0)))
            )
        })
        .expect("the file is on screen");
    let click = Event::Pointer(PointerInput::Press {
        x: x + 8,
        y: y + 8,
        button: crate::BTN_LEFT,
        time: 100,
        mods: crate::Mods::default(),
    });
    let picked = |d: &FileDlg| d.selected().first().map(|e| e.name.clone());
    h.event(&mut dlg, &click, &text, &forms, CLIENT, &metrics);
    assert_eq!(picked(&dlg).as_deref(), Some("m.txt"));

    answer.send(()).unwrap();
    until(&mut h, &mut dlg, &mut icons, |d| {
        has(d, "z.txt") && !has(d, "m.txt")
    });
    let accepts = |s: Step| {
        matches!(
            s,
            Step::Out(reprisekit::controls::filedlg::Event::Accept(_))
        )
    };
    let step = h.event(&mut dlg, &click, &text, &forms, CLIENT, &metrics);
    assert!(!accepts(step), "the first press was on m.txt");
    assert_eq!(picked(&dlg).as_deref(), Some("z.txt"));
    let step = h.event(&mut dlg, &click, &text, &forms, CLIENT, &metrics);
    assert!(accepts(step));
}

#[test]
fn a_look_switch_through_one_without_the_search_runs_the_search_again() {
    let t = tmp("deep-search-relook");
    std::fs::create_dir_all(t.join("sub")).unwrap();
    std::fs::write(t.join("sub/plan.txt"), "").unwrap();
    let runs = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (counted, found) = (runs.clone(), t.join("sub/plan.txt"));
    let run: Runner = Arc::new(move |_: &Query, _: &AtomicBool| {
        counted.fetch_add(1, Ordering::Relaxed);
        Some(vec![found.clone()])
    });
    let (mut h, mut dlg, mut icons, text, forms, metrics) = glass_search(&t, run);
    enter_search(
        &mut h, &mut dlg, &mut icons, &text, &forms, &metrics, "plan",
    );
    until(&mut h, &mut dlg, &mut icons, |d| has(d, "plan.txt"));
    let blue = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Blue);
    h.event(&mut dlg, &Event::Tick, &text, &blue, CLIENT, &metrics);
    assert!(!has(&dlg, "plan.txt"), "Blue shows the folder");
    h.event(&mut dlg, &Event::Tick, &text, &forms, CLIENT, &metrics);
    until(&mut h, &mut dlg, &mut icons, |d| has(d, "plan.txt"));
    assert_eq!(runs.load(Ordering::Relaxed), 2, "the search ran again");
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn closing_the_dialog_stops_the_search_under_way() {
    let t = tmp("deep-search-close");
    let stopped = Arc::new(AtomicBool::new(false));
    let (started, seen) = (Arc::new(AtomicBool::new(false)), stopped.clone());
    let begun = started.clone();
    let run: Runner = Arc::new(move |_: &Query, cancel: &AtomicBool| {
        begun.store(true, Ordering::Relaxed);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !cancel.load(Ordering::Relaxed) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        seen.store(cancel.load(Ordering::Relaxed), Ordering::Relaxed);
        None
    });
    let (mut h, mut dlg, mut icons, text, forms, metrics) = glass_search(&t, run);
    enter_search(
        &mut h, &mut dlg, &mut icons, &text, &forms, &metrics, "plan",
    );
    assert!(dlg.searching().is_some(), "the dialog waits for the search");
    settle(&mut h, &mut dlg, &mut icons, |_| {
        started.load(Ordering::Relaxed)
    });
    let cancel = reprisekit::controls::filedlg::Event::Cancel;
    assert!(matches!(
        h.handle(&mut dlg, cancel, &mut icons),
        Driven::Cancelled
    ));
    settle(&mut h, &mut dlg, &mut icons, |_| {
        stopped.load(Ordering::Relaxed)
    });
    assert_eq!(dlg.searching(), None);
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn a_relist_behind_results_keeps_the_results_lossy_names_pickable() {
    use std::os::unix::ffi::OsStrExt;
    let t = tmp("deep-search-relist");
    std::fs::create_dir_all(t.join("sub")).unwrap();
    let raw = t
        .join("sub")
        .join(std::ffi::OsStr::from_bytes(b"pl\xffan.txt"));
    std::fs::write(&raw, "").unwrap();
    let found = raw.clone();
    let run: Runner = Arc::new(move |_: &Query, _: &AtomicBool| Some(vec![found.clone()]));
    let (mut h, mut dlg, mut icons, text, forms, metrics) = glass_search(&t, run);
    enter_search(&mut h, &mut dlg, &mut icons, &text, &forms, &metrics, "pl");
    until(&mut h, &mut dlg, &mut icons, |d| d.found_shown());
    let id = h.folder.expect("a folder");
    h.list(&mut dlg, id, &mut icons, &|_: &Item| true);
    for _ in 0..1000 {
        h.take_thumbs(&mut dlg, &mut icons);
        if h.reading.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(h.reading.is_none(), "the relist lands");
    assert!(dlg.found_shown(), "the results stay");
    assert!(
        h.aliases.values().any(|v| *v == *raw.as_os_str()),
        "the result's raw path is still known"
    );
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn after_a_look_switch_and_back_the_dialog_lays_out_at_its_windows_size() {
    use reprisekit::interface::Interface;
    let t = tmp("relook-size");
    let mut h = host_in(&t);
    let look = |i| reprisekit::interfaces::theme_for(i).with_form_text(200);
    let (glass, blue) = (look(Interface::Glass), look(Interface::Blue));
    assert_ne!(glass.text, blue.text, "the looks' dialog fonts differ");
    h.set_forms(glass.clone());
    let mut dlg = h.open(&t, open_fields(), glass.text);
    let (text, metrics) = (
        TextRenderer::load(&reprisekit::theme::FontConfig::default()),
        Metrics::default(),
    );
    let given = (1000, 850);
    for (forms, size) in [(&glass, Some(given)), (&blue, None), (&glass, Some(given))] {
        h.follow_look(
            &mut dlg,
            &Paint {
                s: 1,
                ..forms.paint()
            },
        );
        let size = size.unwrap_or(dlg.client());
        h.event(&mut dlg, &Event::Resized, &text, forms, size, &metrics);
        assert_eq!(dlg.client(), size, "the window's client size");
    }
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn a_dialog_relaid_outside_a_relook_refits_its_window_instead_of_dragging_its_grip() {
    use reprisekit::interface::Interface;
    let t = tmp("relaid-refit");
    let mut h = host_in(&t);
    let look = |i| reprisekit::interfaces::theme_for(i).with_form_text(200);
    let (glass, blue) = (look(Interface::Glass), look(Interface::Blue));
    h.set_forms(glass.clone());
    let mut dlg = h.open(&t, open_fields(), glass.text);
    let (text, metrics) = (
        TextRenderer::load(&reprisekit::theme::FontConfig::default()),
        Metrics::default(),
    );
    let size = dlg.client();
    let step = h.event(&mut dlg, &Event::Tick, &text, &blue, size, &metrics);
    assert!(matches!(step, Step::Refit), "a refit, got {step:?}");
    let step = h.event(&mut dlg, &Event::Tick, &text, &blue, size, &metrics);
    assert!(
        !matches!(step, Step::Refit | Step::Resize),
        "the next event asks no size, got {step:?}"
    );
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn a_file_name_pick_is_offered_on_shift_up_and_a_middle_press_asks_for_the_primary_selection() {
    use reprisekit::controls::filedlg::Hit;
    let mut h = Host::default();
    let mut dlg = h.icons.dialog(Fields {
        title: "Save As".into(),
        accept_label: "Save".into(),
        filters: vec![],
        mode: DlgMode::Save,
        multiple: false,
    });
    dlg.set_file_name("report.pdf");
    let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
    let r = Rect::new(0, 0, CLIENT.0, CLIENT.1);
    dlg.draw(
        &mut Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32),
        &text,
        &Theme::default().paint(),
        r,
        11,
    );
    let on_name = (0..CLIENT.1)
        .flat_map(|y| (0..CLIENT.0).map(move |x| (x, y)))
        .find(|&(x, y)| dlg.hit(&text, 11, r, x, y) == Some(Hit::FileName))
        .expect("File name is drawn");
    let shift = crate::Mods {
        shift: true,
        ..crate::Mods::default()
    };
    dlg.click(
        r,
        Some(Hit::FileName),
        reprisekit::selection::Mods::default(),
    );
    let end = reprisekit::textedit::EditKey::End { select: false };
    let plain = reprisekit::selection::Mods::default();
    dlg.key(r, reprisekit::controls::form::Key::Edit(end), None, plain);
    dlg.key(
        r,
        reprisekit::controls::form::Key::Edit(reprisekit::textedit::EditKey::Home { select: true }),
        None,
        reprisekit::selection::Mods {
            ctrl: false,
            shift: true,
        },
    );
    let up = Event::KeyUp(crate::KeyInput {
        sym: keysym::SHIFT_L,
        utf8: None,
        mods: shift,
        edit: None,
    });
    assert!(matches!(send(&mut h, &mut dlg, &up), Step::None));
    let offered = crate::keys::take_clipboard_for_tests().copy_primary;
    assert_eq!(offered.as_deref(), Some("report.pdf"));

    let middle = Event::Pointer(PointerInput::Press {
        x: on_name.0,
        y: on_name.1,
        button: crate::BTN_MIDDLE,
        time: 0,
        mods: crate::Mods::default(),
    });
    assert!(matches!(send(&mut h, &mut dlg, &middle), Step::Redraw));
    assert!(crate::keys::take_clipboard_for_tests().paste_primary);
    assert!(dlg.paste("new"));
    assert!(dlg.file_name().contains("new"));
}

#[test]
fn a_cancelled_dialogs_read_does_not_replace_the_next() {
    let t = tempfile::tempdir().unwrap();
    let file = t.path().join("filedialog.toml");
    let (first, slow, doc) = (
        t.path().join("first"),
        t.path().join("slow"),
        t.path().join("doc"),
    );
    for d in [&first, &slow, &doc] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(slow.join("slow.txt"), "").unwrap();
    std::fs::write(doc.join("doc.txt"), "").unwrap();
    let u = Theme::default().text;
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut h = host_of(&file, "test.app");
    let keep = |_: &Item| true;
    let read_of = |dir: &Path| {
        read(
            dir.to_path_buf(),
            false,
            keep,
            1,
            reprisekit::icontheme::LISTING_PX,
        )
    };

    let mut cancelled = h.open(&first, open_fields(), u);
    h.ensure_listed(&mut cancelled, &mut icons, &keep);
    let key = ReadKey::of(&cancelled, h.folders.id(&slow), icons.scale());
    let (answer, job) = Job::pair();
    let start: StartRead = Box::new(move |path: &Path, _| {
        let path = path.to_path_buf();
        Job::spawn(None, move || {
            read(path, false, keep, 1, reprisekit::icontheme::LISTING_PX)
        })
    });
    h.again = Some((key.clone(), slow.clone(), start));
    h.reading = Some((key, job));
    let held = (Job::pair(), Job::pair(), Job::pair());
    h.restyling = Some((held.0).1);
    h.climbing = Some((slow.clone(), (held.1).1));
    h.chevron = Some((h.folders.id(&slow), (held.2).1));
    drop(cancelled);

    let mut dlg = h.open(&doc, open_fields(), u);
    assert!(
        h.restyling.is_none() && h.climbing.is_none() && h.chevron.is_none(),
        "opening a dialog drops the last dialog's restyle, climb and chevron reads"
    );
    h.ensure_listed(&mut dlg, &mut icons, &keep);
    let names =
        |dlg: &FileDlg| -> Vec<String> { dlg.entries().iter().map(|e| e.name.clone()).collect() };
    assert_eq!(
        (dlg.folder(), names(&dlg)),
        (Some(h.folders.id(&doc)), vec!["doc.txt".to_string()]),
        "the new dialog lists the folder it opened on"
    );

    answer.send(read_of(&slow)).ok();
    h.take_thumbs(&mut dlg, &mut icons);
    assert_eq!(
        (shown(&h), names(&dlg)),
        (doc, vec!["doc.txt".to_string()]),
        "the dialog and File name stay on doc once the cancelled read lands"
    );
}

/// Each event leaves the file list's focus mark where the keyboard is: Tab round every stop and
/// the dialog has nothing left to bring in line.
#[test]
fn tab_round_the_dialog_keeps_the_lists_focus_mark_in_step() {
    use reprisekit::controls::filedlg::{Crumb, Folder};
    let mut dlg = FileDlg::new(open_fields(), vec![]);
    dlg.set_listing(Folder {
        id: 1,
        parent: None,
        crumbs: vec![Crumb {
            id: 1,
            label: "Folder".into(),
            depth: 0,
            icon: None,
        }],
        entries: vec![Entry {
            name: "a.txt".into(),
            ..Default::default()
        }],
    });
    let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
    let mut host = Host::default();
    for _ in 0..12 {
        let tab = key(keysym::TAB, false, None);
        host.event(
            &mut dlg,
            &tab,
            &text,
            &Theme::default(),
            CLIENT,
            &Metrics::default(),
        );
        assert!(!dlg.hold_list_keys(), "the host brought the list in line");
    }
}

/// The window taking or losing the keyboard reaches the dialog at every Tab stop, the file
/// list's included, so the list greys its selection while another window has the keyboard.
#[test]
fn the_windows_keyboard_reaches_the_dialog_at_every_tab_stop() {
    use reprisekit::controls::filedlg::{Crumb, Folder};
    let mut dlg = FileDlg::new(open_fields(), vec![]);
    dlg.set_listing(Folder {
        id: 1,
        parent: None,
        crumbs: vec![Crumb {
            id: 1,
            label: "Folder".into(),
            depth: 0,
            icon: None,
        }],
        entries: vec![Entry {
            name: "a.txt".into(),
            ..Default::default()
        }],
    });
    let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
    let mut host = Host::default();
    let mut deliver = |dlg: &mut FileDlg, ev: &Event| {
        host.event(
            dlg,
            ev,
            &text,
            &Theme::default(),
            CLIENT,
            &Metrics::default(),
        );
    };
    for _ in 0..12 {
        deliver(&mut dlg, &key(keysym::TAB, false, None));
        for has in [false, true] {
            deliver(&mut dlg, &Event::Focus(has));
            dlg.set_keyboard(has);
            assert!(
                !dlg.hold_list_keys(),
                "the host passed on Focus({has}) and brought the list in line"
            );
        }
    }
}

#[test]
fn a_click_behind_the_suggested_name_lets_a_key_add_to_it() {
    use reprisekit::controls::filedlg::Hit;
    let mut h = Host::default();
    let mut dlg = open_dlg(&mut h);
    dlg.set_file_name("report.pdf");
    let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
    let r = Rect::new(0, 0, CLIENT.0, CLIENT.1);
    let theme = Theme::default();
    let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
    dlg.draw(&mut c, &text, &theme.paint(), r, theme.fonts.size_px);
    let (x, y) = (0..CLIENT.1)
        .rev()
        .flat_map(|y| (0..CLIENT.0).rev().map(move |x| (x, y)))
        .find(|&(x, y)| dlg.hit(&text, 11, r, x, y) == Some(Hit::FileName))
        .expect("File name");
    let left = Event::Pointer(PointerInput::Press {
        x,
        y,
        button: crate::BTN_LEFT,
        time: 0,
        mods: crate::Mods::default(),
    });
    send(&mut h, &mut dlg, &left);
    send(
        &mut h,
        &mut dlg,
        &press('x' as u32, false, false, Some("x")),
    );
    assert_eq!(dlg.file_name(), "report.pdfx");
}
