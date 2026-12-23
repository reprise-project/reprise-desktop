//! Writing into a zip browsed as a compressed folder. Its own binary, in a test session of its
//! own; it re-runs itself to be killed mid-rewrite, and the killed run's session lies in this
//! one's temp folder.

use reprisefs::archive::{self, Entry, Kind};
use reprisefs::extract::{ArchiveEvent, ArchiveJob};
use reprisefs::progress::Meter;
use reprisefs::zipwrite::{self, Adding, Bound, Over, Password, Rekey};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

reprisebus::test_session!();

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .expect("set by the test session")
        .into()
}

/// A fresh folder of the home holding `files` (paths and contents) under `src`.
fn fresh(files: &[(&str, &[u8])]) -> PathBuf {
    let dir = tempfile::tempdir_in(home()).expect("a folder").keep();
    for (name, bytes) in files {
        let path = dir.join("src").join(name);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
        std::fs::write(&path, bytes).expect("write");
    }
    dir
}

/// `dir/a.zip` made by bsdtar from `names` under `dir/src`, in that order.
fn zip_of(dir: &Path, names: &[&str]) -> PathBuf {
    let zip = dir.join("a.zip");
    let st = Command::new("bsdtar")
        .args(["-c", "-n", "--format", "zip", "-f"])
        .arg(&zip)
        .arg("-C")
        .arg(dir.join("src"))
        .args(names)
        .status()
        .expect("bsdtar");
    assert!(st.success(), "bsdtar made the zip");
    zip
}

/// The zip's entries as (path, kind, size), in listing order.
fn listing(zip: &Path) -> Vec<(String, Kind, u64)> {
    let entries = archive::list(zip, &Meter::default()).expect("the zip lists");
    (entries.iter())
        .map(|e| (e.path.display().to_string(), e.kind, e.size))
        .collect()
}

fn sorted(mut v: Vec<(String, Kind, u64)>) -> Vec<(String, Kind, u64)> {
    v.sort();
    v
}

/// The bytes of the first entry `inner` of `zip`.
fn read_entry(zip: &Path, inner: &str) -> Vec<u8> {
    let argv = archive::open_argv(zip, Path::new(inner));
    let out = Command::new(&argv[0])
        .args(&argv[1..])
        .output()
        .expect("bsdtar");
    assert!(out.status.success(), "{inner} is in the zip");
    out.stdout
}

/// The temp files a rewrite left beside `zip`.
fn temps(zip: &Path) -> Vec<PathBuf> {
    let name = zip
        .file_name()
        .expect("a name")
        .to_string_lossy()
        .into_owned();
    std::fs::read_dir(zip.parent().expect("a folder"))
        .expect("list")
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().unwrap_or_default().to_string_lossy();
            n.starts_with(&format!(".{name}.")) && n.ends_with(".zipwrite")
        })
        .collect()
}

fn add(dir: &Path, names: &[&str]) -> Vec<Adding> {
    vec![Adding {
        dir: dir.to_path_buf(),
        names: names.iter().map(PathBuf::from).collect(),
        under: PathBuf::new(),
        over: Over::Replaces,
    }]
}

fn rewrite(zip: &Path, adds: &[Adding]) -> Result<(), String> {
    zipwrite::rewrite(zip, adds, &Arc::new(Meter::default()), Bound::default()).map_err(|e| e.why())
}

/// The zip's listing, as the replace prompt reads it.
fn shown(zip: &Path) -> Arc<Vec<Entry>> {
    Arc::new(archive::list(zip, &Meter::default()).expect("it lists"))
}

/// The events of `job` until it finishes, for up to a minute.
fn wait(job: &mut ArchiveJob) -> Vec<ArchiveEvent> {
    let until = Instant::now() + Duration::from_secs(60);
    let mut events = Vec::new();
    while !job.is_finished() {
        assert!(Instant::now() < until, "the job ends");
        events.extend(job.poll());
        std::thread::sleep(Duration::from_millis(5));
    }
    events
}

/// A save of `bytes` over `inner` of `zip` on its job: the error box's text when it failed.
fn update(zip: &Path, inner: &str, bytes: &[u8]) -> Result<(), String> {
    let undo = reprisefs::undo::SharedUndo::default();
    let mut job =
        ArchiveJob::update_entry(zip.into(), inner.into(), bytes.to_vec(), None, undo, || {});
    match wait(&mut job).as_slice() {
        [ArchiveEvent::Landed { .. }, ArchiveEvent::Finished] => Ok(()),
        [ArchiveEvent::Failed { text, .. }, ArchiveEvent::Finished] => Err(text.clone()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_saved_file_replaces_its_entry_and_keeps_the_rest_and_the_mode() {
    let dir = fresh(&[
        ("notes.txt", b"top"),
        ("sub/notes.txt", b"old text"),
        ("sub/other.txt", b"other"),
    ]);
    let zip = zip_of(
        &dir,
        &["notes.txt", "sub", "sub/notes.txt", "sub/other.txt"],
    );
    std::fs::set_permissions(&zip, std::fs::Permissions::from_mode(0o640)).expect("chmod");
    update(&zip, "sub/notes.txt", b"new and longer text").expect("updated");
    assert_eq!(read_entry(&zip, "sub/notes.txt"), b"new and longer text");
    assert_eq!(read_entry(&zip, "notes.txt"), b"top");
    assert_eq!(
        sorted(listing(&zip)),
        sorted(vec![
            ("notes.txt".into(), Kind::File, 3),
            ("sub".into(), Kind::Folder, 0),
            ("sub/notes.txt".into(), Kind::File, 19),
            ("sub/other.txt".into(), Kind::File, 5),
        ])
    );
    let mode = std::fs::metadata(&zip).expect("stat").permissions().mode();
    assert_eq!(mode & 0o777, 0o640, "the zip keeps its mode");
    assert!(temps(&zip).is_empty(), "no temp file is left");
}

#[test]
fn added_files_land_by_their_names_even_ones_bsdtar_reads_as_options() {
    let dir = fresh(&[("kept.txt", b"kept")]);
    let zip = zip_of(&dir, &["kept.txt"]);
    let drop = fresh(&[("@kept.txt", b"at"), ("-C", b"dash"), ("a\nb.txt", b"nl")]);
    rewrite(
        &zip,
        &add(&drop.join("src"), &["@kept.txt", "-C", "a\nb.txt"]),
    )
    .expect("added");
    assert_eq!(
        sorted(listing(&zip)),
        sorted(vec![
            ("kept.txt".into(), Kind::File, 4),
            ("@kept.txt".into(), Kind::File, 2),
            ("-C".into(), Kind::File, 4),
            ("a\nb.txt".into(), Kind::File, 2),
        ])
    );
    assert_eq!(read_entry(&zip, "kept.txt"), b"kept");
}

#[test]
fn a_name_with_a_line_break_replaces_only_its_own_entry() {
    let dir = fresh(&[("a\nb.txt", b"old"), ("a", b"keep"), ("b.txt", b"keep too")]);
    let zip = zip_of(&dir, &["a\nb.txt", "a", "b.txt"]);
    let drop = fresh(&[("a\nb.txt", b"newer")]);
    rewrite(&zip, &add(&drop.join("src"), &["a\nb.txt"])).expect("added");
    assert_eq!(read_entry(&zip, "a\nb.txt"), b"newer");
    assert_eq!(listing(&zip).len(), 3);
}

#[test]
fn an_added_folder_merges_into_the_zips_folder_of_that_name() {
    let dir = fresh(&[("docs/a.txt", b"old a"), ("docs/b.txt", b"b")]);
    let zip = zip_of(&dir, &["docs", "docs/a.txt", "docs/b.txt"]);
    let drop = fresh(&[("docs/a.txt", b"new a!"), ("docs/c.txt", b"c")]);
    rewrite(&zip, &add(&drop.join("src"), &["docs"])).expect("merged");
    assert_eq!(
        sorted(listing(&zip)),
        sorted(vec![
            ("docs".into(), Kind::Folder, 0),
            ("docs/a.txt".into(), Kind::File, 6),
            ("docs/b.txt".into(), Kind::File, 1),
            ("docs/c.txt".into(), Kind::File, 1),
        ])
    );
    assert_eq!(read_entry(&zip, "docs/a.txt"), b"new a!");
}

#[test]
fn files_added_into_a_folder_of_the_zip_land_below_it_and_merge() {
    let dir = fresh(&[("docs/deep/a.txt", b"old a"), ("top.txt", b"t")]);
    let zip = zip_of(&dir, &["docs/deep/a.txt", "top.txt"]);
    let drop = fresh(&[("a.txt", b"new a!"), ("more/c.txt", b"c")]);
    let adds = [Adding {
        dir: drop.join("src"),
        names: vec!["a.txt".into(), "more".into()],
        under: "docs/deep".into(),
        over: Over::Replaces,
    }];
    rewrite(&zip, &adds).expect("added");
    assert_eq!(
        sorted(listing(&zip)),
        sorted(vec![
            ("docs/deep/a.txt".into(), Kind::File, 6),
            ("docs/deep/more".into(), Kind::Folder, 0),
            ("docs/deep/more/c.txt".into(), Kind::File, 1),
            ("top.txt".into(), Kind::File, 1),
        ])
    );
    assert_eq!(read_entry(&zip, "docs/deep/a.txt"), b"new a!");
    assert!(drop.join("src/a.txt").is_file(), "the source stays");
}

#[test]
fn a_folder_that_keeps_the_zips_files_brings_in_only_what_the_zip_lacks() {
    let dir = fresh(&[("docs/deep/a.txt", b"old a"), ("docs/deep/b.txt", b"old b")]);
    std::fs::write(dir.join("src/docs/deep/l"), b"old l").expect("write");
    let held = [
        "docs",
        "docs/deep",
        "docs/deep/a.txt",
        "docs/deep/b.txt",
        "docs/deep/l",
    ];
    let zip = zip_of(&dir, &held);
    let drop = fresh(&[
        ("deep/a.txt", b"new a!"),
        ("deep/c.txt", b"c"),
        ("deep/more/d.txt", b"d"),
    ]);
    std::os::unix::fs::symlink("c.txt", drop.join("src/deep/l")).expect("a link");
    std::os::unix::fs::symlink("c.txt", drop.join("src/deep/new link")).expect("a link");
    std::fs::create_dir(drop.join("src/deep/empty")).expect("mkdir");
    let adds = [Adding {
        dir: drop.join("src"),
        names: vec!["deep".into()],
        under: "docs".into(),
        over: Over::Keeps,
    }];
    rewrite(&zip, &adds).expect("added");
    assert_eq!(
        sorted(listing(&zip)),
        sorted(vec![
            ("docs".into(), Kind::Folder, 0),
            ("docs/deep".into(), Kind::Folder, 0),
            ("docs/deep/a.txt".into(), Kind::File, 5),
            ("docs/deep/b.txt".into(), Kind::File, 5),
            ("docs/deep/c.txt".into(), Kind::File, 1),
            ("docs/deep/empty".into(), Kind::Folder, 0),
            ("docs/deep/l".into(), Kind::File, 5),
            ("docs/deep/more".into(), Kind::Folder, 0),
            ("docs/deep/more/d.txt".into(), Kind::File, 1),
        ])
    );
    assert_eq!(read_entry(&zip, "docs/deep/a.txt"), b"old a");
    let names = Command::new("bsdtar").arg("-tf").arg(&zip).output();
    let names = String::from_utf8(names.expect("bsdtar").stdout).expect("UTF-8");
    let count = |name: &str| names.lines().filter(|l| *l == name).count();
    assert_eq!(count("docs/deep/new link"), 1, "a new link goes in");
    assert_eq!(count("docs/deep/l"), 1, "one onto a file is left out");
}

#[test]
fn files_added_below_a_file_of_the_zip_or_under_a_path_that_leaves_are_refused() {
    let dir = fresh(&[("notes", b"n")]);
    let zip = zip_of(&dir, &["notes"]);
    let before = std::fs::read(&zip).expect("read");
    let drop = fresh(&[("a.txt", b"a")]);
    for under in ["notes", "notes/deeper", "../out", "/abs"] {
        let adds = [Adding {
            dir: drop.join("src"),
            names: vec!["a.txt".into()],
            under: under.into(),
            over: Over::Replaces,
        }];
        assert!(rewrite(&zip, &adds).is_err(), "{under} is refused");
    }
    assert_eq!(std::fs::read(&zip).expect("read"), before);
    assert!(temps(&zip).is_empty());
}

#[test]
fn files_added_through_a_link_the_zip_holds_are_refused() {
    let dir = fresh(&[("real/a.txt", b"a")]);
    std::os::unix::fs::symlink("real", dir.join("src/lnk")).expect("a link");
    let zip = zip_of(&dir, &["real/a.txt", "lnk"]);
    let before = std::fs::read(&zip).expect("read");
    let drop = fresh(&[("b.txt", b"b")]);
    for under in ["lnk", "lnk/deeper"] {
        let adds = [Adding {
            dir: drop.join("src"),
            names: vec!["b.txt".into()],
            under: under.into(),
            over: Over::Replaces,
        }];
        let why = rewrite(&zip, &adds).expect_err(under);
        assert_eq!(
            why, "There is already a file with the same name in this location.",
            "{under}"
        );
    }
    assert_eq!(std::fs::read(&zip).expect("read"), before);
}

#[test]
fn a_fresh_name_the_zip_already_holds_is_refused_not_replaced() {
    let dir = fresh(&[("docs/New Folder/kept.txt", b"kept")]);
    let zip = zip_of(&dir, &["docs/New Folder/kept.txt"]);
    let before = std::fs::read(&zip).expect("read");
    let drop = fresh(&[("New Folder/x", b"x")]);
    let adds = [Adding {
        dir: drop.join("src"),
        names: vec!["New Folder".into()],
        under: "docs".into(),
        over: Over::Fresh,
    }];
    assert!(rewrite(&zip, &adds).is_err());
    assert_eq!(std::fs::read(&zip).expect("read"), before);
}

#[test]
fn a_new_item_is_named_past_a_link_of_its_name_the_zip_holds() {
    let dir = fresh(&[("docs/a.txt", b"a")]);
    std::os::unix::fs::symlink("a.txt", dir.join("src/docs/New Folder")).expect("a link");
    let zip = zip_of(&dir, &["docs/a.txt", "docs/New Folder"]);
    let mut job =
        ArchiveJob::make_in_zip(zip.clone(), "docs".into(), zipwrite::Made::Folder, || {});
    wait(&mut job);
    let names: Vec<String> = listing(&zip).into_iter().map(|(p, _, _)| p).collect();
    assert!(
        names.contains(&"docs/New Folder (2)".to_string()),
        "{names:?}"
    );
    let listed = Command::new("bsdtar")
        .arg("-tvf")
        .arg(&zip)
        .output()
        .expect("bsdtar");
    let text = String::from_utf8_lossy(&listed.stdout);
    assert!(
        text.lines()
            .any(|l| l.starts_with('l') && l.contains("docs/New Folder -> a.txt")),
        "the link stays: {text}"
    );
}

#[test]
fn two_news_in_a_row_make_two_items_each_named_past_the_last() {
    let dir = fresh(&[("docs/a.txt", b"a")]);
    let zip = zip_of(&dir, &["docs/a.txt"]);
    for _ in 0..2 {
        let mut job =
            ArchiveJob::make_in_zip(zip.clone(), "docs".into(), zipwrite::Made::Folder, || {});
        let events = wait(&mut job);
        assert!(
            matches!(
                events.as_slice(),
                [ArchiveEvent::Landed { .. }, ArchiveEvent::Finished]
            ),
            "{events:?}"
        );
    }
    let mut job = ArchiveJob::make_in_zip(
        zip.clone(),
        "docs".into(),
        zipwrite::Made::TextDocument,
        || {},
    );
    wait(&mut job);
    assert_eq!(
        sorted(listing(&zip)),
        sorted(vec![
            ("docs/New Folder".into(), Kind::Folder, 0),
            ("docs/New Folder (2)".into(), Kind::Folder, 0),
            ("docs/New Text Document.txt".into(), Kind::File, 0),
            ("docs/a.txt".into(), Kind::File, 1),
        ])
    );
}

#[test]
fn a_file_over_a_folder_or_a_folder_over_a_file_is_refused_and_the_zip_left_alone() {
    let dir = fresh(&[
        ("docs/a.txt", b"a"),
        ("implied/b.txt", b"b"),
        ("notes", b"n"),
    ]);
    let zip = zip_of(&dir, &["docs", "docs/a.txt", "implied/b.txt", "notes"]);
    let before = std::fs::read(&zip).expect("read");
    let files = fresh(&[("docs", b"a file now"), ("implied", b"a file too")]);
    let folders = fresh(&[("notes/inside.txt", b"a folder now")]);
    let occupied = |kind| format!("There is already a {kind} with the same name in this location.");
    for (src, name, there) in [
        (&files, "docs", "folder"),
        (&files, "implied", "folder"),
        (&folders, "notes", "file"),
    ] {
        let why = rewrite(&zip, &add(&src.join("src"), &[name])).expect_err(name);
        assert_eq!(why, occupied(there), "{name}");
    }
    let why = update(&zip, "docs", b"saved over a folder").expect_err("a save over a folder");
    assert_eq!(why, format!("Cannot update a.zip: {}", occupied("folder")));
    assert_eq!(std::fs::read(&zip).expect("read"), before);
    assert!(temps(&zip).is_empty());
}

#[test]
fn two_added_items_of_one_path_are_refused() {
    let dir = fresh(&[("kept.txt", b"kept")]);
    let zip = zip_of(&dir, &["kept.txt"]);
    let a = fresh(&[("report.pdf", b"a")]);
    let b = fresh(&[("report.pdf", b"b")]);
    let adds = [
        add(&a.join("src"), &["report.pdf"]),
        add(&b.join("src"), &["report.pdf"]),
    ]
    .concat();
    let why = rewrite(&zip, &adds).expect_err("two of one path");
    assert_eq!(
        why,
        "There is already a file with the same name in this location."
    );
    assert_eq!(listing(&zip), vec![("kept.txt".into(), Kind::File, 4)]);
}

#[test]
fn a_saved_file_keeps_the_mode_of_the_entry_it_replaces() {
    let dir = fresh(&[("run.sh", b"echo old")]);
    let src = dir.join("src/run.sh");
    std::fs::set_permissions(&src, std::fs::Permissions::from_mode(0o750)).expect("chmod");
    let zip = zip_of(&dir, &["run.sh"]);
    update(&zip, "run.sh", b"echo new").expect("updated");
    assert_eq!(read_entry(&zip, "run.sh"), b"echo new");
    let out = Command::new("bsdtar")
        .arg("-tvf")
        .arg(&zip)
        .output()
        .expect("bsdtar");
    let listed = String::from_utf8_lossy(&out.stdout);
    assert!(listed.starts_with("-rwxr-x--- "), "{listed}");
}

#[test]
fn a_zip_past_the_save_bound_is_refused_before_it_is_read() {
    let dir = fresh(&[]);
    let zip = dir.join("huge.zip");
    let f = std::fs::File::create(&zip).expect("create");
    std::io::Write::write_all(&mut &f, b"PK\x03\x04").expect("write");
    f.set_len(zipwrite::UPDATE_MOST + 1).expect("a sparse zip");
    let why = update(&zip, "notes.txt", b"x").expect_err("too large");
    assert!(
        why.starts_with("Cannot update huge.zip: it holds "),
        "{why}"
    );
}

#[test]
fn a_rewrite_keeps_the_zips_xattrs() {
    let dir = fresh(&[("a.txt", b"a")]);
    let zip = zip_of(&dir, &["a.txt"]);
    let set = Command::new("setfattr")
        .args(["-n", "user.kept", "-v", "yes"])
        .arg(&zip)
        .status();
    if !set.is_ok_and(|s| s.success()) {
        return;
    }
    update(&zip, "a.txt", b"b").expect("updated");
    let got = Command::new("getfattr")
        .args(["--only-values", "-n", "user.kept"])
        .arg(&zip)
        .output()
        .expect("getfattr");
    assert_eq!(got.stdout, b"yes");
}

#[test]
fn files_go_into_an_empty_zip() {
    let dir = fresh(&[("one.txt", b"1")]);
    let zip = dir.join("New.zip");
    std::fs::write(&zip, zipwrite::EMPTY_ZIP).expect("write");
    assert!(zipwrite::is_zip(&zip));
    assert!(listing(&zip).is_empty(), "the empty zip lists");
    rewrite(&zip, &add(&dir.join("src"), &["one.txt"])).expect("added");
    assert_eq!(listing(&zip), vec![("one.txt".into(), Kind::File, 1)]);
}

/// Where the zip's end-of-central-directory record, with its comment, ends.
fn eocd_end(zip: &Path) -> usize {
    let bytes = std::fs::read(zip).expect("read");
    let at = (bytes.windows(4).rposition(|w| w == b"PK\x05\x06")).expect("an end record");
    let comment = u16::from_le_bytes([bytes[at + 20], bytes[at + 21]]);
    at + 22 + usize::from(comment)
}

#[test]
fn a_rewritten_zip_ends_at_its_end_of_central_directory() {
    let dir = fresh(&[("a.txt", b"a"), ("b.txt", b"b")]);
    let zip = dir.join("New.zip");
    std::fs::write(&zip, zipwrite::EMPTY_ZIP).expect("write");
    rewrite(&zip, &add(&dir.join("src"), &["a.txt", "b.txt"])).expect("added");
    let len = std::fs::metadata(&zip).expect("stat").len();
    assert_eq!(len as usize, eocd_end(&zip), "an add leaves no padding");
    update(&zip, "a.txt", b"saved").expect("updated");
    let len = std::fs::metadata(&zip).expect("stat").len();
    assert_eq!(len as usize, eocd_end(&zip), "a save leaves no padding");
}

#[test]
fn a_link_a_tar_and_too_much_are_refused_and_left_alone() {
    let dir = fresh(&[("a.txt", b"a")]);
    let zip = zip_of(&dir, &["a.txt"]);
    let before = std::fs::read(&zip).expect("read");
    let link = dir.join("link.zip");
    std::os::unix::fs::symlink(&zip, &link).expect("link");
    let why = rewrite(&link, &add(&dir.join("src"), &["a.txt"])).expect_err("a link");
    assert_eq!(why, "it is a link, or not a file of yours.");
    let tar = dir.join("a.tar");
    let st = Command::new("bsdtar")
        .arg("-cf")
        .arg(&tar)
        .arg("-C")
        .arg(dir.join("src"))
        .arg("a.txt")
        .status()
        .expect("bsdtar");
    assert!(st.success());
    assert!(!zipwrite::is_zip(&tar));
    let why = rewrite(&tar, &add(&dir.join("src"), &["a.txt"])).expect_err("a tar");
    assert_eq!(why, "only a zip compressed folder can be written into.");
    let small = Bound {
        most: Some(0),
        deadline: None,
    };
    let why = zipwrite::rewrite(
        &zip,
        &add(&dir.join("src"), &["a.txt"]),
        &Arc::default(),
        small,
    )
    .expect_err("over the bound")
    .why();
    assert!(why.starts_with("it holds "), "{why}");
    assert_eq!(std::fs::read(&zip).expect("read"), before);
    assert!(temps(&zip).is_empty());
}

#[test]
fn an_encrypted_zip_is_refused() {
    let dir = fresh(&[("secret.txt", b"secret")]);
    let zip = dir.join("locked.zip");
    let made = Command::new("bsdtar")
        .args([
            "-c",
            "--format",
            "zip",
            "--options",
            "zip:encryption=zipcrypt",
        ])
        .args(["--passphrase", "pw", "-f"])
        .arg(&zip)
        .arg("-C")
        .arg(dir.join("src"))
        .arg("secret.txt")
        .status()
        .expect("bsdtar");
    if !made.success() {
        return;
    }
    let why = update(&zip, "secret.txt", b"x").expect_err("locked");
    assert_eq!(why, "Cannot update locked.zip: it is password-protected.");
}

/// A zip holding `mb` MiB that does not compress, so rewriting it takes a while.
fn big_zip(mb: usize) -> (PathBuf, PathBuf) {
    let mut bytes = vec![0u8; mb << 20];
    let mut x = 0x9e37_79b9_7f4a_7c15u64;
    for word in bytes.as_chunks_mut::<8>().0 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *word = x.to_le_bytes();
    }
    let dir = fresh(&[("noise.bin", &bytes), ("small.txt", b"small")]);
    let zip = zip_of(&dir, &["noise.bin", "small.txt"]);
    (dir, zip)
}

/// Polls for a temp file beside `zip` for up to a minute.
fn wait_for_temp(zip: &Path) -> bool {
    let until = Instant::now() + Duration::from_secs(60);
    while Instant::now() < until {
        if !temps(zip).is_empty() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

/// A file alone and one in a folder, each new in the zip or another one than was asked about.
#[test]
fn a_file_the_zip_got_after_the_question_is_not_replaced() {
    for later in ["a.txt", "docs/a.txt"] {
        for before in [&["other.txt"][..], &["other.txt", later][..]] {
            let dir = fresh(&[("other.txt", b"other"), (later, b"old")]);
            let zip = zip_of(&dir, before);
            let asked = shown(&zip);
            let theirs = fresh(&[(later, b"theirs")]);
            rewrite(&zip, &add(&theirs.join("src"), &[later])).expect("the first paste");
            let held = std::fs::read(&zip).expect("read");

            let ours = fresh(&[(later, b"ours!!!")]);
            let top = later.split('/').next().expect("a name");
            let adds = add(&ours.join("src"), &[top]);
            let mut job = ArchiveJob::add_to_zip(zip.clone(), adds.clone(), asked, || {});
            let why = format!(
                "'{later}' came into it or changed there after you started this, so nothing was \
                 added. Try again to be asked about it."
            );
            assert!(
                matches!(
                    &wait(&mut job)[..],
                    [ArchiveEvent::Failed { text, .. }, ArchiveEvent::Finished]
                        if text.ends_with(&why)
                ),
                "{later} {before:?}"
            );
            assert_eq!(std::fs::read(&zip).expect("read"), held, "{later}");

            let mut again = ArchiveJob::add_to_zip(zip.clone(), adds, shown(&zip), || {});
            wait(&mut again);
            assert_eq!(read_entry(&zip, later), b"ours!!!", "asked about again");
        }
    }
}

/// A 7-Zip archive holds a file's exact time in its central directory alone, and a rewrite takes
/// the entries it keeps from their local headers.
#[test]
fn a_file_whose_date_alone_a_rewrite_moved_is_replaced_as_asked() {
    let dir = fresh(&[("a.txt", b"old"), ("b.txt", b"new")]);
    let zip = zip_of(&dir, &["a.txt"]);
    let mut bytes = std::fs::read(&zip).expect("read");
    let find = |bytes: &[u8], from: usize, what: &[u8]| {
        let at = bytes[from..].windows(what.len()).position(|w| w == what);
        from + at.expect("a part of a zip bsdtar made")
    };
    let central = find(&bytes, 0, b"PK\x01\x02");
    let stamp = find(&bytes, central, b"UT\x05\0") + 5;
    bytes[stamp..stamp + 4].copy_from_slice(&1_000_000_000u32.to_le_bytes());
    std::fs::write(&zip, bytes).expect("write");

    let asked = shown(&zip);
    rewrite(&zip, &add(&dir.join("src"), &["b.txt"])).expect("another paste");
    let now = shown(&zip);
    let kept = |list: &[Entry]| list.iter().find(|e| e.path == Path::new("a.txt")).cloned();
    assert_ne!(kept(&now), kept(&asked), "the rewrite moved the date");

    let ours = fresh(&[("a.txt", b"ours")]);
    let adds = add(&ours.join("src"), &["a.txt"]);
    wait(&mut ArchiveJob::add_to_zip(zip.clone(), adds, asked, || {}));
    assert_eq!(read_entry(&zip, "a.txt"), b"ours");
}

#[test]
fn a_cancelled_add_leaves_the_zip_as_it_was_and_no_temp_file() {
    let (dir, zip) = big_zip(96);
    let before = std::fs::read(&zip).expect("read");
    let adds = add(&dir.join("src"), &["small.txt"]);
    let mut job = ArchiveJob::add_to_zip(zip.clone(), adds, shown(&zip), || {});
    assert!(wait_for_temp(&zip), "the rewrite started");
    job.meter().cancel();
    let events = wait(&mut job);
    assert!(
        matches!(events.as_slice(), [ArchiveEvent::Finished]),
        "{events:?}"
    );
    assert_eq!(std::fs::read(&zip).expect("read"), before);
    assert!(temps(&zip).is_empty(), "Cancel removes the temp file");
}

#[test]
fn a_crash_mid_rewrite_leaves_the_zip_whole_and_its_temp_file_beside_it() {
    if let Some(zip) = std::env::var_os("ZIP_WRITE_CRASH") {
        let zip = PathBuf::from(zip);
        let src = zip.parent().expect("a folder").join("src");
        let _ = rewrite(&zip, &add(&src, &["small.txt"]));
        return;
    }
    let (_dir, zip) = big_zip(96);
    let before = std::fs::read(&zip).expect("read");
    let mut child = Command::new(std::env::current_exe().expect("this test"))
        .args([
            "--exact",
            "a_crash_mid_rewrite_leaves_the_zip_whole_and_its_temp_file_beside_it",
        ])
        .env("ZIP_WRITE_CRASH", &zip)
        .spawn()
        .expect("run the rewrite");
    let started = wait_for_temp(&zip);
    let _ = child.kill();
    let _ = child.wait();
    assert!(started, "the rewrite started");
    assert_eq!(
        std::fs::read(&zip).expect("read"),
        before,
        "the zip is whole"
    );
    let left = temps(&zip);
    assert_eq!(left.len(), 1, "the temp file stays");
    let young = rewrite(
        &zip,
        &add(&zip.parent().expect("a folder").join("src"), &["small.txt"]),
    );
    young.expect("a rewrite past a young temp file");
    assert_eq!(
        temps(&zip),
        left,
        "a temp file written to within the deadline stays"
    );
    let stale = std::time::SystemTime::now() - Duration::from_secs(86_400);
    let f = std::fs::File::options()
        .write(true)
        .open(&left[0])
        .expect("open");
    f.set_modified(stale).expect("age it");
    drop(f);
    rewrite(
        &zip,
        &add(&zip.parent().expect("a folder").join("src"), &["small.txt"]),
    )
    .expect("a rewrite past a stale temp file");
    assert!(
        temps(&zip).is_empty(),
        "the next rewrite removes a stale temp file"
    );
}

#[test]
fn a_job_stopped_for_a_quit_removes_its_temp_file_before_it_returns() {
    let (dir, zip) = big_zip(96);
    let adds = add(&dir.join("src"), &["small.txt"]);
    let mut job = ArchiveJob::add_to_zip(zip.clone(), adds, shown(&zip), || {});
    assert!(wait_for_temp(&zip), "the rewrite started");
    job.stop_and_wait(Duration::from_secs(30));
    assert!(temps(&zip).is_empty(), "the wait outlasts the temp file");
}

#[test]
fn a_read_only_zip_is_refused_and_left_alone() {
    let dir = fresh(&[("a.txt", b"a")]);
    let zip = zip_of(&dir, &["a.txt"]);
    std::fs::set_permissions(&zip, std::fs::Permissions::from_mode(0o444)).expect("chmod");
    let before = std::fs::read(&zip).expect("read");
    let why = update(&zip, "a.txt", b"b").expect_err("read-only");
    assert_eq!(why, "Cannot update a.zip: it is read-only.");
    assert_eq!(std::fs::read(&zip).expect("read"), before);
}

#[test]
fn an_entry_stored_without_owner_read_still_saves() {
    let dir = fresh(&[("locked.txt", b"old")]);
    let src = dir.join("src/locked.txt");
    std::fs::set_permissions(&src, std::fs::Permissions::from_mode(0o440)).expect("chmod");
    let zip = zip_of(&dir, &["locked.txt"]);
    let out = Command::new("bsdtar")
        .arg("-tvf")
        .arg(&zip)
        .output()
        .expect("bsdtar");
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("-r--r----- "));
    // Stored as 0040: the group may read it and the owner may not.
    let patched = std::fs::read(&zip).expect("read");
    let patched = patch_modes(patched, 0o100040);
    std::fs::write(&zip, patched).expect("write");
    update(&zip, "locked.txt", b"new").expect("saved");
    assert_eq!(read_entry(&zip, "locked.txt"), b"new");
}

/// `zip` with every central directory entry's external attributes giving unix `mode`.
fn patch_modes(mut zip: Vec<u8>, mode: u32) -> Vec<u8> {
    let mut at = 0;
    while let Some(i) = zip[at..].windows(4).position(|w| w == b"PK\x01\x02") {
        let e = at + i;
        zip[e + 38..e + 42].copy_from_slice(&(mode << 16).to_le_bytes());
        at = e + 4;
    }
    zip
}

#[test]
fn a_rewrite_sweeps_stale_temp_files_of_any_zip_in_its_folder() {
    let dir = fresh(&[("a.txt", b"a")]);
    let zip = zip_of(&dir, &["a.txt"]);
    let stale = std::time::SystemTime::now() - Duration::from_secs(86_400);
    let made = |name: &str| {
        let p = dir.join(name);
        let f = std::fs::File::create(&p).expect("create");
        f.set_modified(stale).expect("age it");
        p
    };
    let other = made(".Other.ZIP.0123456789abcdef.zipwrite");
    let text = made(".notes.txt.0123456789abcdef.zipwrite");
    let (f, saved) = reprisefs::ops::create_temp_beside(&zip, None).expect("a save's temp file");
    f.set_modified(stale).expect("age it");
    drop(f);
    let fresh_one = dir.join(".Third.zip.fedcba9876543210.zipwrite");
    std::fs::write(&fresh_one, b"").expect("create");
    rewrite(&zip, &add(&dir.join("src"), &["a.txt"])).expect("rewritten");
    assert!(!other.exists(), "another zip's stale temp file goes");
    assert!(
        text.exists(),
        "a rewrite's temp file of a file not named as a zip stays"
    );
    assert!(
        saved.exists(),
        "a document save's temp file beside the zip stays"
    );
    assert!(
        fresh_one.exists(),
        "a temp file written to within the deadline stays"
    );
}

fn key(typed: &str) -> archive::Key {
    archive::Key::new(zeroize::Zeroizing::new(typed.into())).expect("a key")
}

/// An add of a password to `zip` on its job: the error box's text when it failed.
fn add_password(zip: &Path, typed: &str) -> Result<(), String> {
    rekey(zip, Password::Add(key(typed)))
}

/// A password job on `zip`: the error box's text when it failed.
fn rekey(zip: &Path, password: Password) -> Result<(), String> {
    let mut job = ArchiveJob::password(zip.into(), password, || {});
    match wait(&mut job).as_slice() {
        [ArchiveEvent::Landed { .. }, ArchiveEvent::Finished] => Ok(()),
        [ArchiveEvent::Failed { text, .. }, ArchiveEvent::Finished] => Err(text.clone()),
        other => panic!("{other:?}"),
    }
}

/// The compression method of each local header of `zip`, by its entry's name.
fn methods(zip: &[u8]) -> Vec<(String, u16)> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = zip[at..].windows(4).position(|w| w == b"PK\x03\x04") {
        let e = at + i;
        let u16_at = |o: usize| u16::from_le_bytes([zip[e + o], zip[e + o + 1]]);
        let name = &zip[e + 30..e + 30 + usize::from(u16_at(26))];
        out.push((String::from_utf8_lossy(name).into_owned(), u16_at(8)));
        at = e + 4;
    }
    out
}

/// The bytes of `inner` in the encrypted `zip`, opened with `typed`.
fn read_locked(zip: &Path, inner: &str, typed: &str) -> Option<Vec<u8>> {
    let out = Command::new("bsdtar")
        .args(["-x", "-O", "--passphrase", typed, "-f"])
        .arg(zip)
        .arg(inner)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("bsdtar");
    out.status.success().then_some(out.stdout)
}

#[test]
fn the_bar_of_a_password_job_runs_over_the_old_passwords_check_and_then_the_rewrite() {
    let dir = fresh(&[("a.txt", b"alpha"), ("b.txt", b"beta")]);
    let zip = zip_of(&dir, &["a.txt", "b.txt"]);
    let done = |password: Password| {
        let mut job = ArchiveJob::password(zip.clone(), password, || {});
        assert!(matches!(
            wait(&mut job).as_slice(),
            [ArchiveEvent::Landed { .. }, ArchiveEvent::Finished]
        ));
        let s = job.meter().snapshot();
        (s.bytes, s.total_bytes, s.items, s.total_items)
    };
    assert_eq!(done(Password::Add(key("old"))), (9, 9, 2, 2));
    let change = Password::Change {
        old: key("old"),
        new: key("new"),
    };
    assert_eq!(
        done(change),
        (18, 18, 2, 2),
        "the check counts the files' 9 bytes first"
    );
    assert_eq!(done(Password::Remove(key("new"))), (18, 18, 2, 2));
}

#[test]
fn a_password_encrypts_every_file_with_aes_and_keeps_the_entries() {
    let dir = fresh(&[("a.txt", b"alpha"), ("sub/b.txt", b"beta"), ("e", b"")]);
    let zip = zip_of(&dir, &["a.txt", "sub", "sub/b.txt", "e"]);
    let before = sorted(listing(&zip));
    add_password(&zip, "pw 1").expect("the password is added");
    let bytes = std::fs::read(&zip).expect("read");
    for (name, method) in methods(&bytes) {
        // An empty file holds nothing to encrypt.
        let want = match name.as_str() {
            "sub/" => 0,
            "e" => 8,
            _ => 99,
        };
        assert_eq!(method, want, "{name} is stored with method {want}");
    }
    assert!(archive::zip_encrypted(&zip));
    let m = Meter::default();
    assert!(archive::try_key(&zip, &key("pw 1"), &m).expect("checked"));
    assert!(!archive::try_key(&zip, &key("pw 2"), &m).expect("checked"));
    assert_eq!(
        read_locked(&zip, "sub/b.txt", "pw 1").as_deref(),
        Some(&b"beta"[..])
    );
    let window = archive::Listings::default();
    let opened = window.check_key(&zip, key("pw 1")).expect("checked");
    window.keep(opened.expect("opened"));
    let after = window.entries(&zip).expect("listed");
    let after: Vec<_> = (after.iter())
        .map(|e| (e.path.display().to_string(), e.kind, e.size))
        .collect();
    assert_eq!(sorted(after), before);
    assert!(
        temps(&zip).is_empty(),
        "the temp file was renamed into place"
    );
}

#[test]
fn a_zip_with_a_password_or_no_files_gets_none_and_is_left_alone() {
    let dir = fresh(&[("a.txt", b"a")]);
    let zip = zip_of(&dir, &["a.txt"]);
    add_password(&zip, "pw").expect("the password is added");
    let locked = std::fs::read(&zip).expect("read");
    let why = add_password(&zip, "pw").expect_err("one already");
    assert_eq!(
        why,
        "Cannot add a password to a.zip: it already has a password."
    );
    assert_eq!(std::fs::read(&zip).expect("read"), locked);

    let empty = dir.join("empty.zip");
    std::fs::write(&empty, zipwrite::EMPTY_ZIP).expect("write");
    let why = add_password(&empty, "pw").expect_err("nothing to protect");
    assert_eq!(
        why,
        "Cannot add a password to empty.zip: it holds no files with anything in them for a password to protect."
    );
    assert_eq!(std::fs::read(&empty).expect("read"), zipwrite::EMPTY_ZIP);
    assert!(temps(&zip).is_empty() && temps(&empty).is_empty());

    let dir = fresh(&[("e1", b""), ("sub/e2", b"")]);
    let hollow = zip_of(&dir, &["e1", "sub", "sub/e2"]);
    let before = std::fs::read(&hollow).expect("read");
    let why = add_password(&hollow, "pw").expect_err("only empty files");
    assert_eq!(
        why,
        "Cannot add a password to a.zip: it holds no files with anything in them for a password to protect."
    );
    assert_eq!(std::fs::read(&hollow).expect("read"), before);
}

#[test]
fn a_zip_with_another_link_to_it_gets_no_password_and_neither_name_changes() {
    let dir = fresh(&[("a.txt", b"a")]);
    let zip = zip_of(&dir, &["a.txt"]);
    let other = dir.join("backup.zip");
    std::fs::hard_link(&zip, &other).expect("link");
    let before = std::fs::read(&zip).expect("read");
    let why = add_password(&zip, "pw").expect_err("linked");
    assert_eq!(
        why,
        "Cannot add a password to a.zip: it has other links to it, which would keep it without a password."
    );
    assert_eq!(std::fs::read(&zip).expect("read"), before);
    assert_eq!(std::fs::read(&other).expect("read"), before);
}

#[test]
fn a_zip_holding_a_link_gets_no_password_even_one_named_as_a_folder() {
    for name in ["link", "x/"] {
        let dir = fresh(&[("a.txt", b"a")]);
        std::os::unix::fs::symlink("a.txt", dir.join("src/link")).expect("symlink");
        let zip = zip_of(&dir, &["a.txt", "link"]);
        if name == "x/" {
            let bytes = std::fs::read(&zip).expect("read");
            std::fs::write(&zip, rename_entry(bytes, b"link", b"lin/")).expect("write");
        }
        let before = std::fs::read(&zip).expect("read");
        let why = add_password(&zip, "pw").expect_err("a link");
        assert_eq!(
            why,
            "Cannot add a password to a.zip: it holds links or special files, which a password cannot protect.",
            "{name}"
        );
        assert_eq!(std::fs::read(&zip).expect("read"), before);
    }
}

#[test]
fn a_zip_with_an_entry_named_outside_it_gets_no_password_and_says_why() {
    for name in [b"../bbb.txt", b"/bbbbb.txt"] {
        let dir = fresh(&[("a.txt", b"a"), ("bbbbbb.txt", b"b")]);
        let zip = zip_of(&dir, &["a.txt", "bbbbbb.txt"]);
        let bytes = std::fs::read(&zip).expect("read");
        std::fs::write(&zip, rename_entry(bytes, b"bbbbbb.txt", name)).expect("write");
        let before = std::fs::read(&zip).expect("read");
        let why = add_password(&zip, "pw").expect_err("an entry outside");
        assert_eq!(
            why,
            "Cannot add a password to a.zip: it holds entries whose names lead outside its folder, so it was left as it was.",
            "{}",
            String::from_utf8_lossy(name)
        );
        assert_eq!(std::fs::read(&zip).expect("read"), before);
    }
}

#[test]
fn a_zip_with_a_link_named_outside_it_gets_the_outside_reason() {
    let dir = fresh(&[("a.txt", b"a")]);
    std::os::unix::fs::symlink("a.txt", dir.join("src/link")).expect("symlink");
    let zip = zip_of(&dir, &["a.txt", "link"]);
    let bytes = std::fs::read(&zip).expect("read");
    std::fs::write(&zip, rename_entry(bytes, b"link", b"x/..")).expect("write");
    let why = add_password(&zip, "pw").expect_err("a link outside");
    assert_eq!(
        why,
        "Cannot add a password to a.zip: it holds entries whose names lead outside its folder, so it was left as it was."
    );
}

#[test]
fn a_zip_holding_an_entry_for_its_top_folder_takes_and_changes_a_password() {
    let dir = fresh(&[("a.txt", b"alpha")]);
    let zip = zip_of(&dir, &[".", "./a.txt"]);
    assert_eq!(zipwrite::refused(&zip, Rekey::Add), None);
    add_password(&zip, "pw").expect("the password is added");
    assert_eq!(
        read_locked(&zip, "./a.txt", "pw").as_deref(),
        Some(&b"alpha"[..])
    );
    let change = Password::Change {
        old: key("pw"),
        new: key("new"),
    };
    rekey(&zip, change).expect("the password is changed");
    assert_eq!(
        read_locked(&zip, "./a.txt", "new").as_deref(),
        Some(&b"alpha"[..])
    );
}

/// `zip` with every name `from` replaced by `to`, of the same length.
fn rename_entry(mut zip: Vec<u8>, from: &[u8], to: &[u8]) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let mut at = 0;
    while let Some(i) = zip[at..].windows(from.len()).position(|w| w == from) {
        zip[at + i..at + i + to.len()].copy_from_slice(to);
        at += i + to.len();
    }
    zip
}

/// The `/proc` folder of a child bsdtar of this process once one is stopped, waiting up to a
/// minute for it.
fn stopped_bsdtar() -> PathBuf {
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        for pid in children() {
            let proc = Path::new("/proc").join(&pid);
            let bsdtar =
                std::fs::read(proc.join("cmdline")).is_ok_and(|c| c.starts_with(b"bsdtar\0"));
            let stat = std::fs::read_to_string(proc.join("stat")).unwrap_or_default();
            let state = stat
                .rsplit_once(") ")
                .and_then(|(_, rest)| rest.chars().next());
            if bsdtar && state == Some('T') {
                return proc;
            }
        }
        assert!(Instant::now() < until, "bsdtar starts and is stopped");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The children of this process.
fn children() -> Vec<String> {
    let tasks = std::fs::read_dir("/proc/self/task").expect("tasks");
    (tasks.flatten())
        .filter_map(|t| std::fs::read_to_string(t.path().join("children")).ok())
        .flat_map(|c| c.split_whitespace().map(str::to_owned).collect::<Vec<_>>())
        .collect()
}

/// The entries of the encrypted `zip`, listed with the password `typed`.
fn listing_keyed(zip: &Path, typed: &str) -> Vec<(String, Kind, u64)> {
    let window = archive::Listings::default();
    let opened = window.check_key(zip, key(typed)).expect("checked");
    window.keep(opened.expect("opened"));
    let entries = window.entries(zip).expect("listed");
    (entries.iter())
        .map(|e| (e.path.display().to_string(), e.kind, e.size))
        .collect()
}

/// `names` of `dir/src` zipped as `dir/a.zip`, every file with bytes encrypted with AES by
/// `typed`.
fn locked_zip_of(dir: &Path, names: &[&str], typed: &str) -> PathBuf {
    let zip = dir.join("a.zip");
    let status = Command::new("bsdtar")
        .args(["--format", "zip", "--options", "zip:encryption=aes256"])
        .args(["--passphrase", typed, "-cf"])
        .arg(&zip)
        .arg("-C")
        .arg(dir.join("src"))
        .args(names)
        .status()
        .expect("bsdtar");
    assert!(status.success());
    zip
}

#[test]
fn a_cancelled_password_job_leaves_the_zip_as_it_was_and_the_passwords_off_bsdtars_command_line() {
    let (old, new) = ("s3cret-passw0rd", "n3w-passw0rd-2");
    let jobs = [
        (Password::Add(key(new)), None),
        (
            Password::Change {
                old: key(old),
                new: key(new),
            },
            Some(old),
        ),
        (Password::Remove(key(old)), Some(old)),
    ];
    // Each job starts from a copy: deflating the noise is most of the test's time.
    let (dir, zip) = big_zip(96);
    let kept = dir.join("kept");
    std::fs::create_dir(&kept).expect("mkdir");
    std::fs::rename(&zip, kept.join("plain.zip")).expect("keep the plain zip");
    locked_zip_of(&dir, &["noise.bin", "small.txt"], old);
    std::fs::rename(&zip, kept.join("locked.zip")).expect("keep the locked zip");
    for (password, locked) in jobs {
        let what = format!("{:?}", password.rekey());
        let from = if locked.is_some() {
            "locked.zip"
        } else {
            "plain.zip"
        };
        std::fs::copy(kept.join(from), &zip).expect("copy the zip");
        let before = std::fs::read(&zip).expect("read");
        let mut job = ArchiveJob::password(zip.clone(), password, || {});
        assert!(wait_for_temp(&zip), "{what}: the rewrite started");
        // The temp file comes before bsdtar, which a paused job stops as it starts, so it is
        // held mid-write however slow the machine.
        job.meter().set_paused(true);
        let temp = temps(&zip).pop().expect("a temp file");
        assert_eq!(
            temp.parent(),
            zip.parent(),
            "{what}: the temp file is beside the zip"
        );
        let held = stopped_bsdtar();
        let cmdline = std::fs::read(held.join("cmdline")).expect("its command line");
        let environ = std::fs::read(held.join("environ")).expect("its environment");
        for (place, bytes) in [("command line", &cmdline), ("environment", &environ)] {
            for typed in [old, new] {
                let holds = bytes.windows(typed.len()).any(|w| w == typed.as_bytes());
                assert!(!holds, "{what}: no password is on bsdtar's {place}");
            }
        }
        job.meter().cancel();
        let events = wait(&mut job);
        assert!(
            matches!(events.as_slice(), [ArchiveEvent::Finished]),
            "{what}: {events:?}"
        );
        assert_eq!(std::fs::read(&zip).expect("read"), before, "{what}");
        assert!(
            temps(&zip).is_empty(),
            "{what}: Cancel removes the temp file"
        );
    }
}

#[test]
fn remove_password_writes_every_file_plain_and_keeps_the_entries() {
    let dir = fresh(&[("a.txt", b"alpha"), ("sub/b.txt", b"beta"), ("e", b"")]);
    let zip = locked_zip_of(&dir, &["a.txt", "sub", "sub/b.txt", "e"], "pw 1");
    let m = Meter::default();
    let before = sorted(listing_keyed(&zip, "pw 1"));
    rekey(&zip, Password::Remove(key("pw 1"))).expect("the password is removed");
    assert!(!archive::zip_encrypted(&zip), "no entry is encrypted");
    for (name, method) in methods(&std::fs::read(&zip).expect("read")) {
        assert_ne!(method, 99, "{name} is not AES");
    }
    assert_eq!(sorted(listing(&zip)), before);
    assert_eq!(read_entry(&zip, "sub/b.txt"), b"beta");
    assert!(
        archive::list(&zip, &m).is_ok(),
        "it lists without a password"
    );
    assert!(
        temps(&zip).is_empty(),
        "the temp file was renamed into place"
    );
}

#[test]
fn change_password_writes_every_file_with_the_new_one_and_the_old_one_no_longer_opens_it() {
    let dir = fresh(&[("a.txt", b"alpha"), ("sub/b.txt", b"beta"), ("e", b"")]);
    let zip = locked_zip_of(&dir, &["a.txt", "sub", "sub/b.txt", "e"], "old pw");
    let before = sorted(listing_keyed(&zip, "old pw"));
    let change = Password::Change {
        old: key("old pw"),
        new: key("new pw"),
    };
    rekey(&zip, change).expect("the password is changed");
    for (name, method) in methods(&std::fs::read(&zip).expect("read")) {
        let want = match name.as_str() {
            "sub/" => 0,
            "e" => 8,
            _ => 99,
        };
        assert_eq!(method, want, "{name} is stored with method {want}");
    }
    let m = Meter::default();
    assert!(archive::try_key(&zip, &key("new pw"), &m).expect("checked"));
    assert!(!archive::try_key(&zip, &key("old pw"), &m).expect("checked"));
    assert_eq!(
        read_locked(&zip, "a.txt", "new pw").as_deref(),
        Some(&b"alpha"[..])
    );
    assert_eq!(read_locked(&zip, "a.txt", "old pw"), None);
    assert_eq!(sorted(listing_keyed(&zip, "new pw")), before);
    assert!(
        temps(&zip).is_empty(),
        "the temp file was renamed into place"
    );
}

#[test]
fn a_wrong_old_password_is_refused_before_anything_is_written() {
    let dir = fresh(&[("a.txt", b"alpha")]);
    let zip = locked_zip_of(&dir, &["a.txt"], "right");
    let before = std::fs::read(&zip).expect("read");
    let jobs = [
        (Password::Remove(key("wrong")), "remove the password from"),
        (
            Password::Change {
                old: key("wrong"),
                new: key("new"),
            },
            "change the password of",
        ),
    ];
    for (password, doing) in jobs {
        let why = rekey(&zip, password).expect_err("a wrong password");
        assert_eq!(
            why,
            format!("Cannot {doing} a.zip: the password given does not open it.")
        );
        assert_eq!(std::fs::read(&zip).expect("read"), before);
        assert!(temps(&zip).is_empty(), "no temp file was made");
    }
}

#[test]
fn a_stored_file_whose_authentication_fails_is_refused_before_anything_is_written() {
    let dir = fresh(&[
        ("a", b"a"),
        ("b", b"bb"),
        ("c", b"ccc"),
        ("d", &[b'd'; 4096]),
    ]);
    let zip = dir.join("a.zip");
    let made = Command::new("bsdtar")
        .args([
            "--format",
            "zip",
            "--options",
            "zip:encryption=aes256,zip:compression=store",
        ])
        .args(["--passphrase", "pw", "-cf"])
        .arg(&zip)
        .arg("-C")
        .arg(dir.join("src"))
        .args(["a", "b", "c", "d"])
        .status()
        .expect("bsdtar");
    assert!(made.success());
    let mut bytes = std::fs::read(&zip).expect("read");
    let at = local_data(&bytes, "d") + 1000;
    bytes[at] ^= 0xff;
    std::fs::write(&zip, &bytes).expect("write");
    assert!(
        archive::try_key(&zip, &key("pw"), &Meter::default()).expect("checked"),
        "the smallest files open"
    );
    let change = || Password::Change {
        old: key("pw"),
        new: key("new"),
    };
    for (password, doing) in [
        (Password::Remove(key("pw")), "remove the password from"),
        (change(), "change the password of"),
    ] {
        let why = rekey(&zip, password).expect_err("d does not decrypt");
        assert_eq!(
            why,
            format!(
                "Cannot {doing} a.zip: not every file in it decrypts whole with that password, so it was left as it was."
            )
        );
        assert_eq!(std::fs::read(&zip).expect("read"), bytes);
        assert!(temps(&zip).is_empty(), "no temp file was made");
    }
}

/// `zip` with the entry `name` flagged as encrypted in its local header and central directory.
fn flag_encrypted(mut zip: Vec<u8>, name: &str) -> Vec<u8> {
    for (sig, flags, name_at) in [(b"PK\x03\x04", 6, 30), (b"PK\x01\x02", 8, 46)] {
        let mut at = 0;
        while let Some(i) = zip[at..].windows(4).position(|w| w == sig) {
            let e = at + i;
            if zip[e + name_at..].starts_with(name.as_bytes()) {
                zip[e + flags] |= 1;
            }
            at = e + 4;
        }
    }
    zip
}

#[test]
fn remove_password_refuses_a_zip_holding_a_link_even_one_flagged_encrypted() {
    let dir = fresh(&[("a.txt", b"alpha")]);
    std::os::unix::fs::symlink("a.txt", dir.join("src/link")).expect("symlink");
    let zip = locked_zip_of(&dir, &["a.txt", "link"], "pw");
    for flagged in [false, true] {
        if flagged {
            let bytes = flag_encrypted(std::fs::read(&zip).expect("read"), "link");
            std::fs::write(&zip, bytes).expect("write");
        }
        let before = std::fs::read(&zip).expect("read");
        let said = "Cannot remove the password from a.zip: it holds links or special files, whose password cannot be taken off.";
        assert_eq!(
            zipwrite::refused(&zip, Rekey::Remove).as_deref(),
            Some(said)
        );
        let why = rekey(&zip, Password::Remove(key("pw"))).expect_err("a link");
        assert_eq!(why, said, "flagged {flagged}");
        assert_eq!(std::fs::read(&zip).expect("read"), before);
    }
}

#[test]
fn only_an_encrypted_file_with_bytes_vouches_for_a_password() {
    let dir = fresh(&[("a.txt", b"alpha"), ("e", b"")]);
    let zip = zip_of(&dir, &["a.txt", "e"]);
    let bytes = flag_encrypted(std::fs::read(&zip).expect("read"), "e");
    std::fs::write(&zip, bytes).expect("write");
    assert!(archive::zip_encrypted(&zip));
    assert_eq!(
        zipwrite::refused(&zip, Rekey::Remove).as_deref(),
        Some(
            "Cannot remove the password from a.zip: none of its files with anything in them has a password to check."
        )
    );

    let zip = locked_zip_of(&dir, &["e", "a.txt"], "pw");
    let bytes = flag_encrypted(std::fs::read(&zip).expect("read"), "e");
    std::fs::write(&zip, bytes).expect("write");
    let m = Meter::default();
    for wrong in ["x", "y", "z", "wrong"] {
        assert!(
            !archive::try_key(&zip, &key(wrong), &m).expect("checked"),
            "{wrong} is checked against a.txt, not the empty file"
        );
    }
    assert!(archive::try_key(&zip, &key("pw"), &m).expect("checked"));
}

/// Where the data of the entry `name` starts in `zip`, past its local header.
fn local_data(zip: &[u8], name: &str) -> usize {
    let mut at = 0;
    while let Some(i) = zip[at..].windows(4).position(|w| w == b"PK\x03\x04") {
        let e = at + i;
        let u16_at = |o: usize| usize::from(u16::from_le_bytes([zip[e + o], zip[e + o + 1]]));
        let (n, x) = (u16_at(26), u16_at(28));
        if &zip[e + 30..e + 30 + n] == name.as_bytes() {
            return e + 30 + n + x;
        }
        at = e + 4;
    }
    panic!("{name} is in the zip")
}

#[test]
fn a_password_job_refuses_what_it_cannot_do_before_any_password_is_asked() {
    let dir = fresh(&[("a.txt", b"a"), ("e", b"")]);
    let plain = zip_of(&dir, &["a.txt"]);
    let why = |zip: &Path, rekey: Rekey| zipwrite::refused(zip, rekey);
    assert_eq!(why(&plain, Rekey::Add), None);
    let link = dir.join("link.zip");
    std::os::unix::fs::symlink(&plain, &link).expect("symlink");
    assert_eq!(
        why(&link, Rekey::Add).as_deref(),
        Some("Cannot add a password to link.zip: it is a link, or not a file of yours.")
    );
    let cut = dir.join("cut.zip");
    std::fs::write(&cut, b"PK\x03\x04 and no central directory").expect("write");
    assert_eq!(
        why(&cut, Rekey::Add).as_deref(),
        Some("Cannot add a password to cut.zip: the list of what it holds could not be read.")
    );
    assert_eq!(
        why(&plain, Rekey::Remove).as_deref(),
        Some("Cannot remove the password from a.zip: it has no password.")
    );
    assert_eq!(
        why(&plain, Rekey::Change).as_deref(),
        Some("Cannot change the password of a.zip: it has no password.")
    );
    let other = dir.join("backup.zip");
    std::fs::hard_link(&plain, &other).expect("link");
    assert_eq!(
        why(&plain, Rekey::Add).as_deref(),
        Some(
            "Cannot add a password to a.zip: it has other links to it, which would keep it without a password."
        )
    );
    std::fs::remove_file(&other).expect("remove");

    let empty = dir.join("empty.zip");
    std::fs::write(&empty, zipwrite::EMPTY_ZIP).expect("write");
    assert_eq!(
        why(&empty, Rekey::Add).as_deref(),
        Some(
            "Cannot add a password to empty.zip: it holds no files with anything in them for a password to protect."
        )
    );
    std::os::unix::fs::symlink("a.txt", dir.join("src/link")).expect("symlink");
    let linked = zip_of(&dir, &["a.txt", "link"]);
    assert_eq!(
        why(&linked, Rekey::Add).as_deref(),
        Some(
            "Cannot add a password to a.zip: it holds links or special files, which a password cannot protect."
        )
    );

    let locked = locked_zip_of(&dir, &["a.txt", "e"], "pw");
    assert_eq!(
        why(&locked, Rekey::Add).as_deref(),
        Some("Cannot add a password to a.zip: it already has a password.")
    );
    assert_eq!(why(&locked, Rekey::Remove), None);
    assert_eq!(why(&locked, Rekey::Change), None);
    let other = dir.join("backup.zip");
    std::fs::hard_link(&locked, &other).expect("link");
    assert_eq!(
        why(&locked, Rekey::Remove).as_deref(),
        Some(
            "Cannot remove the password from a.zip: it has other links to it, which would keep the old password."
        )
    );
    let before = std::fs::read(&locked).expect("read");
    let why = rekey(&locked, Password::Remove(key("pw"))).expect_err("linked");
    assert!(why.ends_with("which would keep the old password."), "{why}");
    assert_eq!(std::fs::read(&locked).expect("read"), before);
    assert_eq!(std::fs::read(&other).expect("read"), before);
}

#[test]
fn change_password_refuses_a_zip_only_some_of_whose_files_have_one() {
    let dir = fresh(&[("a.txt", b"alpha"), ("b.txt", b"beta")]);
    let zip = locked_zip_of(&dir, &["a.txt", "b.txt"], "pw");
    let mut bytes = std::fs::read(&zip).expect("read");
    // b.txt's records lose the encryption flag; the reason reads off the central directory.
    let central = bytes
        .windows(4)
        .position(|w| w == b"PK\x01\x02")
        .expect("central");
    let b = central
        + bytes[central..]
            .windows(5)
            .position(|w| w == b"b.txt")
            .expect("b.txt")
        - 46;
    bytes[b + 8] &= !1;
    std::fs::write(&zip, &bytes).expect("write");
    assert_eq!(
        zipwrite::refused(&zip, Rekey::Change).as_deref(),
        Some(
            "Cannot change the password of a.zip: only some of its files have a password. Remove it, then add one."
        )
    );
}
