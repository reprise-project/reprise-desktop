use super::*;
use crate::filebox::{self, LOGIN_BOX};
use reprisebus::mutex::lock;
use reprisebus::testbus;
use reprisebus::testsession::TestDir as _;
use reprisekit::controls::filedlg::CLIENT;
use reprisekit::controls::netconnect as nc;
use reprisekit::controls::pathcomplete::Entry as CompleteEntry;
use reprisekit::interface::Interface;
use reprisekit::textedit::EditKey;
use std::os::unix::fs::PermissionsExt;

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
        Extensions::Show,
        false,
        picks(folders_only, None, keep),
        icons.scale(),
        reprisekit::icontheme::LISTING_PX,
    );
    let specials = reprisefs::places::UserDirs::read().special_folders();
    listing(folders, id, r, icons, [true; 4], false, &specials).folder
}

impl Icons {
    /// With the built-in tiles.
    fn dialog(&self, fields: Fields) -> FileDlg {
        self.dialog_with(fields, &dialog_places(&UserDirs::read(), &[], &[]))
    }
}

fn host_in(t: &Path) -> Host {
    let mut h = Host::default();
    h.folder = Some(h.folders.id(t));
    h
}

fn tmp(tag: &str) -> PathBuf {
    let t = std::env::temp_dir().join(format!("repriseapp-host-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(t.join("sub")).unwrap();
    t.file("a.txt", "");
    t
}

fn key(sym: u32, ctrl: bool, utf8: Option<&str>) -> Event {
    let mods = crate::Mods { ctrl, ..Default::default() };
    Event::Key(crate::KeyInput::pressed(sym, utf8, mods))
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
    };
    let host = || Host {
        memory: Some(Memory { file: file.clone(), app: "test.app".into() }),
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
    dlg.click(r, Some(Hit::Menu { level: 0, row: Some(5) }), Mods::default());
    for _ in 0..2 {
        dlg.click(r, Some(Hit::Shell(shellview::Hit::Header(3))), Mods::default());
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
    let dir = t.folder("docs");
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
    assert!(dlg.entries().iter().any(|e| e.name == ".x" && e.hidden), "the dot file draws faded");

    let mut h = host_of(&file, "test.app");
    let mut dlg = h.open(&dir, open_fields(), theme.text);
    assert!(dlg.show_hidden());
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
    }
}

fn host_of(file: &Path, app: &str) -> Host {
    Host { memory: Some(Memory { file: file.to_path_buf(), app: app.into() }), ..Host::default() }
}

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
    docs.file("a.txt", "");
    music.file("b.ogg", "");
    let u = Theme::default().text;

    let mut editor = host_of(&file, "org.example.Editor");
    editor.open_last(at(t.path()), open_fields(), u);
    editor.folder = Some(editor.folders.id(&docs));
    assert_eq!(editor.resolve("a.txt"), Ok(Resolved::File(docs.join("a.txt"))));
    let mut dlg = editor.open_last(at(t.path()), open_fields(), u);
    dlg.restore(Remembered { mode: Mode::Icons, ..Remembered::default() });
    editor.remember(&dlg);

    let mut player = host_of(&file, "org.example.Player");
    player.open_last(at(t.path()), open_fields(), u);
    player.folder = Some(player.folders.id(&music));
    assert_eq!(player.resolve("b.ogg"), Ok(Resolved::File(music.join("b.ogg"))));

    let mut editor = host_of(&file, "org.example.Editor");
    let dlg = editor.open_last(at(t.path()), open_fields(), u);
    assert_eq!(shown(&editor), docs);
    assert_eq!(dlg.remembered().mode, Mode::Icons);
    let mut player = host_of(&file, "org.example.Player");
    let dlg = player.open_last(at(t.path()), open_fields(), u);
    assert_eq!(shown(&player), music);
    assert_eq!(dlg.remembered(), Remembered::default(), "and its own view");
    let mut fresh = host_of(&file, "org.example.New");
    fresh.open_last(at(t.path()), open_fields(), u);
    assert_eq!(shown(&fresh), t.path(), "an app with nothing kept opens at the fallback");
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
    let (doc, last, own) = (t.path().join("doc"), t.path().join("last"), t.path().join("own"));
    for d in [&doc, &last, &own] {
        std::fs::create_dir_all(d).unwrap();
    }
    let u = Theme::default().text;
    let mut h = host_of(&file, "test.app");
    h.open_at(Some(&doc), at(&own), open_fields(), u);
    assert_eq!(shown(&h), doc);
    std::fs::remove_dir(&doc).unwrap();
    h.open_at(Some(&doc), at(&own), open_fields(), u);
    assert_eq!(shown(&h), own, "no last folder: the fallback, not the folder above");
    h.keep_folder(&last);
    h.open_at(Some(&doc), at(&own), open_fields(), u);
    assert_eq!(shown(&h), last);
}

#[test]
fn a_last_folder_that_does_not_answer_opens_on_home() {
    let (_answer, gate) = std::sync::mpsc::channel::<()>();
    let hung = move || {
        gate.recv().ok();
        PathBuf::from("/fallback")
    };
    assert_eq!(last_folder(None, hung, std::time::Duration::from_millis(20)), home());
}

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

    // A FIFO blocks its reader as a file on a stopped network mount does.
    std::fs::remove_file(&file).unwrap();
    reprisebus::testbus::mkfifo(&file);
    let fifo = file.clone();
    let out = h.home_files().send(move || repriseconf::filedialog::load(&fifo));
    assert_eq!(out.wait(Duration::ZERO), None);
    let (opened, ended) = std::sync::mpsc::channel::<()>();
    let fifo = file.clone();
    std::thread::spawn(move || {
        if ended.recv_timeout(reprisebus::testbus::CEILING).is_err() {
            std::fs::write(&fifo, "").ok();
        }
    });
    let start = std::time::Instant::now();
    let dlg = h.open_last(at(&own), open_fields(), u);
    assert!(
        start.elapsed() < reprisebus::testbus::CEILING / 2,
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

#[test]
fn a_user_dirs_file_that_does_not_answer_leaves_listing_alone() {
    use std::time::{Duration, Instant};
    // The FIFO would block every other test.
    if !reprisebus::testsession::alone(|_| ()) {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let own = t.path().join("own");
    std::fs::create_dir_all(own.join("sub")).unwrap();
    let mut h = host_of(&t.path().join("filedialog.toml"), "test.app");
    let file = reprisefs::places::user_dirs_file();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    reprisebus::testbus::mkfifo(&file);
    // An earlier open's read went out to the FIFO and never came back.
    let out = h.home_files().send(UserDirs::read);
    assert!(out.wait(Duration::ZERO).is_none());

    let start = Instant::now();
    let mut dlg = h.open_last(at(&own), open_fields(), Theme::default().text);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let id = h.folder.expect("a folder");
    h.list(&mut dlg, id, &mut icons, &|_: &Item| true);
    assert!(
        start.elapsed() < reprisebus::testbus::CEILING / 8,
        "the open waited on user-dirs.dirs"
    );
    assert!(has(&dlg, "sub"));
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
fn a_last_folder_still_there_skips_the_fallback() {
    let t = tempfile::tempdir().unwrap();
    let job = folder_or(Some(t.path().to_path_buf()), || panic!("the fallback is not looked up"));
    assert_eq!(job.wait(std::time::Duration::from_secs(30)), Some(t.path().to_path_buf()));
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
    });
    dlg.set_text(base.text);
    let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
    let metrics = Metrics::default();
    let grown = base.with_form_text(200);
    dlg.follow_look(&grown.paint());
    let big = grown.text.size(CLIENT);
    assert_eq!(dlg.client(), big, "the old window size does not hold it back");
    let held = (CLIENT.0 + 100, CLIENT.1 + 50);
    h.event(&mut dlg, &Event::Resized, &text, &grown, held, &metrics);
    assert_eq!(dlg.client(), held, "a window its screen holds back");
    h.event(&mut dlg, &Event::Resized, &text, &grown, big, &metrics);
    assert_eq!(dlg.client(), big, "the window's resize to it stands");

    dlg.follow_look(&base.paint());
    assert_eq!(dlg.client(), CLIENT, "at 100% it takes its own size again");
    let wide = (CLIENT.0 + 300, CLIENT.1 + 200);
    h.event(&mut dlg, &Event::Resized, &text, &base, wide, &metrics);
    dlg.follow_look(&grown.paint());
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
        crumbs: vec![Crumb { id, label: "Folder".into(), depth: 0, icon: None }],
        entries: vec![],
    };
    let mut h = Host::default();
    let mut dlg = h.icons.dialog(Fields {
        title: String::new(),
        accept_label: String::new(),
        filters: vec![],
        mode: DlgMode::Open,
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
        h.event(&mut dlg, &thumb(0x113), &text, &Theme::default(), CLIENT, &Metrics::default()),
        Step::Out(E::NeedListing(1))
    ));
    dlg.set_listing(listing(1));
    assert!(matches!(
        h.event(&mut dlg, &thumb(0x114), &text, &Theme::default(), CLIENT, &Metrics::default()),
        Step::Out(E::NeedListing(2))
    ));
}

#[test]
fn ctrl_space_toggles_a_file_into_a_multiple_pick() {
    let mut dlg = FileDlg::new(
        Fields {
            title: "Open".into(),
            accept_label: "Open".into(),
            filters: vec!["All Files".into()],
            mode: DlgMode::Open,
        },
        vec![],
    );
    dlg.multiple = true;
    let file = |name: &str| Entry { name: name.into(), ..Default::default() };
    dlg.set_listing(Folder {
        id: 1,
        parent: None,
        crumbs: vec![Crumb { id: 1, label: "Folder".into(), depth: 0, icon: None }],
        entries: vec![file("a.txt"), file("b.txt")],
    });
    let (w, h) = dlg.client();
    let r = Rect::new(0, 0, w, h);
    dlg.click(r, Some(Hit::Shell(shellview::Hit::Entry(0))), Mods::default());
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
fn a_typed_name_leads_from_the_open_folder_home_or_the_root() {
    let t = tmp("typed");
    let (sub, file) = (t.join("sub"), t.join("a.txt"));
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap();
    for (what, open, typed, want) in [
        ("a new name", &t, "new.txt", Some(("file", t.join("new.txt")))),
        ("up", &sub, "../a.txt", Some(("file", file.clone()))),
        ("up and down", &sub, "../sub/x.txt", Some(("file", sub.join("x.txt")))),
        ("a full path", &sub, file.to_str().unwrap(), Some(("file", file.clone()))),
        ("home", &t, "~", Some(("folder", home))),
        ("in a missing folder", &t, "nope/x.txt", None),
    ] {
        let led = match host_in(open).resolve(typed) {
            Ok(Resolved::File(p)) => Some(("file", p)),
            Ok(Resolved::Folder(_, p)) => Some(("folder", p)),
            Err(_) => None,
        };
        assert_eq!(led, want, "{what}");
    }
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
            Probed { folder: true, parent: true, file: Some(true) }
        }),
    ));
    let start = std::time::Instant::now();
    assert_eq!(h.resolve("gone"), Err(format!("{} is not responding.", t.join("gone").display())));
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
    });
    h.list(&mut dlg, id, &mut icons, &|_| true);
    let shown =
        dlg.entries().iter().find(|e| e.name.starts_with("caf")).expect("listed").name.clone();
    assert_eq!(h.resolve(&shown), Ok(Resolved::File(raw.clone())));
    h.alias("caf?.pdf".into(), std::ffi::OsString::from_vec(b"caf\xe9.pdf".to_vec()));
    assert_eq!(
        h.resolve("caf?.pdf"),
        Ok(Resolved::File(t.join(std::ffi::OsStr::from_bytes(b"caf\xe9.pdf"))))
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
    assert_eq!(names(f), vec!["sub"], "a filter that keeps nothing still keeps folders");
    let all = |_: &reprisefs::listing::Item| true;
    let f = listed(&mut folders, id, &mut icons, true, all);
    assert_eq!(names(f), vec!["sub"], "folder mode lists folders only");
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn the_picked_type_filters_the_listing() {
    let t = tmp("types");
    t.file("bash", "");
    t.file("b.conf", "");
    let mut h = host_in(&t);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = h.icons.dialog(Fields {
        title: "Open".into(),
        accept_label: "Open".into(),
        filters: vec!["Text Documents (*.txt)".into(), "All Files (*.*)".into()],
        mode: DlgMode::Open,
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
    });
    let names = |d: &FileDlg| d.entries().iter().map(|e| e.name.clone()).collect::<Vec<_>>();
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
    h.drive(&mut dlg, &changed, &mut ctx);
    assert!(!h.type_moved(&dlg));
    let rows = names(&dlg);
    assert!(!rows.iter().any(|n| n.ends_with(".png")), "{rows:?}");
    let jpg = rows.iter().position(|n| n == "c.jpg").expect("c.jpg listed");
    let (w, hh) = dlg.client();
    let hit = Some(Hit::Shell(shellview::Hit::Entry(jpg)));
    dlg.click(Rect::new(0, 0, w, hh), hit, Mods::default());
    assert_eq!(dlg.file_name(), "c.jpg", "a click lands on the row drawn");
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn only_the_folder_shown_is_read_again() {
    let t = tmp("gvfs");
    let mut h = host_in(&t);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = h.icons.dialog(Fields {
        title: "Open".into(),
        accept_label: "Open".into(),
        filters: vec![],
        mode: DlgMode::Open,
    });
    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
    h.read_again(&BTreeSet::from([PathBuf::from("/srv/elsewhere")]));
    assert!(h.reading.is_none(), "a change in another folder is left");
    h.read_again(&BTreeSet::from([t.clone()]));
    assert!(h.reading.is_some());
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn a_typed_pattern_lists_through_it() {
    use reprisekit::controls::filedlg::Event as E;
    let t = tmp("wildcard");
    t.file("bash", "");
    t.file("sub/x.conf", "");
    t.file("sub/y.txt", "");
    let mut h = host_in(&t);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = h.icons.dialog(Fields {
        title: "Open".into(),
        accept_label: "Open".into(),
        filters: vec!["Text Documents (*.txt)".into(), "All Files (*.*)".into()],
        mode: DlgMode::Open,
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
    assert_eq!(dlg.file_name(), "nowhere/*.txt");
    assert_eq!(dlg.wildcard(), Some("*.conf"), "the filter stays");
    assert_eq!(names(&dlg), ["x.conf"], "the listing stays");
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn place_icons_land_on_the_tiles_in_order() {
    let one = || Some(Canvas::new(1, 1));
    let icons = Icons { places: [one(), None, one(), None, one(), None], ..Icons::default() };
    let places = icons.places_for(&dialog_places(&UserDirs::read(), &[], &[]));
    let got: Vec<bool> = places.iter().map(|p| p.icon.is_some()).collect();
    assert_eq!(got, [true, false, true, false, true, false]);
}

#[test]
fn a_listed_subfolder_carries_a_resolvable_id_and_hidden_entries_are_left_out() {
    let t = std::env::temp_dir().join(format!("repriseapp-filedlg-{}", std::process::id()));
    std::fs::create_dir_all(t.join("sub")).unwrap();
    t.file("a.txt", "");
    t.file(".hidden", "");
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
    assert!(dlg.folder().is_none(), "an id that does not resolve lists nothing");
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn the_wheel_scrolls_the_view_under_the_pointer() {
    use reprisekit::pointer::WHEEL_ROWS;
    let t = tempfile::tempdir().unwrap();
    for i in 0..60 {
        t.file(format!("f{i:02}.txt"), "");
    }
    let mut h = host_in(t.path());
    let mut dlg = open_dlg(&mut h);
    let mut icons = IconCache::new(IconTheme::load("test", &[]));
    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
    view(&mut h, &mut dlg, Mode::Icons);
    let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
    let client = Rect::new(0, 0, dlg.client().0, dlg.client().1);
    let on_entry = |&(x, y): &(i32, i32)| {
        let hit = dlg.hit(&text, 11, client, x, y);
        matches!(hit, Some(Hit::Shell(reprisekit::controls::shellview::Hit::Entry(_))))
    };
    let mut points =
        (0..client.height * client.width).map(|i| (i % client.width, i / client.width));
    let entry = points.find(on_entry).expect("an entry is on screen");
    let mut wheel =
        |(x, y), rows| send(&mut h, &mut dlg, &Event::Pointer(PointerInput::Scroll { x, y, rows }));
    assert!(matches!(wheel(entry, -WHEEL_ROWS), Step::None), "at the top");
    assert!(matches!(wheel(entry, WHEEL_ROWS), Step::Scrolled(..)));
    assert!(matches!(wheel((1, 1), WHEEL_ROWS), Step::None), "off the view");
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
    image::RgbaImage::from_pixel(w, h, image::Rgba([r, g, b, a])).save(path).unwrap();
}

fn flat_icons(t: &Path) -> IconCache {
    let icons = [
        ("folder", FOLDER),
        ("text-x-generic", GENERIC),
        ("text-plain", TEXT),
        ("image-x-generic", PICTURE),
        ("application-x-executable", PROGRAM),
        ("computer", FOLDER),
        ("go-up", FOLDER),
    ];
    png_icons(t, "flat", &icons)
}

/// Theme `name` of flat colours at 16, 32 and 48 px.
fn png_icons(t: &Path, name: &str, icons: &[(&str, u32)]) -> IconCache {
    let root = t.join(format!("{name}-icons"));
    let theme = root.join(name);
    let dirs = ["16x16/places", "32x32/places", "48x48/places"];
    let mut index = format!("[Icon Theme]\nName={name}\nDirectories={}\n", dirs.join(","));
    for (d, px) in dirs.iter().zip([16, 32, 48]) {
        index += &format!("\n[{d}]\nSize={px}\nType=Fixed\n");
        std::fs::create_dir_all(theme.join(d)).unwrap();
        for (icon, argb) in icons {
            png(&theme.join(d).join(format!("{icon}.png")), px, px, *argb);
        }
    }
    theme.file("index.theme", index);
    IconCache::new(reprisekit::icontheme::IconTheme::load(name, &[root]))
}

/// `t` holds a folder, a 2 KB text file and a 40x30 picture.
fn pictures_folder() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("list");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    dir.file("notes.txt", [b'x'; 2048]);
    png(&dir.join("pic.png"), 40, 30, PIXELS);
    t
}

fn open_dlg(h: &mut Host) -> FileDlg {
    h.icons.dialog(Fields {
        title: "Open".into(),
        accept_label: "Open".into(),
        filters: vec!["All Files".into()],
        mode: DlgMode::Open,
    })
}

fn entry<'a>(dlg: &'a FileDlg, name: &str) -> &'a Entry {
    dlg.entries().iter().find(|e| e.name == name).expect(name)
}

fn colour(icon: &Option<std::rc::Rc<Canvas>>) -> Option<(u32, u32)> {
    icon.as_ref().map(|c| (c.width, c.get(c.width as i32 / 2, c.height as i32 / 2)))
}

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
    dlg.click(r, Some(Hit::Menu { level: 0, row: Some(i) }), Mods::default());
    h.ask_thumbs(dlg);
}

/// Takes thumbnails and icon files until some are in.
fn settle_thumbs(h: &mut Host, dlg: &mut FileDlg, icons: &mut IconCache) {
    testbus::until("a thumbnail or an icon arrives", || h.take_thumbs(dlg, icons));
    land_icons(h, dlg, icons);
}

/// The dialog's turns until no theme icon it asked for is still to come.
fn land_icons(h: &mut Host, dlg: &mut FileDlg, icons: &mut IconCache) {
    while crate::iconjobs::decode_now(icons) {
        h.icons_landed(dlg, icons);
    }
}

fn thumbs_without_cache(h: &mut Host) {
    h.thumbs = Some(Thumbs::new(
        std::sync::Arc::new(crate::decode::Decoders::default_set()),
        None,
        false,
        crate::waker(),
    ));
}

#[test]
fn a_listing_gives_entries_their_icons_at_every_size_and_tiles_lines() {
    let t = pictures_folder();
    let mut icons = flat_icons(t.path());
    let mut h = host_in(&t.path().join("list"));
    let mut dlg = open_dlg(&mut h);
    h.ensure_listed(&mut dlg, &mut icons, &|_| true);
    land_icons(&mut h, &mut dlg, &mut icons);
    let sizes = |e: &Entry| [&e.icon, &e.icon32, &e.icon48].map(colour);
    let folder = entry(&dlg, "sub");
    assert_eq!(sizes(folder), [Some((16, FOLDER)), Some((32, FOLDER)), Some((48, FOLDER))]);
    assert!(folder.detail.is_empty(), "a folder's tile names it alone");
    let notes = entry(&dlg, "notes.txt");
    assert_eq!(sizes(notes), [Some((16, TEXT)), Some((32, TEXT)), Some((48, TEXT))]);
    assert_eq!(notes.detail, [notes.kind.clone(), "2 KB".into()]);
    let pic = entry(&dlg, "pic.png");
    assert_eq!(sizes(pic), [Some((16, PICTURE)), Some((32, PICTURE)), Some((48, PICTURE))]);
    assert!(pic.thumb.is_none(), "no thumbnail before it is decoded");
    assert_eq!(pic.detail[0], pic.kind);
}

#[test]
fn with_exec_icon_every_file_with_an_execute_bit_wears_the_program_icon() {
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
        land_icons(&mut h, &mut dlg, &mut icons);
        let want = if exec_icon { PROGRAM } else { TEXT };
        assert_eq!(colour(&entry(&dlg, "notes.txt").icon), Some((16, want)));
        assert_eq!(colour(&entry(&dlg, "sub").icon), Some((16, FOLDER)));
        assert_eq!(colour(&entry(&dlg, "pic.png").icon), Some((16, PICTURE)));
    }
}

/// SVGs drawing `names` in flat colours, plus `folder-music`, which never decodes.
fn svg_icons(t: &Path, names: &[(&str, u32)]) -> IconCache {
    let root = t.join("svgicons");
    let dir = root.folder("svg/scalable/places");
    let index = "[Icon Theme]\nName=Svg\nDirectories=scalable/places\n\n[scalable/places]\nSize=48\nMinSize=8\nMaxSize=512\nType=Scalable\n";
    root.file("svg/index.theme", index);
    for (name, argb) in names {
        let rgb = argb & 0xff_ffff;
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"48\"><rect width=\"48\" height=\"48\" fill=\"#{rgb:06x}\"/></svg>"
        );
        dir.file(format!("{name}.svg"), svg);
    }
    dir.file("folder-music.svg", "<svg");
    IconCache::new(reprisekit::icontheme::IconTheme::load("svg", &[root]))
}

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
    h.icons = Icons::fetch(&mut icons, TextUnits::ONE);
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
    testbus::until("the plain folder's icon", || {
        crate::iconjobs::decode_now(&mut icons);
        h.take_thumbs(&mut dlg, &mut icons);
        sizes(&dlg, "music") == each(FOLDER)
    });
    assert_eq!(sizes(&dlg, "sub"), each(FOLDER));
    assert_eq!(sizes(&dlg, "notes.txt"), each(TEXT));
    assert_eq!(up(&h), Some(FOLDER));
    let want = open_dlg(&mut h);
    assert_eq!(
        dlg.places().iter().map(|p| p.icon.clone()).collect::<Vec<_>>(),
        want.places().iter().map(|p| p.icon.clone()).collect::<Vec<_>>()
    );
    assert_eq!(h.icons.waiting, 0);
}

#[test]
fn a_box_icon_lands_off_the_loop_and_a_broken_one_leaves_none() {
    let t = tempfile::tempdir().unwrap();
    let mut icons = svg_icons(t.path(), &[("user-trash-full", TEXT)]);
    let broken = t.path().join("svgicons/svg/scalable/places/dialog-error.svg");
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
        assert!(h.box_landed(&mut icons), "{icon}: the landing asks for the box");
        assert!(h.prime_box(&mut icons));
        assert_eq!(mid(&h), want, "{icon}");
        assert!(!h.box_landed(&mut icons));
    }
}

#[test]
fn a_new_icon_theme_gives_the_listed_entries_its_icons() {
    // A folder whose own icon the old theme lacked wears it now.
    let t = pictures_folder();
    let dir = t.path().join("list");
    std::fs::create_dir(dir.join("music")).unwrap();
    reprisefs::meta::set_folder_icon(&dir.join("music"), Some("folder-music")).unwrap();
    let mut icons = flat_icons(t.path());
    let mut h = host_in(&dir);
    let mut dlg = open_dlg(&mut h);
    h.ensure_listed(&mut dlg, &mut icons, &|_| true);
    let wake = crate::waker();
    h.follow_scale(&mut dlg, 1, &mut icons, &wake);
    land_icons(&mut h, &mut dlg, &mut icons);
    let sizes = |dlg: &FileDlg, name: &str| {
        let e = entry(dlg, name);
        [&e.icon, &e.icon32, &e.icon48].map(colour)
    };
    assert_eq!(sizes(&dlg, "sub")[0], Some((16, FOLDER)));
    assert_eq!(sizes(&dlg, "music")[0], Some((16, FOLDER)), "flat has no folder-music");
    view(&mut h, &mut dlg, Mode::List);
    let shown = dlg.entries().to_vec();

    let mut dark = png_icons(t.path(), "dark", &[("folder", PICTURE), ("folder-music", TEXT)]);
    h.follow_scale(&mut dlg, 1, &mut dark, &wake);
    settle_thumbs(&mut h, &mut dlg, &mut dark);
    let each = |c| [Some((16, c)), Some((32, c)), Some((48, c))];
    assert_eq!(sizes(&dlg, "sub"), each(PICTURE));
    assert_eq!(sizes(&dlg, "music"), each(TEXT));
    let names = |e: &[Entry]| e.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(dlg.entries()), names(&shown));
    assert_eq!(dlg.view(), Mode::List);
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

    t.file("list/new.txt", "");
    let id = h.folder.unwrap();
    h.list(&mut dlg, id, &mut icons, &|_| true);
    assert!(has(&dlg, "new.txt"));
    assert_eq!(entry(&dlg, "pic.png").detail[0], "40 x 30");
    let path = t.path().join("list/pic.png");
    assert!(!h.thumbs.as_ref().unwrap().asked(&path, 1), "the size is not asked for again");
}

#[test]
fn thumbnail_requests_follow_the_dialogs_view() {
    use reprisekit::controls::filedlg::Event as E;
    const PICTURES: usize = 5000;
    let t = tempfile::tempdir().unwrap();
    for i in 0..PICTURES {
        t.file(format!("{i:04}.png"), "x");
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
        (paths.iter()).filter(|p| worker.asked(p, 1)).cloned().collect()
    };
    let near = dlg.near_view().len();
    assert!(near < PICTURES / 10, "{near} entries near the view");
    let first = asked(&h).len();
    assert!(first > 0 && first <= near, "{first} asked");
    h.thumbs.as_ref().unwrap().let_go();
    h.take_thumbs(&mut dlg, &mut icons);
    assert_eq!(asked(&h).len(), first, "asked again once the drive answers");

    let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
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
        let rows = 4 * reprisekit::pointer::WHEEL_ROWS;
        if matches!(dlg.wheel(&text, 11, r, hit, rows), E::None) {
            break;
        }
        h.ask_thumbs(&dlg);
        let now = asked(&h).len();
        assert!(now <= dlg.near_view().len(), "{now} asked after a scroll");
    }
    let last = &dlg.entries()[PICTURES - 1];
    assert!(last.thumb.is_some());
    assert!(held_most <= shellview::THUMB_BUDGET, "{held_most} bytes of thumbnails held");
    assert!(dlg.entries()[1].thumb.is_none(), "the second picture's went");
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
    let wake = crate::waker();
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
fn a_new_draw_scale_or_text_size_fetches_the_places_and_toolbar_icons_again() {
    let t = pictures_folder();
    let mut icons = flat_icons(t.path());
    let mut h = host_in(&t.path().join("list"));
    h.icons = Icons::fetch(&mut icons, TextUnits::ONE);
    let mut dlg = open_dlg(&mut h);
    let wake = crate::waker();
    let (one, twice) = (TextUnits::ONE, TextUnits::new(22, 11));
    for (what, scale, text, sides) in [
        ("as opened", 1, one, [32, 16, 16]),
        ("scale 2, the host has its icons", 2, one, [32, 16, 16]),
        ("scale 1 again", 1, one, [32, 16, 16]),
        ("text at 200%", 1, twice, [64, 32, 32]),
        ("text at 100% again", 1, one, [32, 16, 16]),
    ] {
        icons.set_scale(scale);
        if scale == 2 {
            h.icons = Icons::fetch(&mut icons, text);
        }
        dlg.set_text(text);
        h.follow_scale(&mut dlg, scale, &mut icons, &wake);
        let worn = [&h.icons.places[5], &h.icons.toolbar[1], &h.icons.toolbar[3]]
            .map(|c| c.as_ref().map(|c| (c.scale(), c.width)));
        assert_eq!(worn, sides.map(|side| Some((scale, side))), "Computer, Up and Views: {what}");
        let mut fresh = Host { icons: Icons::fetch(&mut icons, text), ..Host::default() };
        let mut want = open_dlg(&mut fresh);
        want.set_text(text);
        h.wear_drives(&mut want);
        assert!(dlg == want, "the dialog wears them: {what}");
    }
}

#[test]
fn the_look_in_field_wears_a_folder_icon() {
    let t = pictures_folder();
    let mut icons = flat_icons(t.path());
    let wake = crate::waker();
    let worn = |h: &Host, dlg: &FileDlg| {
        let mut want = dlg.clone();
        want.set_folder_icon(h.icons.folder.clone());
        *dlg == want
    };
    let mut h = host_in(&t.path().join("list"));
    let mut dlg = open_dlg(&mut h);
    h.ensure_listed(&mut dlg, &mut icons, &|_| true);
    h.follow_scale(&mut dlg, 1, &mut icons, &wake);
    land_icons(&mut h, &mut dlg, &mut icons);
    let folder = h.icons.folder.as_ref().map(|c| (c.width, c.get(8, 8)));
    assert_eq!(folder, Some((16, FOLDER)));
    assert!(worn(&h, &dlg), "listed before the first draw");

    h.list(&mut dlg, h.folder.unwrap(), &mut icons, &|_| true);
    assert!(worn(&h, &dlg), "listed again after it");

    dlg.set_text(TextUnits::new(22, 11));
    h.follow_scale(&mut dlg, 1, &mut icons, &wake);
    land_icons(&mut h, &mut dlg, &mut icons);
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
    let at = |name: &str| LINK_ICONS.iter().position(|&n| n == name).map(|i| i as u32 + 1);
    assert_eq!(width(DriveKind::Local), at("drive-harddisk"));
    assert_eq!(width(DriveKind::Optical), at("media-optical"));
    assert_eq!(width(DriveKind::Network), at("folder-remote"));
    assert_eq!(width(DriveKind::Removable), at("drive-removable-media"));
    assert_eq!(width(DriveKind::Server), at("network-server"));
    assert_eq!(width(DriveKind::Portable(Gadget::Phone)), at("phone"));
    assert_eq!(width(DriveKind::Portable(Gadget::Camera)), at("camera-photo"));
    assert_eq!(width(DriveKind::Portable(Gadget::Player)), at("multimedia-player"));
}

#[test]
fn a_new_icon_theme_gives_the_places_and_toolbar_its_icons() {
    let t = pictures_folder();
    let mut icons = flat_icons(t.path());
    let mut h = host_in(&t.path().join("list"));
    h.icons = Icons::fetch(&mut icons, TextUnits::ONE);
    let mut dlg = open_dlg(&mut h);
    let wake = crate::waker();
    h.follow_scale(&mut dlg, 1, &mut icons, &wake);

    let mut icons = png_icons(t.path(), "dark", &[("computer", TEXT)]);
    h.follow_scale(&mut dlg, 1, &mut icons, &wake);
    land_icons(&mut h, &mut dlg, &mut icons);

    let mut fresh = Host { icons: Icons::fetch(&mut icons, TextUnits::ONE), ..Host::default() };
    let computer = fresh.icons.places[5].as_ref().expect("the dark Computer");
    assert_eq!(computer.get(16, 16), TEXT, "Computer's tile from the dark theme");
    assert!(fresh.icons.toolbar[1].is_none(), "the dark theme has no Up");
    let mut want = open_dlg(&mut fresh);
    h.wear_drives(&mut want);
    assert!(dlg == want);
}

const OWN: u32 = 0xff80_20a0;

/// A [`pictures_folder`] with the icon file, a square of [`OWN`], that its `sub` wears.
fn own_icon_folder() -> (tempfile::TempDir, PathBuf) {
    let t = pictures_folder();
    let own = t.path().join("own.png");
    png(&own, 96, 96, OWN);
    t.file("list/sub/.directory", format!("[Desktop Entry]\nIcon={}\n", own.display()));
    (t, own)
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
    let (t, own) = own_icon_folder();
    let dir = t.path().join("list");
    let mut icons = flat_icons(t.path());
    let mut h = host_in(&dir);
    let mut dlg = open_dlg(&mut h);
    h.ensure_listed(&mut dlg, &mut icons, &|_| true);
    land_icons(&mut h, &mut dlg, &mut icons);
    let listing = h.pictures.generation;
    let wake = crate::waker();
    assert_eq!(
        icon_sizes(entry(&dlg, "notes.txt")),
        [Some((1, 16, TEXT)), Some((1, 32, TEXT)), Some((1, 48, TEXT))]
    );

    icons.set_scale(2);
    h.follow_scale(&mut dlg, 2, &mut icons, &wake);
    land_icons(&mut h, &mut dlg, &mut icons);
    assert_eq!(
        icon_sizes(entry(&dlg, "notes.txt")),
        [Some((2, 32, TEXT)), Some((2, 64, TEXT)), Some((2, 96, TEXT))]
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
    assert_eq!(h.pictures.generation, listing);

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

#[test]
fn a_text_size_change_fetches_the_list_icons_at_the_grown_column() {
    let (t, _) = own_icon_folder();
    let dir = t.path().join("list");
    let mut icons = flat_icons(t.path());
    let mut h = host_in(&dir);
    let mut dlg = open_dlg(&mut h);
    h.ensure_listed(&mut dlg, &mut icons, &|_| true);
    let wake = crate::waker();
    h.follow_scale(&mut dlg, 1, &mut icons, &wake);
    land_icons(&mut h, &mut dlg, &mut icons);
    let listing = h.pictures.generation;
    let list = |dlg: &FileDlg, name: &str| icon_sizes(entry(dlg, name))[0];
    assert_eq!(list(&dlg, "notes.txt"), Some((1, 16, TEXT)));

    for (u, side, grid) in [(TextUnits::new(14, 11), 20, 41), (TextUnits::new(17, 11), 25, 49)] {
        dlg.set_text(u);
        h.follow_scale(&mut dlg, 1, &mut icons, &wake);
        land_icons(&mut h, &mut dlg, &mut icons);
        assert_eq!(list(&dlg, "notes.txt"), Some((1, side, TEXT)));
        settle_thumbs(&mut h, &mut dlg, &mut icons);
        assert_eq!(list(&dlg, "sub"), Some((1, side, OWN)), "the icon file");
        assert_eq!(icon_sizes(entry(&dlg, "sub"))[1], Some((1, grid, OWN)));
    }
    assert_eq!(h.pictures.generation, listing, "the folder is not listed again");

    h.list(&mut dlg, h.folder.unwrap(), &mut icons, &|_| true);
    assert_eq!(list(&dlg, "notes.txt"), Some((1, 25, TEXT)), "listed at 150%");
    assert_eq!(list(&dlg, "sub"), Some((1, 25, OWN)));

    dlg.set_text(TextUnits::ONE);
    h.follow_scale(&mut dlg, 1, &mut icons, &wake);
    assert_eq!(list(&dlg, "notes.txt"), Some((1, 16, TEXT)));
}

#[test]
fn a_late_listing_lands_with_the_icons_its_thread_read() {
    // The folder icon and icon file are gone by the time the read lands.
    let (t, own) = own_icon_folder();
    let dir = t.path().join("list");
    let mut icons = flat_icons(t.path());
    let mut h = host_in(&dir);
    let mut dlg = open_dlg(&mut h);
    let id = h.folder.unwrap();
    let read = read(
        dir.clone(),
        Extensions::Show,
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
            Extensions::Show,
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
    t.file("late.txt", "");

    h.list(&mut dlg, id, &mut icons, &|_| true);
    assert_eq!(names(&dlg), ["sub", "a.txt"], "the read in flight answers");
    assert!(h.reading.is_none());

    in_flight(&mut h, ReadKey::of(&dlg, id, icons.scale() + 1));
    h.list(&mut dlg, id, &mut icons, &|_| true);
    assert_eq!(names(&dlg), ["sub", "a.txt", "late.txt"], "another scale reads again");
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn a_first_folder_that_does_not_answer_is_told_in_the_list_until_it_does() {
    let t = tmp("silent");
    let mut h = host_in(&t);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = h.icons.dialog(open_fields());
    let id = h.folder.unwrap();
    let (answer, gate) = std::sync::mpsc::channel::<()>();
    let dir = t.clone();
    let hung = Job::spawn(None, move || {
        gate.recv().ok();
        read(dir, Extensions::Show, false, |_: &Item| true, 1, reprisekit::icontheme::LISTING_PX)
    });
    h.reading = Some((ReadKey::of(&dlg, id, icons.scale()), hung));
    dlg.say("the open waited".into());
    let start = std::time::Instant::now();
    h.list(&mut dlg, id, &mut icons, &|_| true);
    assert!(start.elapsed() < LIST_WAIT / 2, "it does not wait a second time");
    assert_eq!((dlg.folder(), dlg.said()), (None, Some("The location is not responding.")));
    answer.send(()).unwrap();
    reprisebus::testbus::until("the folder is listed", || {
        h.take_thumbs(&mut dlg, &mut icons);
        dlg.folder().is_some()
    });
    assert_eq!((dlg.entries().len(), dlg.said()), (2, None));
    std::fs::remove_dir_all(&t).ok();
}

/// Does nothing for its dialog's thumbnails.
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
    fn initial_size(&self, _ctx: &crate::Ctx) -> (i32, i32) {
        CLIENT
    }
    fn event(&mut self, _: crate::WinId, ev: Event, ctx: &mut crate::Ctx) -> crate::Reply {
        match (self.host).drive(&mut self.dlg, &ev, ctx) {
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
        (win == DLG && !self.closed)
            .then_some(crate::fielddrop::FileDrop { dlg: &mut self.dlg, host: &mut self.host })
    }
}

#[test]
fn the_dialogs_caret_blinks_alone_in_file_name_and_in_a_rename_box() {
    let t = tmp("blink");
    let mut ctx = ctx();
    let mut host = host_in(&t);
    let mut dlg = open_dlg(&mut host);
    host.ensure_listed(&mut dlg, &mut ctx.icons, &|_| true);
    let mut app = Program { host, dlg, closed: false };
    let (whole, blink) = crate::check_blink_for_tests(&mut app, DLG, &mut ctx);
    assert!(blink * 50 < whole, "File name: {blink} of {whole} px");

    assert!(app.dlg.resume_rename("a.txt", "b.txt"));
    let (whole, blink) = crate::check_blink_for_tests(&mut app, DLG, &mut ctx);
    assert!(blink * 50 < whole, "a rename box: {blink} of {whole} px");
    std::fs::remove_dir_all(&t).ok();
}

/// Types into the field with the keyboard and sweeps over it, each frame compared with a whole one.
fn typing(app: &mut Program, w: &mut crate::FrameCheck, words: &str, ctx: &mut crate::Ctx) {
    use crate::Frame;
    let field = |app: &Program, ctx: &crate::Ctx| {
        let (cw, ch) = app.dlg.client();
        let px = ctx.forms().fonts.size_px;
        app.dlg.edited_rect(&ctx.text, px, Rect::new(0, 0, cw, ch)).expect("a field")
    };
    let mods = |shift| crate::Mods { shift, ..Default::default() };
    let special = |sym, shift| crate::KeyInput::pressed(sym, None, mods(shift));
    let letter = |c: char| crate::KeyInput::pressed(c as u32, Some(&c.to_string()), mods(false));
    let letters = words.chars().flat_map(|c| [special(keysym::SHIFT_L, false), letter(c)]);
    let ends = [(keysym::LEFT, true), (keysym::HOME, true), (keysym::BACKSPACE, false)];
    for k in letters.chain(ends.map(|(sym, shift)| special(sym, shift))) {
        let was = field(app, ctx);
        let frame = w.event(app, Event::Key(k.clone()), ctx);
        let both = was.join(&field(app, ctx));
        match keysym::is_shift(k.sym) {
            true => assert_eq!(frame, Frame::None),
            false => assert!(
                matches!(&frame, Frame::Parts(areas, _) if areas[..] == [both]),
                "{k:?}: {frame:?} for {both:?}"
            ),
        }
        assert_eq!(w.event(app, Event::KeyUp(k), ctx), Frame::None);
    }
    for c in "swept".chars() {
        w.event(app, Event::Key(letter(c)), ctx);
    }
    let r = field(app, ctx);
    let (x, y) = (r.x + 5, r.y + r.height / 2);
    let press = PointerInput::Press { x, y, button: crate::BTN_LEFT, time: 0, mods: mods(false) };
    w.event(app, Event::Pointer(press), ctx);
    let frame = w.event(app, Event::Pointer(PointerInput::Motion { x: r.right() - 3, y }), ctx);
    assert!(matches!(&frame, Frame::Parts(areas, _) if areas[..] == [r]), "{frame:?} for {r:?}");
    let release = PointerInput::Release { x, y, button: crate::BTN_LEFT, mods: mods(false) };
    w.event(app, Event::Pointer(release), ctx);
}

#[test]
fn typing_in_a_dialog_draws_the_field_as_a_whole_frame_does() {
    use crate::Frame;
    let t = tempfile::tempdir().unwrap();
    std::fs::create_dir(t.path().join("Reports")).unwrap();
    for name in ["Report gj.txt", "Repeat.txt", "Repeat.png"] {
        t.file(name, "");
    }
    let filters = || vec!["Text (*.txt)".into(), "Pictures (*.png)".into()];
    for (look, scale, mode, view_mode) in [
        (Interface::Classic, 1, DlgMode::Open, Mode::List),
        (Interface::Classic, 2, DlgMode::Save, Mode::Icons),
        (Interface::Blue, 1, DlgMode::Save, Mode::Details),
        (Interface::Blue, 2, DlgMode::Folder, Mode::Tiles),
        (Interface::Glass, 1, DlgMode::Folder, Mode::Thumbnails),
        (Interface::Glass, 2, DlgMode::Open, Mode::Details),
    ] {
        let mut ctx = ctx();
        ctx.theme = reprisekit::interfaces::theme_for(look);
        ctx.text = std::rc::Rc::new(TextRenderer::load(&ctx.theme.fonts));
        ctx.size = (800, 560);
        let mut host = host_in(t.path());
        let mut dlg = host.icons.dialog(Fields { mode, filters: filters(), ..open_fields() });
        view(&mut host, &mut dlg, view_mode);
        let mut app = Program { host, dlg, closed: false };
        thumbs_on(&mut app, DLG, &ctx.wake);
        for ev in [Event::Resized, Event::Focus(true)] {
            let _ = crate::App::event(&mut app, DLG, ev, &mut ctx);
        }
        let target = reprisekit::raster::Target::plain(scale);
        let mut w = crate::FrameCheck::new(&mut app, DLG, target, &mut ctx);
        w.event(&mut app, key('R' as u32, false, Some("R")), &mut ctx);
        testbus::until("File name offers the folder's names", || {
            app.host.take_thumbs(&mut app.dlg, &mut ctx.icons);
            app.dlg.completion().0.list.is_open()
        });
        w.event(&mut app, Event::Resized, &mut ctx);
        for sym in [keysym::DOWN, keysym::DOWN, keysym::UP, keysym::ESCAPE] {
            let frame = w.event(&mut app, key(sym, false, None), &mut ctx);
            assert!(matches!(frame, Frame::Parts(..)), "{look:?}: {sym:x}: {frame:?}");
        }
        typing(
            &mut app,
            &mut w,
            "eport/a name far longer than the field that it is typed into, gj",
            &mut ctx,
        );
        if mode == DlgMode::Save {
            let mut last = Frame::None;
            for c in ".png".chars() {
                last = w.event(&mut app, key(c as u32, false, Some(&c.to_string())), &mut ctx);
            }
            assert_eq!(last, Frame::Whole, "another type lists other files");
        }
        assert!(app.dlg.resume_rename("Reports", "Reports"));
        w.event(&mut app, Event::Resized, &mut ctx);
        typing(&mut app, &mut w, "a name for the folder gj", &mut ctx);
    }
}

#[test]
fn the_wheel_moves_a_dialogs_list_and_draws_the_rest_as_a_whole_frame_does() {
    let t = tempfile::tempdir().unwrap();
    for i in 0..300 {
        t.file(format!("Report {i:03} gj.txt"), "");
    }
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for mode in [Mode::Details, Mode::List, Mode::Icons] {
            let mut ctx = ctx();
            ctx.theme = reprisekit::interfaces::theme_for(look);
            ctx.text = std::rc::Rc::new(TextRenderer::load(&ctx.theme.fonts));
            ctx.size = (800, 560);
            let mut host = host_in(t.path());
            let mut dlg = open_dlg(&mut host);
            host.ensure_listed(&mut dlg, &mut ctx.icons, &|_| true);
            view(&mut host, &mut dlg, mode);
            let mut app = Program { host, dlg, closed: false };
            let _ = crate::App::event(&mut app, DLG, Event::Resized, &mut ctx);
            let moved = crate::check_wheel_for_tests(&mut app, DLG, (320, 220), &mut ctx);
            assert!(moved >= 12, "{look:?}, {mode:?}: {moved} turns");
        }
    }
}

#[test]
fn every_programs_file_dialog_shows_thumbnails_without_wiring() {
    let t = pictures_folder();
    let mut icons = flat_icons(t.path());
    let mut host = host_in(&t.path().join("list"));
    let dlg = open_dlg(&mut host);
    let mut app = Program { host, dlg, closed: false };
    thumbs_on(&mut app, crate::MAIN, &crate::waker());
    assert!(app.host.thumbs.is_none(), "a window without a dialog starts nothing");
    thumbs_on(&mut app, DLG, &crate::waker());
    assert!(app.host.thumbs.is_some());
    thumbs_without_cache(&mut app.host);
    thumbs_on(&mut app, DLG, &crate::waker());
    let Program { host, dlg, .. } = &mut app;
    host.ensure_listed(dlg, &mut icons, &|_| true);
    view(host, dlg, Mode::Thumbnails);
    let mut redrawn = Vec::new();
    testbus::until("a window redraws", || {
        redrawn = take_thumbs(&mut app, [crate::MAIN, DLG], &mut icons);
        !redrawn.is_empty()
    });
    assert_eq!(redrawn, [DLG]);
    assert!(entry(&app.dlg, "pic.png").thumb.is_some());
    assert!(take_thumbs(&mut app, [DLG], &mut icons).is_empty(), "nothing new to show");
}

#[test]
fn a_changed_cache_setting_restarts_the_worker_at_the_next_dialog() {
    use repriseconf::ThumbnailCache;
    let off = ThumbnailCache { enabled: false, ..ThumbnailCache::DEFAULT };
    let mut h = Host::default();
    h.follow_cache(off);
    thumbs_without_cache(&mut h);
    h.follow_cache(off);
    assert!(h.thumbs.is_some(), "the same setting keeps the worker");
    h.follow_cache(ThumbnailCache::DEFAULT);
    assert!(h.thumbs.is_none(), "a new setting stops it");
    h.thumbs_on(&crate::waker());
    assert!(h.thumbs.is_some());
    assert_eq!(h.cache, Some(ThumbnailCache::DEFAULT));
}

/// The bounding box of a colour.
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
    dlg.draw(&mut c, &text, &theme.paint(), Rect::new(0, 0, w, h), theme.fonts.size_px);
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
    land_icons(&mut h, &mut dlg, &mut icons);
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
    assert!(found(&drawn(&dlg), PICTURE).is_some(), "Tiles keeps the icon");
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
    assert!(found(&thumbnails, PICTURE).is_none(), "the picture stands for its icon");
    let r = found(&thumbnails, TEXT).expect("an icon filling the frame");
    assert_eq!((r.width, r.height), (94, 94));
}

/// As the program's loop does on each wake.
fn until(h: &mut Host, dlg: &mut FileDlg, icons: &mut IconCache, done: impl Fn(&FileDlg) -> bool) {
    testbus::until("the dialog catches up with the folder", || {
        h.take_thumbs(dlg, icons);
        done(dlg)
    });
}

/// The folder watch's add runs on a listing thread: a watch the kernel holds but the add has not
/// recorded drops its events.
fn until_watched(h: &Host) {
    testbus::until("the folder is watched", || h.watch.as_ref().is_some_and(|w| w.added()));
}

fn has(dlg: &FileDlg, name: &str) -> bool {
    dlg.entries().iter().any(|e| e.name == name)
}

#[test]
fn a_folder_made_or_removed_in_the_folder_shown_lists_without_a_refresh() {
    let t = tempfile::tempdir().unwrap();
    std::fs::create_dir(t.path().join("sub")).unwrap();
    t.file("a.txt", "");
    let mut h = host_in(t.path());
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = open_dlg(&mut h);
    h.thumbs_on(&crate::waker());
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
    until(&mut h, &mut dlg, &mut icons, |d| has(d, "renamed") && !has(d, "made"));
}

#[test]
fn a_file_that_comes_between_the_read_and_the_watch_is_listed() {
    let t = tempfile::tempdir().unwrap();
    let mut h = host_in(t.path());
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = open_dlg(&mut h);
    h.thumbs_on(&crate::waker());
    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
    until_watched(&h);
    h.watch.as_mut().unwrap().clear();
    h.watched = None;
    // Or both changes could carry the time of one clock tick.
    std::fs::File::open(t.path()).and_then(|d| d.set_modified(std::time::UNIX_EPOCH)).unwrap();
    let sizes = shellview::listing_px(dlg.view(), dlg.text());
    let read = read(t.path().into(), Extensions::default(), true, |_| true, 1, sizes);
    t.file("late.txt", "");
    let id = h.folders.id(t.path());
    h.show_read(&mut dlg, id, read, &mut icons);
    assert!(!has(&dlg, "late.txt"));
    until(&mut h, &mut dlg, &mut icons, |d| has(d, "late.txt"));
}

#[test]
fn a_press_before_and_one_after_a_new_listing_are_no_double_click() {
    let t = tempfile::tempdir().unwrap();
    t.file("m.txt", "");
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

    t.file("a.txt", "");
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
    h.thumbs_on(&crate::waker());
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
    h.thumbs_on(&crate::waker());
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
    Event::Key(crate::KeyInput::pressed(sym, utf8, crate::Mods { ctrl, shift, alt: false }))
}

fn send(h: &mut Host, dlg: &mut FileDlg, ev: &Event) -> Step {
    let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
    let theme = Theme::default();
    h.event(dlg, ev, &text, &theme, CLIENT, &theme.metrics)
}

/// The home trash in `t`, no other drive, `settings` in a config of its own. One test holds them at
/// a time.
struct FakeBins(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

fn fake_bins(t: &Path, settings: &str) -> FakeBins {
    static HELD: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let held = lock(&HELD);
    let config = t.file("config.toml", format!("[recycle_bin]\n{settings}"));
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
    testbus::until("the host gets there", || {
        h.take_thumbs(dlg, icons);
        done(h)
    });
}

/// The box's title and text, once it is up.
fn asked(h: &mut Host, dlg: &mut FileDlg, icons: &mut IconCache) -> (String, String) {
    testbus::until("a box", || {
        if h.asking().is_some() {
            return true;
        }
        let woke = h.take_thumbs(dlg, icons);
        let up = h.asking().is_some();
        assert!(woke || !up, "the step that put the box up asks for the window again");
        up
    });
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

fn answer(h: &mut Host, dlg: &mut FileDlg, sym: u32) -> Outcome {
    box_key(h, dlg, press(sym, false, false, None))
}

/// Alt+Y: Yes, whichever button Enter presses.
fn answer_yes(h: &mut Host, dlg: &mut FileDlg) -> Outcome {
    let Event::Key(mut k) = press('y' as u32, false, false, Some("y")) else { unreachable!() };
    k.mods.alt = true;
    box_key(h, dlg, Event::Key(k))
}

fn box_key(h: &mut Host, dlg: &mut FileDlg, ev: Event) -> Outcome {
    let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
    let win = h.ask.win().expect("a box is up");
    h.box_event(dlg, win, &ev, &text, &Theme::default())
}

fn ok_box(text: &str) -> MsgBox {
    MsgBox::ask("Title", text, None)
}

#[test]
fn new_folder_rename_and_delete_work_on_the_folder_shown() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.folder("docs");
    dir.file("a.txt", "");
    let _bins = fake_bins(t.path(), "");
    let mut h = host_in(&dir);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = open_dlg(&mut h);
    h.thumbs_on(&crate::waker());
    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);

    send(&mut h, &mut dlg, &press('N' as u32, true, true, Some("N")));
    assert!(dir.join("New Folder").is_dir(), "Ctrl+Shift+N makes the folder");
    until(&mut h, &mut dlg, &mut icons, |d| {
        d.focused_edit().is_some_and(|e| e.text() == "New Folder")
    });
    for ch in ["P", "a", "p", "e", "r", "s"] {
        send(&mut h, &mut dlg, &press(ch.chars().next().unwrap() as u32, false, false, Some(ch)));
    }
    send(&mut h, &mut dlg, &press(keysym::RETURN, false, false, None));
    assert!(dir.join("Papers").is_dir());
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
    assert!(matches!(answer(&mut h, &mut dlg, keysym::RETURN), Outcome::Closed(Some(0))));
    settle(&mut h, &mut dlg, &mut icons, |h| h.deleting.is_none());
    assert!(!dir.join("Papers").exists());
    assert!(t.path().join("trash/files/Papers").is_dir(), "Yes moves it to the Recycle Bin");
    until(&mut h, &mut dlg, &mut icons, |d| !has(d, "Papers"));

    assert!(dlg.select_named("a.txt"));
    send(&mut h, &mut dlg, &press(keysym::F2, false, false, None));
    send(&mut h, &mut dlg, &press(keysym::END, false, false, None));
    send(&mut h, &mut dlg, &press('/' as u32, false, false, Some("/")));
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
    answer(&mut h, &mut dlg, keysym::RETURN);
    send(&mut h, &mut dlg, &press(keysym::ESCAPE, false, false, None));

    let moved = t.path().join("moved");
    std::fs::rename(&dir, &moved).unwrap();
    send(&mut h, &mut dlg, &press('N' as u32, true, true, Some("N")));
    let gone = std::io::Error::from_raw_os_error(libc::ENOENT);
    let said = ("Open".to_string(), reprisefs::dialogops::no_new_folder_text(&gone));
    assert_eq!(asked(&mut h, &mut dlg, &mut icons), said);
}

#[test]
fn a_readers_caret_lands_in_the_name_field() {
    let t = tempfile::tempdir().unwrap();
    let mut h = host_in(t.path());
    let mut dlg = h.open(t.path(), open_fields(), TextUnits::ONE);
    let edit = |edit| {
        let mods = crate::Mods::default();
        Event::Key(crate::KeyInput { sym: 0, utf8: None, mods, edit: Some(edit) })
    };
    send(&mut h, &mut dlg, &edit(EditKey::Insert("abcd".into())));
    send(&mut h, &mut dlg, &edit(EditKey::Select { anchor: 1, caret: 3 }));
    assert_eq!(dlg.focused_edit().map(|e| e.selection()), Some(1..3));
}

#[test]
fn with_extensions_hidden_the_list_leaves_them_off_and_a_rename_and_a_pick_keep_them() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.folder("docs");
    for name in ["a.pdf", "a.txt", "b.txt"] {
        dir.file(name, name);
    }
    let _config = fake_bins(t.path(), "[folders]\nhide_extensions = true\n");
    let mut h = host_in(&dir);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = h.open(&dir, open_fields(), TextUnits::ONE);
    h.thumbs_on(&crate::waker());
    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
    let labels =
        |d: &FileDlg| d.entries().iter().map(|e| e.label().to_string()).collect::<Vec<_>>();
    assert_eq!(labels(&dlg), ["a", "a", "b"]);

    let rename = |h: &mut Host, dlg: &mut FileDlg, from: &str, to: &str| {
        assert!(dlg.select_named(from));
        dlg.resume_rename(from, to);
        send(h, dlg, &press(keysym::RETURN, false, false, None));
    };
    rename(&mut h, &mut dlg, "a.txt", "b.txt");
    let (_, text) = asked(&mut h, &mut dlg, &mut icons);
    assert!(text.contains("a.txt"), "the name is taken: {text}");
    assert_eq!(dlg.focused_edit().map(|e| e.text()), Some("b"), "it comes back as typed");
    answer(&mut h, &mut dlg, keysym::RETURN);
    send(&mut h, &mut dlg, &press('c' as u32, false, false, Some("c")));
    send(&mut h, &mut dlg, &press(keysym::RETURN, false, false, None));
    assert_eq!(std::fs::read_to_string(dir.join("c.txt")).unwrap(), "a.txt");
    until(&mut h, &mut dlg, &mut icons, |d| labels(d) == ["a", "b", "c"]);
    assert_eq!(dlg.file_name(), "c.txt", "File name holds the true name");
}

#[test]
fn open_takes_a_name_as_the_list_shows_it_when_one_file_alone_shows_it() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.folder("docs");
    for name in ["a.pdf", "a.txt", "b.txt", "c", "c.txt"] {
        dir.file(name, "");
    }
    let _config = fake_bins(t.path(), "[folders]\nhide_extensions = true\n");
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let listed = |mode| {
        let mut h = Host::default();
        let mut dlg = h.open(&dir, Fields { mode, ..open_fields() }, TextUnits::ONE);
        h.ensure_listed(&mut dlg, &mut icons, &|i: &Item| i.name != "c");
        (h, dlg)
    };
    let [(mut open, opens), (mut save, saves)] = [DlgMode::Open, DlgMode::Save].map(listed);
    let led = |name: &str, there| Ok((Resolved::File(dir.join(name)), Some(there)));
    assert_eq!(open.resolve_accepted(&opens, "b"), led("b.txt", true));
    assert_eq!(open.resolve_accepted(&opens, "a"), led("a", false), "two show it");
    assert_eq!(open.resolve_accepted(&opens, "c"), led("c", true), "its own name goes first");
    assert_eq!(save.resolve_accepted(&saves, "b"), led("b", false));

    open.folder = Some(open.folders.id(Path::new(reprisefs::places::RECENT)));
    open.alias("b.txt".into(), dir.join("b.txt").into_os_string());
    assert_eq!(open.resolve_accepted(&opens, "b"), led("b.txt", true), "in Recent Items");
}

#[test]
fn a_rename_that_changes_the_type_asks_first() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.folder("docs");
    dir.file("a.txt", "");
    let mut h = host_in(&dir);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = open_dlg(&mut h);
    h.thumbs_on(&crate::waker());
    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
    for yes in [false, true] {
        assert!(dlg.resume_rename("a.txt", "a.pdf"));
        send(&mut h, &mut dlg, &press(keysym::RETURN, false, false, None));
        let (_, text) = asked(&mut h, &mut dlg, &mut icons);
        assert_eq!(text, reprisefs::names::new_ending_text("a.pdf", ".txt"));
        assert!(
            dir.join("a.txt").exists() && dlg.focused_edit().is_none_or(|e| e.text().is_empty())
        );
        match yes {
            true => answer_yes(&mut h, &mut dlg),
            false => answer(&mut h, &mut dlg, keysym::RETURN),
        };
        assert_eq!(dir.join("a.pdf").exists(), yes, "Enter is No");
        let typed = dlg.focused_edit().map(|e| e.text().to_string());
        assert_eq!(typed.as_deref() == Some("a.pdf"), !yes, "No opens the box again");
    }
}

#[test]
fn delete_takes_the_entry_whose_press_ended_a_rename() {
    let key = || press(keysym::DELETE, false, false, None);
    let menu_row = |typed| press('d' as u32, false, false, Some(typed));
    // "0.txt" sorts first, so b.txt moves down.
    for (button, to, delete, left) in [
        (crate::BTN_LEFT, "0.txt", key(), ["0.txt", "c.txt"]),
        (crate::BTN_RIGHT, "0.txt", menu_row("d"), ["0.txt", "c.txt"]),
        (crate::BTN_RIGHT, "0.txt", menu_row("в"), ["0.txt", "c.txt"]),
        (crate::BTN_LEFT, "a.txt", key(), ["a.txt", "c.txt"]),
    ] {
        let t = tempfile::tempdir().unwrap();
        let dir = t.folder("docs");
        for name in ["a.txt", "b.txt", "c.txt"] {
            dir.file(name, name);
        }
        let _bins = fake_bins(t.path(), "confirm = false\n");
        let mut h = host_in(&dir);
        let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
        let mut dlg = open_dlg(&mut h);
        h.thumbs_on(&crate::waker());
        h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
        assert!(dlg.resume_rename("a.txt", to));
        let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
        let r = Rect::new(0, 0, CLIENT.0, CLIENT.1);
        let b = Hit::Shell(reprisekit::controls::shellview::Hit::Entry(1));
        let (x, y) = (0..r.width * r.height)
            .map(|i| (i % r.width, i / r.width))
            .find(|&(x, y)| dlg.hit(&text, 11, r, x, y) == Some(b))
            .expect("b.txt is on screen");
        let mods = crate::Mods::default();
        let ev = Event::Pointer(PointerInput::Press { x, y, button, time: 0, mods });
        send(&mut h, &mut dlg, &ev);
        until(&mut h, &mut dlg, &mut icons, |d| has(d, to));
        send(&mut h, &mut dlg, &delete);
        settle(&mut h, &mut dlg, &mut icons, |h| h.deleting.is_none());
        let mut names: Vec<_> =
            std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        names.sort();
        assert_eq!(names, left, "{button:#x} {to}");
    }
}

#[test]
fn delete_of_a_folder_says_whose_files_it_holds_and_that_the_settings_cannot_be_read() {
    let t = tempfile::tempdir().unwrap();
    let mut h = host_in(t.path());
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = open_dlg(&mut h);
    let others =
        reprisefs::owners::Others { people: vec!["Anna".into()], files: 3, ..Default::default() };
    let mut mode = bincap::delete_mode(others.ask(), &[(bincap::Fate::Recycle, None)], false);
    mode.unread = Some("The settings cannot be read.".into());
    h.deleted(Deleting::Mode {
        paths: vec![t.path().join("docs")],
        name: "docs".into(),
        mode,
        others,
        is_dir: true,
    });
    let text = asked(&mut h, &mut dlg, &mut icons).1;
    assert!(
        text.starts_with(
            "The settings cannot be read. 3 files in this folder belong to Anna. Are you sure"
        ),
        "{text}"
    );
}

#[test]
fn shift_delete_asks_then_deletes_for_good_and_a_failure_says_why() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.folder("docs");
    dir.file("a.txt", "a");
    dir.file("b.txt", "b");
    let _bins = fake_bins(t.path(), "");
    let mut h = host_in(&dir);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = open_dlg(&mut h);
    h.thumbs_on(&crate::waker());
    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
    let shift_delete = press(keysym::DELETE, false, true, None);
    focus_list(&mut h, &mut dlg);

    h.delete(vec!["/proc".into()], "proc".into(), true);
    let (_, text) = asked(&mut h, &mut dlg, &mut icons);
    assert_eq!(text, "Cannot delete 'proc': /proc is the root of a mounted drive.");
    answer(&mut h, &mut dlg, keysym::ESCAPE);

    assert!(dlg.select_named("a.txt"));
    send(&mut h, &mut dlg, &shift_delete);
    assert_eq!(
        asked(&mut h, &mut dlg, &mut icons),
        (
            "Confirm File Delete".to_string(),
            "Are you sure you want to permanently delete 'a.txt'?".to_string()
        )
    );
    assert_eq!(answer(&mut h, &mut dlg, keysym::ESCAPE), Outcome::Closed(None));
    assert!(h.asking().is_none());
    assert!(dir.join("a.txt").is_file(), "No keeps it");

    send(&mut h, &mut dlg, &shift_delete);
    asked(&mut h, &mut dlg, &mut icons);
    assert_eq!(answer(&mut h, &mut dlg, keysym::RETURN), Outcome::Closed(Some(1)));
    assert!(dir.join("a.txt").is_file(), "Enter presses No and keeps it");

    send(&mut h, &mut dlg, &shift_delete);
    asked(&mut h, &mut dlg, &mut icons);
    answer_yes(&mut h, &mut dlg);
    settle(&mut h, &mut dlg, &mut icons, |h| h.deleting.is_none());
    assert!(!dir.join("a.txt").exists());
    assert!(!t.path().join("trash/files/a.txt").exists(), "Yes deletes it for good");

    assert!(dlg.select_named("b.txt"));
    send(&mut h, &mut dlg, &shift_delete);
    asked(&mut h, &mut dlg, &mut icons);
    std::fs::rename(t.file("new", "newer"), dir.join("b.txt")).unwrap();
    answer_yes(&mut h, &mut dlg);
    let (title, text) = asked(&mut h, &mut dlg, &mut icons);
    assert_eq!(title, "Error Deleting File or Folder");
    assert!(text.starts_with("Cannot delete 'b.txt': it was changed or replaced"), "{text}");
    assert_eq!(std::fs::read_to_string(dir.join("b.txt")).unwrap(), "newer");
}

#[test]
fn delete_asks_before_deleting_for_good_what_the_recycle_bin_cannot_take() {
    let t = tempfile::tempdir().unwrap();
    t.file("big.iso", "big");
    t.file("now.txt", "now");
    let _bins = fake_bins(t.path(), "confirm = false\nmax_percent = 0\n");
    let mut h = host_in(t.path());
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = open_dlg(&mut h);
    h.thumbs_on(&crate::waker());
    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
    let delete = press(keysym::DELETE, false, false, None);
    focus_list(&mut h, &mut dlg);

    assert!(dlg.select_named("big.iso"));
    send(&mut h, &mut dlg, &delete);
    assert_eq!(
        asked(&mut h, &mut dlg, &mut icons).1,
        "'big.iso' is too big for the Recycle Bin. Do you want to delete it permanently?"
    );
    answer(&mut h, &mut dlg, keysym::ESCAPE);
    assert!(t.path().join("big.iso").is_file(), "Escape keeps it");
    send(&mut h, &mut dlg, &delete);
    asked(&mut h, &mut dlg, &mut icons);
    answer(&mut h, &mut dlg, keysym::RETURN);
    settle(&mut h, &mut dlg, &mut icons, |h| h.deleting.is_none());
    assert!(t.path().join("big.iso").is_file(), "Enter presses No and keeps it");
    send(&mut h, &mut dlg, &delete);
    asked(&mut h, &mut dlg, &mut icons);
    answer_yes(&mut h, &mut dlg);
    settle(&mut h, &mut dlg, &mut icons, |h| h.deleting.is_none());
    assert!(!t.path().join("big.iso").exists());
    assert!(!t.path().join("trash/files/big.iso").exists());

    t.file("config.toml", "[recycle_bin]\nremove_immediately = true\n");
    assert!(dlg.select_named("now.txt"));
    send(&mut h, &mut dlg, &delete);
    assert_eq!(
        asked(&mut h, &mut dlg, &mut icons).1,
        "Are you sure you want to permanently delete 'now.txt'?",
        "a bin set to delete at once asks to delete for good"
    );
}

fn ctx() -> crate::Ctx {
    crate::Ctx::new(
        Theme::default(),
        std::rc::Rc::new(TextRenderer::load(&reprisekit::theme::FontConfig::default())),
        IconCache::new(IconTheme::load("test", &[])),
        crate::waker(),
    )
    .with_size(CLIENT)
}

/// "First" is up.
fn two_boxes(t: &Path) -> Program {
    let mut host = host_in(t);
    let dlg = open_dlg(&mut host);
    host.tell("First", "first".into());
    host.tell("Second", "second".into());
    Program { host, dlg, closed: false }
}

#[test]
fn the_box_after_another_takes_the_other_window_over_the_dialog_and_gets_its_events_draw_and_tree()
{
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
    assert_eq!(filebox::owner(&shown, DLG), None, "the dialog is the program's");
    assert_eq!(
        filebox::event(&mut app, DLG, first.id, &key(keysym::RETURN), &ctx),
        Outcome::Closed(Some(0))
    );

    let second = filebox::follow(&mut app, DLG, &mut ctx).0.expect("the next box");
    assert_eq!(second.title, "Second");
    assert_ne!(second.id, first.id);
    let shown = Some((DLG, second.clone()));
    assert_eq!(
        filebox::owner(&shown, second.id),
        Some(DLG),
        "the box names the dialog's window as its parent and its host takes the box"
    );
    let mut c = Canvas::new(second.size.0 as u32, second.size.1 as u32);
    crate::Host::draw_file_box(&mut app, DLG, &mut c, &ctx);
    assert!(c.pixels.iter().any(|&p| p != c.pixels[0]));
    let mut tree = reprisekit::access::Tree::window(&second.title, second.size);
    crate::Host::access_file_box(&mut app, DLG, &mut tree, &ctx);
    assert!((tree.nodes()).any(|(_, n)| n.label().or(n.value()) == Some("second")));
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
    assert_eq!(crate::filebox::follow(&mut app, DLG, &mut ctx).0, None);
    app.dlg = app.host.open(t.path(), open_fields(), ctx.theme.text);
    app.closed = false;
    assert!(app.host.asking().is_none());
    assert_eq!(crate::filebox::follow(&mut app, DLG, &mut ctx).0, None);
}

#[test]
fn f5_and_ctrl_r_read_the_folder_again_and_a_right_press_opens_the_list_menu() {
    let t = tempfile::tempdir().unwrap();
    t.file("a.txt", "");
    let mut h = host_in(t.path());
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = open_dlg(&mut h);
    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
    t.file("b.txt", "");
    for key in [press(keysym::F5, false, false, None), press('r' as u32, true, false, Some("r"))] {
        send(&mut h, &mut dlg, &key);
        assert!(h.reading.is_some(), "{key:?} reads the folder again");
        settle(&mut h, &mut dlg, &mut icons, |h| h.reading.is_none());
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
    let popped = reprisekit::controls::filedlg::Popped { dlg: &mut dlg };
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
    owner.wait_first(std::time::Duration::from_secs(60));
    let mut h = host_in(&t);
    h.share_pins(owner.share());
    let mut dlg = h.open(&t, open_fields(), TextUnits::ONE);
    let built_in = places().len();
    assert_eq!(dlg.places().get(built_in).map(|p| p.label.as_str()), Some("sub"));
    h.outcome(&mut dlg, reprisekit::controls::filedlg::Event::UnpinPlace(built_in));
    testbus::until("the owner's thread writes it", || !owner.busy());
    assert!(!reprisefs::pins::load(&file).has(&work));
}

/// A dialog on `t` with a name typed, whose last tile pins a folder of a share that is not
/// connected.
fn pinned_share(t: &Path) -> Program {
    let file = t.join("gtk-3.0/bookmarks");
    let pin = reprisefs::pins::Target::Uri("smb://nas/public/Letters".into());
    reprisefs::pins::edit_at(&file, |b| b.pin(&pin)).unwrap();
    let mut host = host_in(t);
    host.pins_at = Some(file);
    let mut dlg = host.open(t, open_fields(), TextUnits::ONE);
    let mut icons = IconCache::new(IconTheme::load("test", &[]));
    host.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
    until(&mut host, &mut dlg, &mut icons, |d| d.folder().is_some());
    dlg.set_file_name("Letter to Mum");
    Program { host, dlg, closed: false }
}

/// Clicks the last tile; the steps sent are the connection's.
fn click_share(app: &mut Program) -> std::sync::mpsc::Sender<reprisefs::netshare::mount::Step> {
    let i = app.dlg.places().len() - 1;
    assert!(app.dlg.places()[i].enabled);
    let r = Rect::new(0, 0, CLIENT.0, CLIENT.1);
    let out = app.dlg.click(r, Some(Hit::Places(i)), Mods::default());
    assert!(matches!(app.host.outcome(&mut app.dlg, out), Step::Redraw));
    let (tx, steps) = std::sync::mpsc::channel();
    app.host.connection.as_mut().expect("it connects").steps = steps;
    tx
}

#[test]
fn a_click_on_a_pinned_share_connects_it_asks_for_the_password_and_opens_the_folder() {
    use reprisefs::netshare::mount;
    let t = tempfile::tempdir().unwrap();
    let share = t.folder("gvfs/smb-share:server=nas,share=public/Letters");
    share.file("mum.txt", "");
    let mut ctx = ctx();
    let mut app = pinned_share(t.path());
    let was = app.dlg.folder();
    let steps = click_share(&mut app);
    let waits = filebox::follow(&mut app, DLG, &mut ctx).0.expect("a box says that it connects");
    assert_eq!(waits.title, "Connect to nas");
    assert_eq!(app.host.asking().unwrap().fields.text, "Connecting to nas...");
    assert_eq!(app.dlg.folder(), was);

    let login = mount::Login {
        message: "Password required for share public on nas".into(),
        user: "alice".into(),
        asks_user: true,
        domain: None,
        retry: false,
        remember: nc::Remember::Offered,
    };
    steps.send(mount::Step::Login(login)).unwrap();
    let asks = filebox::follow(&mut app, DLG, &mut ctx).0.expect("the password box");
    assert_eq!((asks.id, asks.title.as_str(), asks.modal), (LOGIN_BOX, "Connect to nas", true));
    let shown = Some((DLG, asks));
    assert!(filebox::takes_password(&mut app, &shown, LOGIN_BOX));
    let typed = |app: &mut Program, ev: &Event| {
        let host = filebox::login(app, &shown, LOGIN_BOX).expect("the password box is up");
        host.login_event(ev, &ctx)
    };
    let x = key(u32::from(b'x'), false, Some("x"));
    let ready = |app: &mut Program| {
        let form = app.host.login_form().unwrap();
        form.consent_focused(std::time::Instant::now() - form::CONSENT_ARM);
    };
    typed(&mut app, &x);
    ready(&mut app);
    typed(&mut app, &key(u32::from(b'y'), false, Some("y")));
    typed(&mut app, &key(keysym::RETURN, false, None));
    let form = app.host.login_form().expect("nothing goes out after a key typed too early");
    assert_eq!(form.edit_text(nc::PASSWORD), "");
    assert_eq!(form.label(nc::STATUS), Some("Keys came too early, so the field was cleared."));
    typed(&mut app, &x);
    typed(&mut app, &key(keysym::RETURN, false, None));
    assert!(!filebox::takes_password(&mut app, &shown, LOGIN_BOX), "the password is on its way");
    let again = filebox::follow(&mut app, DLG, &mut ctx).0.expect("the box that waits");
    assert_eq!(again.id, waits.id);

    steps.send(mount::Step::Done(Ok(Some(share.clone())))).unwrap();
    assert_eq!(filebox::follow(&mut app, DLG, &mut ctx).0, None);
    until(&mut app.host, &mut app.dlg, &mut ctx.icons, |d| has(d, "mum.txt"));
    assert_eq!(app.dlg.file_name(), "Letter to Mum");
}

#[test]
fn a_share_that_refuses_or_is_cancelled_leaves_the_dialog_where_it_was() {
    use reprisefs::netshare::{Problem, mount};
    let t = tempfile::tempdir().unwrap();
    let mut ctx = ctx();
    let mut app = pinned_share(t.path());
    let was = (app.dlg.folder(), app.dlg.entries().len());
    let steps = click_share(&mut app);
    let choices = vec!["Yes".into(), "Cancel".into()];
    let question = mount::Question { message: "Is this key right?".into(), choices };
    steps.send(mount::Step::Question(question)).unwrap();
    let asks = filebox::follow(&mut app, DLG, &mut ctx).0.expect("the server's question");
    let early = filebox::event(&mut app, DLG, asks.id, &key(keysym::RETURN, false, None), &ctx);
    assert!(matches!(early, Outcome::None), "a key meant for the dialog");
    steps.send(mount::Step::Done(Err(mount::Failed::Error(Problem::Refused)))).unwrap();
    let why = filebox::follow(&mut app, DLG, &mut ctx).0.expect("a box says why");
    assert_eq!(app.host.asking().unwrap().fields.text, "'nas' refused the connection.");
    filebox::event(&mut app, DLG, why.id, &key(keysym::RETURN, false, None), &ctx);
    assert_eq!(filebox::follow(&mut app, DLG, &mut ctx).0, None);

    let steps = click_share(&mut app);
    let waits = filebox::follow(&mut app, DLG, &mut ctx).0.expect("a box says that it connects");
    filebox::event(&mut app, DLG, waits.id, &key(keysym::ESCAPE, false, None), &ctx);
    assert!(steps.send(mount::Step::Done(Ok(Some(t.path().into())))).is_err(), "nobody waits");
    assert_eq!(filebox::follow(&mut app, DLG, &mut ctx).0, None);
    assert!(app.host.reading.is_none());
    assert_eq!((app.dlg.folder(), app.dlg.entries().len()), was);
    assert_eq!(app.dlg.file_name(), "Letter to Mum");
}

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
    let way: Vec<(&str, usize)> =
        (chain.iter().rev().take(2)).map(|l| (l.label.as_str(), l.depth)).collect();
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
    let tiles: Vec<(&str, bool, bool)> =
        (dlg.places().iter()).map(|p| (p.label.as_str(), p.enabled, p.pinned)).collect();
    assert_eq!(tiles.len(), built_in + 2);
    assert_eq!(tiles[built_in..], [("sub", true, true), ("gone", false, true)]);
    assert_eq!(h.place(built_in), Some(h.folders.id(&work)));
    assert_eq!(h.place(built_in + 1), None, "a missing folder does not open");

    let read = || reprisefs::pins::load(&file);
    let written = |h: &Host| {
        testbus::until("the pins thread writes the edit", || {
            !h.pins.as_ref().is_some_and(|p| p.busy())
        });
    };
    h.outcome(&mut dlg, E::ShiftPlace { tile: built_in, up: false });
    written(&h);
    let order: Vec<PathBuf> = read().folders().map(|(p, _)| p.to_path_buf()).collect();
    assert_eq!(order, [gone.clone(), work.clone()]);
    h.outcome(&mut dlg, E::UnpinPlace(built_in + 1));
    written(&h);
    assert!(!read().has(&gone), "the tile read before the move still names its folder");
    h.outcome(&mut dlg, E::PinEntry { name: "a.txt".into(), pin: true });
    written(&h);
    assert!(read().has(&t.join("a.txt")));

    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    h.outcome(&mut dlg, E::PinEntry { name: "sub".into(), pin: true });
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    testbus::until("a box about the pin", || {
        h.take_thumbs(&mut dlg, &mut icons);
        h.asking().is_some()
    });
    let text = &h.asking().unwrap().fields.text;
    assert!(text.starts_with("Cannot save the pinned folders: "), "{text}");
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn accept_on_a_typed_folder_lists_it_and_empties_the_name() {
    let t = tmp("accept-folder");
    t.file("sub/inner.txt", "");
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
    assert_eq!(dlg.file_name(), "");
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
    assert_eq!(msg.title, open_fields().title);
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
    assert_eq!(msg.fields.text, reprisefs::dialogops::not_found_text(&t.join("g")));
    let mut h = host_in(&t);
    let mut save = h.icons.dialog(Fields { mode: DlgMode::Save, ..open_fields() });
    h.ensure_listed(&mut save, &mut icons, &keep);
    assert_eq!(h.accept(&mut save, "g", &mut icons, &keep), Driven::Picked(t.join("g")));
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
    assert_eq!(msg.fields.text, "The file name is too long. Type a shorter name.");
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn a_folder_that_cannot_be_read_says_why_and_leaves_the_one_shown() {
    let t = tmp("unreadable");
    let shut = t.folder("shut");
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
    assert_eq!(msg.fields.text, reprisefs::dialogops::unreadable_text(&shut, &denied));
    assert_eq!(dlg.folder(), Some(id));
    assert!(has(&dlg, "a.txt"));
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn a_dialog_opened_in_a_folder_that_cannot_be_read_says_so_once_and_lists_it_empty() {
    let t = tempfile::tempdir().unwrap();
    let shut = t.folder("shut");
    shut.file("a.txt", "");
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut h = host_in(&shut);
    let mut dlg = h.icons.dialog(open_fields());
    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
    h.ensure_listed(&mut dlg, &mut icons, &|_: &Item| true);
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(h.ask.len(), 1);
    assert_eq!(dlg.folder(), Some(h.folders.id(&shut)));
    assert!(dlg.entries().is_empty());
}

#[test]
fn open_hands_a_file_it_may_not_look_at_to_the_program() {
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
fn accept_in_folder_mode_picks_a_folder_and_says_why_it_takes_no_other_name() {
    let t = tmp("accept-folder-mode");
    std::fs::create_dir_all(t.join("sub")).unwrap();
    t.file("a.txt", "");
    let mut h = host_in(&t);
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut dlg = h.icons.dialog(Fields { mode: DlgMode::Folder, ..open_fields() });
    let keep = type_keep(&dlg);
    assert_eq!(h.accept(&mut dlg, "sub", &mut icons, &keep), Driven::Picked(t.join("sub")));
    for (name, why) in [
        ("a.txt", "is not a folder. Type the name of a folder."),
        ("sbu", "was not found. Check the file name and try again."),
    ] {
        assert_eq!(
            h.accept(&mut dlg, name, &mut icons, &keep),
            Driven::Reply(Box::new(crate::Reply::redraw()))
        );
        let text = h.asking().map(|m| m.fields.text.clone());
        assert_eq!(text, Some(format!("{} {why}", t.join(name).display())));
        h.ask.drain();
    }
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
    until(&mut h, &mut dlg, &mut icons, |d| entry(d, "sub").thumb.is_some());
    let e = entry(&dlg, "sub");
    let thumb = e.thumb.as_ref().unwrap();
    let inner = shellview::THUMB_INNER;
    assert_eq!((thumb.width, thumb.height), (inner, inner), "the folder fills the square");
    assert!(e.detail.iter().all(|l| !l.contains(" x ")), "no picture size");
    let c = drawn(&dlg);
    let cover = found(&c, COVER).expect("the folder's picture is drawn");
    assert_eq!((cover.width, cover.height), (50, 20), "the picture at its own size");
    let frame = shellview::THUMB_FRAME;
    let (cx, cy) = (cover.x + cover.width / 2, cover.y + cover.height / 2);
    let (x0, y0) = (cx - frame / 2, cy - frame / 2);
    let hash = reprisekit::pins::fnv_in(&c, Rect::new(x0, y0, frame, frame));
    reprisekit::check_pins!("folder_picture_cell", &[("scale 1".into(), hash)]);
}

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
    testbus::until("the read answers", || {
        assert!(!h.land_chevron(&mut dlg), "no chevron is open on the folder");
        h.chevron.is_none()
    });

    let (gate, held) = std::sync::mpsc::channel::<()>();
    h.chevron = Some((
        id,
        Job::spawn(None, move || {
            held.recv().ok();
            Vec::new()
        }),
    ));
    let started = std::time::Instant::now();
    assert!(!h.land_chevron(&mut dlg) && h.chevron.is_some(), "still reading");
    drop(dlg);
    drop(h);
    assert!(started.elapsed() < testbus::CEILING / 2);
    gate.send(()).ok();
    let _ = std::fs::remove_dir_all(&t);
}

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
    assert!(matches!(h.outcome(&mut dlg, E::GoTo("nowhere/x".into())), Step::Redraw));
    assert!(h.asking().is_some());
    let _ = std::fs::remove_dir_all(&t);
}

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
    let end = std::time::Instant::now() + reprisebus::testbus::CEILING;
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
        let mut dlg = h.open(&at("docs"), Fields { mode, ..open_fields() }, TextUnits::ONE);
        let id = h.folder.expect("a folder");
        h.list(&mut dlg, id, &mut icons, &|_: &Item| true);
        dlg.set_file_name("typed.txt");
        let mut drop = |h: &mut Host, dlg: &mut FileDlg, paths: &[PathBuf]| {
            h.go_to_dropped(paths);
            settle(h, dlg, &mut icons, |h| h.went.is_none() && h.reading.is_none());
            let shown = dlg.folder().and_then(|id| h.folders.path(id)).expect("a folder");
            let shown = shown.strip_prefix(t.path()).expect("below").to_path_buf();
            (shown, dlg.file_name().to_string())
        };
        let said = |dir: &str, name: &str| (PathBuf::from(dir), name.to_string());
        assert_eq!(drop(&mut h, &mut dlg, &[at("docs/here.txt")]), said("docs", "here.txt"));
        let two = [at("other/one.txt"), at("other/two.txt")];
        assert_eq!(drop(&mut h, &mut dlg, &two), said("other", "one.txt"));
        assert_eq!(drop(&mut h, &mut dlg, &[at("docs")]), said("docs", "one.txt"));
        assert!(h.asking().is_none(), "the drop accepts nothing");
        assert_eq!(std::fs::read_to_string(at("other/one.txt")).unwrap(), "mine");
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
        assert_eq!(asked(&mut h, &mut dlg, &mut icons), ("Open".to_string(), said));
        assert_eq!((dlg.folder(), dlg.file_name()), (Some(id), "typed.txt"));
    }
}

#[test]
fn a_drop_on_the_list_is_forgotten_once_another_folder_or_dialog_opens() {
    let t = tempfile::tempdir().unwrap();
    for dir in ["docs", "other"] {
        std::fs::create_dir(t.path().join(dir)).unwrap();
    }
    let file = t.file("docs/a.txt", "a");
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
    assert!(h.dropped_names.is_none());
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
    dlg.restore(Remembered { mode: Mode::List, ..Remembered::default() });
    h.remember(&dlg);
    let dlg = h.open(t.path(), open_fields(), TextUnits::ONE);
    assert_eq!(dlg.view(), Mode::List, "the kept view wins");
}

#[test]
fn a_glass_dialog_opened_before_a_look_is_published_opens_in_details() {
    // As the portal opens one. It takes the shell's layout too.
    let t = tmp("glass-details");
    let mut h = host_in(&t);
    let glass = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Glass);
    h.set_forms(glass);
    let dlg = h.open(&t, open_fields(), TextUnits::ONE);
    assert!(dlg.has_chrome());
    assert_eq!(dlg.view(), Mode::Details);
    let _ = std::fs::remove_dir_all(&t);
}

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
            h.handle(dlg, out, icons, type_keep);
        }
    }
}

#[test]
fn enter_in_the_search_lists_what_the_search_tool_finds_below_the_folder() {
    let t = tmp("deep-search");
    let found = t.file("gvfs/smb-share:server=nas,share=public/Letters/plan.txt", "");
    let asked = Arc::new(std::sync::Mutex::new(None));
    let (seen, paths) = (asked.clone(), vec![found.clone()]);
    let run: Runner = Arc::new(move |q: &Query, _: &AtomicBool| {
        *seen.lock().unwrap() = Some((q.root.clone(), q.text.clone()));
        Ok(reprisefs::search::Found { paths: paths.clone(), cut: true })
    });
    let (mut h, mut dlg, mut icons, text, forms, metrics) = glass_search(&t, run);
    enter_search(&mut h, &mut dlg, &mut icons, &text, &forms, &metrics, "plan");
    until(&mut h, &mut dlg, &mut icons, |d| has(d, "plan.txt"));
    assert_eq!(*asked.lock().unwrap(), Some((t.clone(), "plan".to_string())));
    let e = dlg.entries().iter().find(|e| e.name == "plan.txt").unwrap();
    assert_eq!(e.folder, "public on nas/Letters");
    assert_eq!(h.resolve(&dlg.pick_name(e)), Ok(Resolved::File(found)));
    assert_eq!(dlg.entries().len(), 1, "the folder's own entries give way");
    let mut tree = reprisekit::access::Tree::window("", CLIENT);
    let r = Rect::new(0, 0, CLIENT.0, CLIENT.1);
    dlg.access(&mut tree, r, &text, forms.fonts.size_px);
    let cut = "The search stopped early: 1 match shown";
    assert!(tree.find(reprisekit::access::accesskit::Role::Button, cut).is_some());
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn the_search_reads_its_terms_and_says_when_no_tool_can_run_it() {
    let t = tmp("term-search");
    t.file("beach.txt", "");
    let asked = Arc::new(std::sync::Mutex::new(None));
    let seen = asked.clone();
    let run: Runner = Arc::new(move |q: &Query, _: &AtomicBool| {
        let kinds = q.filter.kind.as_ref().map(|kind| kind.kinds.clone());
        *seen.lock().unwrap() = Some((q.text.clone(), kinds));
        Err(Unsearchable::NoTool)
    });
    let (mut h, mut dlg, mut icons, text, forms, metrics) = glass_search(&t, run);
    enter_search(&mut h, &mut dlg, &mut icons, &text, &forms, &metrics, "kind:picture beach");
    assert!(has(&dlg, "beach.txt") && !has(&dlg, "a.txt"), "typing narrows by the name alone");
    until(&mut h, &mut dlg, &mut icons, |d| d.said().is_some());
    assert_eq!(dlg.said(), Some(Unsearchable::NoTool.says().as_str()));
    let kinds = vec![reprisefs::search::terms::Kind::Picture];
    assert_eq!(*asked.lock().unwrap(), Some(("beach".to_string(), Some(kinds))));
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
        Ok(vec![found.clone()].into())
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
    until(&mut h, &mut dlg, &mut icons, |d| has(d, "z.txt") && !has(d, "m.txt"));
    let accepts = |s: Step| matches!(s, Step::Out(reprisekit::controls::filedlg::Event::Accept(_)));
    let step = h.event(&mut dlg, &click, &text, &forms, CLIENT, &metrics);
    assert!(!accepts(step), "the first press was on m.txt");
    assert_eq!(picked(&dlg).as_deref(), Some("z.txt"));
    let step = h.event(&mut dlg, &click, &text, &forms, CLIENT, &metrics);
    assert!(accepts(step));
}

#[test]
fn closing_the_dialog_stops_the_search_under_way() {
    let t = tmp("deep-search-close");
    let stopped = Arc::new(AtomicBool::new(false));
    let (started, seen) = (Arc::new(AtomicBool::new(false)), stopped.clone());
    let begun = started.clone();
    let run: Runner = Arc::new(move |_: &Query, cancel: &AtomicBool| {
        begun.store(true, Ordering::Relaxed);
        let deadline = std::time::Instant::now() + reprisebus::testbus::CEILING;
        while !cancel.load(Ordering::Relaxed) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        seen.store(cancel.load(Ordering::Relaxed), Ordering::Relaxed);
        Err(Unsearchable::NoTool)
    });
    let (mut h, mut dlg, mut icons, text, forms, metrics) = glass_search(&t, run);
    enter_search(&mut h, &mut dlg, &mut icons, &text, &forms, &metrics, "plan");
    assert!(dlg.searching().is_some());
    settle(&mut h, &mut dlg, &mut icons, |_| started.load(Ordering::Relaxed));
    let cancel = reprisekit::controls::filedlg::Event::Cancel;
    assert!(matches!(h.handle(&mut dlg, cancel, &mut icons, type_keep), Driven::Cancelled));
    settle(&mut h, &mut dlg, &mut icons, |_| stopped.load(Ordering::Relaxed));
    assert_eq!(dlg.searching(), None);
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn a_relist_behind_results_keeps_the_results_lossy_names_pickable() {
    use std::os::unix::ffi::OsStrExt;
    let t = tmp("deep-search-relist");
    std::fs::create_dir_all(t.join("sub")).unwrap();
    let raw = t.join("sub").join(std::ffi::OsStr::from_bytes(b"pl\xffan.txt"));
    std::fs::write(&raw, "").unwrap();
    let found = raw.clone();
    let run: Runner = Arc::new(move |_: &Query, _: &AtomicBool| Ok(vec![found.clone()].into()));
    let (mut h, mut dlg, mut icons, text, forms, metrics) = glass_search(&t, run);
    enter_search(&mut h, &mut dlg, &mut icons, &text, &forms, &metrics, "pl");
    until(&mut h, &mut dlg, &mut icons, |d| d.found_shown());
    let id = h.folder.expect("a folder");
    h.list(&mut dlg, id, &mut icons, &|_: &Item| true);
    settle(&mut h, &mut dlg, &mut icons, |h| h.reading.is_none());
    assert!(dlg.found_shown());
    assert!(
        h.aliases.values().any(|v| *v == *raw.as_os_str()),
        "the result's raw path is still known"
    );
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn after_a_look_switch_and_back_the_dialog_lays_out_at_its_windows_size() {
    let t = tmp("relook-size");
    let mut h = host_in(&t);
    let look = |i| reprisekit::interfaces::theme_for(i).with_form_text(200);
    let (glass, blue) = (look(Interface::Glass), look(Interface::Blue));
    assert_ne!(glass.text, blue.text, "the looks' dialog fonts differ");
    h.set_forms(glass.clone());
    let mut dlg = h.open(&t, open_fields(), glass.text);
    let (text, metrics) =
        (TextRenderer::load(&reprisekit::theme::FontConfig::default()), Metrics::default());
    let given = (1000, 850);
    for (forms, size) in [(&glass, Some(given)), (&blue, None), (&glass, Some(given))] {
        dlg.follow_look(&forms.paint());
        let size = size.unwrap_or(dlg.client());
        h.event(&mut dlg, &Event::Resized, &text, forms, size, &metrics);
        assert_eq!(dlg.client(), size, "the window's client size");
    }
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn a_file_name_pick_is_offered_on_shift_up_and_a_middle_press_asks_for_the_primary_selection() {
    let mut h = Host::default();
    let mut dlg = h.icons.dialog(Fields {
        title: "Save As".into(),
        accept_label: "Save".into(),
        filters: vec![],
        mode: DlgMode::Save,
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
    let shift = crate::Mods::SHIFT;
    dlg.click(r, Some(Hit::FileName), reprisekit::selection::Mods::default());
    let end = EditKey::End { select: false };
    let plain = reprisekit::selection::Mods::default();
    dlg.key(r, reprisekit::controls::form::Key::Edit(end), None, plain);
    dlg.key(
        r,
        reprisekit::controls::form::Key::Edit(EditKey::Home { select: true }),
        None,
        reprisekit::selection::Mods::SHIFT,
    );
    let up = Event::KeyUp(crate::KeyInput::pressed(keysym::SHIFT_L, None, shift));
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
    let (first, slow, doc) = (t.path().join("first"), t.path().join("slow"), t.path().join("doc"));
    for d in [&first, &slow, &doc] {
        std::fs::create_dir_all(d).unwrap();
    }
    slow.file("slow.txt", "");
    doc.file("doc.txt", "");
    let u = Theme::default().text;
    let mut icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
    let mut h = host_of(&file, "test.app");
    let keep = |_: &Item| true;
    let read_of = |dir: &Path| {
        read(dir.to_path_buf(), Extensions::Show, false, keep, 1, reprisekit::icontheme::LISTING_PX)
    };

    let mut cancelled = h.open(&first, open_fields(), u);
    h.ensure_listed(&mut cancelled, &mut icons, &keep);
    let key = ReadKey::of(&cancelled, h.folders.id(&slow), icons.scale());
    let (answer, job) = Job::pair();
    let start: StartRead = Box::new(move |path: &Path, _| {
        let path = path.to_path_buf();
        Job::spawn(None, move || {
            read(path, Extensions::Show, false, keep, 1, reprisekit::icontheme::LISTING_PX)
        })
    });
    h.again = Some((key.clone(), slow.clone(), start));
    h.reading = Some((key, job));
    let held = (Job::pair(), Job::pair());
    h.climbing = Some((slow.clone(), (held.0).1));
    h.chevron = Some((h.folders.id(&slow), (held.1).1));
    let s = press('s' as u32, false, false, Some("s"));
    send(&mut h, &mut cancelled, &s);
    let want = cancelled.completion().0.take_want().expect("File name completes from the folder");
    let (names_of_first, job) = Job::pair();
    names_of_first.send(vec![CompleteEntry { name: "stale.txt".into(), dir: false }]).unwrap();
    h.completing.0 = Some((want, job));
    drop(cancelled);

    let mut dlg = h.open(&doc, open_fields(), u);
    assert!(
        h.climbing.is_none() && h.chevron.is_none(),
        "opening a dialog drops the last dialog's climb and chevron reads"
    );
    h.ensure_listed(&mut dlg, &mut icons, &keep);
    let names =
        |dlg: &FileDlg| -> Vec<String> { dlg.entries().iter().map(|e| e.name.clone()).collect() };
    assert_eq!(
        (dlg.folder(), names(&dlg)),
        (Some(h.folders.id(&doc)), vec!["doc.txt".to_string()])
    );

    answer.send(read_of(&slow)).ok();
    h.take_thumbs(&mut dlg, &mut icons);
    assert_eq!((shown(&h), names(&dlg)), (doc, vec!["doc.txt".to_string()]));

    h.thumbs_on(&crate::waker());
    send(&mut h, &mut dlg, &Event::Focus(true));
    send(&mut h, &mut dlg, &s);
    assert_eq!(dlg.file_name(), "s", "no name of the last dialog's folder completes it");
}

#[test]
fn the_windows_keyboard_reaches_the_dialog_at_every_tab_stop() {
    // The list greys its selection while another window has the keyboard.
    let mut dlg = FileDlg::new(open_fields(), vec![]);
    dlg.set_listing(Folder {
        id: 1,
        parent: None,
        crumbs: vec![Crumb { id: 1, label: "Folder".into(), depth: 0, icon: None }],
        entries: vec![Entry { name: "a.txt".into(), ..Default::default() }],
    });
    let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
    let mut host = Host::default();
    let mut deliver = |dlg: &mut FileDlg, ev: &Event| {
        host.event(dlg, ev, &text, &Theme::default(), CLIENT, &Metrics::default());
    };
    for _ in 0..12 {
        deliver(&mut dlg, &key(keysym::TAB, false, None));
        assert!(!dlg.hold_list_keys(), "Tab brought the list in line");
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
    send(&mut h, &mut dlg, &press('x' as u32, false, false, Some("x")));
    assert_eq!(dlg.file_name(), "report.pdfx");
}
