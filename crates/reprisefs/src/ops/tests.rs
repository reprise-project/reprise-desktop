use super::at::{c_name, c_path, cwd, rename_free_by};
use super::fileio::{LinkRefused, create_temp_named, save_error, write_in_place};
use super::mounts::mount_under;
use super::put::{
    FAIL_KEEP_ASIDE, FAIL_LOOK, FAIL_PUT_BACK, FAIL_SWAP_BACK, PLAIN_RENAME, PlainRename, REBORN,
    Replace, Swap, preflight_merge, refuse_read_only_folders, refuse_stuck_original,
};
use super::*;
use crate::flock::tests::{Share, on_share};
use crate::progress::{Decision, Meter, asking_entries, metered};
use crate::replace::{Replacing, Seen};
use crate::testfs::dead;
use reprisebus::testbus::mkfifo;
use reprisebus::testsession::TestDir as _;
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::sync::atomic::{AtomicBool, Ordering};

/// [`super::put_in_until`] over what is gone for good once replaced.
#[allow(clippy::too_many_arguments)]
fn put_in_until(
    src: &Path,
    display_name: &str,
    is_app: bool,
    tell: Option<&str>,
    dir: &Path,
    op: DropOp,
    existing: &[String],
    shortcut: &dyn Fn(&str) -> Option<String>,
    replace: Option<&Replacing>,
    with: Option<&Path>,
    stop: &AtomicBool,
) -> Result<Landing, Unlanded> {
    let over = replace.map(Replacing::for_good);
    super::put_in_until(
        src,
        display_name,
        is_app,
        tell,
        &super::Target::of(dir).open()?,
        op,
        existing,
        shortcut,
        over.as_ref(),
        None,
        with,
        stop,
    )
}

/// [`super::put::replace_file`] over a file that is gone for good.
fn replace_file(
    src: &Path,
    dest: &Path,
    from: &fs::Metadata,
    link: Option<&links::Link>,
    moving: bool,
    expect: (u64, u64),
    stop: &AtomicBool,
) -> Result<(Swap, LeftOut), PutError> {
    let there = Replace {
        dest,
        shown: dest,
        expect,
        asked: None,
        gone: true,
        settled: false,
        bins: None,
        any_size: false,
        most: None,
    };
    let over = &mut Over::default();
    super::put::replace_file(src, &there, from, link, moving, stop, over)
}

/// A Yes on the prompt for what `seen` saw, with no file inside a merge answered.
fn yes(seen: Option<Seen>) -> Option<Replacing> {
    seen.map(|seen| Replacing { seen, files: BTreeMap::new(), ..Default::default() })
}

/// A Yes to All on the prompt for folder `dest` with `src` merging into it.
fn yes_all(src: &Path, dest: &Path) -> Option<Replacing> {
    Some(Replacing {
        seen: Seen::of(dest)?,
        files: merge_clashes(src, dest, false).into_iter().collect(),
        ..Default::default()
    })
}

#[test]
fn read_and_open_regular_refuse_a_fifo_a_folder_and_a_file_over_the_cap() {
    let t = tempfile::tempdir().unwrap();
    let fifo = t.path().join("fifo");
    mkfifo(&fifo);
    let kind = |p: &Path, max| read_regular(p, max).unwrap_err().kind();
    assert_eq!(kind(&fifo, 10), io::ErrorKind::InvalidInput);
    assert_eq!(kind(t.path(), 10), io::ErrorKind::InvalidInput);
    let opened = open_regular(&fifo).unwrap_err().kind();
    assert_eq!(opened, io::ErrorKind::InvalidInput);
    let file = t.file("f", "0123456789");
    assert_eq!(kind(&file, 9), io::ErrorKind::FileTooLarge);
    assert_eq!(read_regular(&file, 10).unwrap(), b"0123456789");
}

#[test]
fn a_file_replaced_on_its_server_opens_at_the_first_try() {
    let t = tempfile::tempdir().unwrap();
    let file = t.file("a.txt", "old");
    on_share(t.path(), Share::Numbered);
    for (open, text) in [(open_regular as fn(&Path) -> _, "one"), (open_regular_nofollow, "two")] {
        let (theirs, name) = (t.file("theirs", text), file.clone());
        let put = dead::during("reopen", &file, move || fs::rename(theirs, name).unwrap());
        assert_eq!(read_opened(&open(&file).unwrap(), 10).unwrap(), text.as_bytes());
        put.join().unwrap();
    }
}

#[test]
fn an_open_with_its_stat_tells_the_file_a_link_leads_to_and_the_link_where_nothing_opens() {
    let t = tempfile::tempdir().unwrap();
    let at = |name: &str| t.path().join(name);
    fs::write(at("file"), "text").unwrap();
    mkfifo(&at("fifo"));
    std::os::unix::fs::symlink("file", at("link")).unwrap();
    std::os::unix::fs::symlink("gone", at("loose")).unwrap();
    for (name, opens, tells) in [
        ("file", true, Some("file")),
        ("link", true, Some("file")),
        ("fifo", false, Some("fifo")),
        ("loose", false, Some("loose")),
        ("gone", false, None),
    ] {
        let (file, stat) = open_regular_stat(&at(name));
        assert_eq!(file.is_ok(), opens, "{name}");
        let ino = |name| fs::symlink_metadata(at(name)).unwrap().ino();
        assert_eq!(stat.map(|m| m.ino()), tells.map(ino), "{name}");
    }
}

#[test]
fn a_folder_lists_a_name_in_another_case_only_where_none_is_equal() {
    let t = tempfile::tempdir().unwrap();
    let ino = |path: &Path| fs::metadata(path).unwrap().ino();
    let listed = |name: &str| super::fileio::listed_ino(&t.path().join(name)).unwrap();
    let old = t.file("Old.zip", "a");
    assert_eq!((listed("old.zip"), listed("other.zip")), (Some(ino(&old)), None));
    let equal = t.file("old.zip", "b");
    // One of the others comes first in the listing, whichever way it goes.
    t.file("OLD.zip", "c");
    assert_eq!(listed("old.zip"), Some(ino(&equal)));
}

#[test]
fn a_save_replaces_the_file_that_one_open_here_hides_unless_another_came_since() {
    let t = tempfile::tempdir().unwrap();
    let file = t.file("a.txt", "old");
    on_share(t.path(), Share::Numbered);
    let _viewer = fs::File::open(&file).unwrap();
    let put = |text| fs::rename(t.file("theirs", text), &file).unwrap();
    put("new");
    let there = stat_there(&file).unwrap().unwrap();
    let save = |listed| super::write_document(&file, Some(&there), listed, b"ours");
    let seen = listed_other(&file, &there);
    put("newer");
    assert_eq!(save(seen).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    assert_eq!(fs::read_to_string(&file).unwrap(), "newer");
    save(listed_other(&file, &there)).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "ours");
}

#[test]
fn an_smb_share_lists_the_file_that_another_computer_put_behind_one_open_here() {
    for (share, open_here, saved, locked, told) in [
        (Some(Share::Numbered), true, true, false, true),
        (Some(Share::Numbered), true, true, true, true),
        (Some(Share::Numbered), true, false, false, false),
        (Some(Share::Unnumbered), true, true, false, false),
        // It lists an old file until something changes in the folder from here.
        (Some(Share::Stale(1)), false, false, false, false),
        (None, true, true, false, false),
    ] {
        let t = tempfile::tempdir().unwrap();
        let (file, link) = (t.file("share/a.txt", "old"), t.path().join("link"));
        std::os::unix::fs::symlink(&file, &link).unwrap();
        let folder = file.parent().unwrap();
        if let Some(share) = share {
            on_share(folder, share);
        }
        let _viewer = open_here.then(|| fs::File::open(&file).unwrap());
        if saved {
            fs::rename(t.file("share/theirs", "new"), &file).unwrap();
        }
        fs::File::open(folder).unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
        let theirs = fs::metadata(&file).unwrap().ino();
        let mode = |mode| fs::set_permissions(folder, fs::Permissions::from_mode(mode)).unwrap();
        mode(if locked { 0o555 } else { 0o755 });
        for path in [&file, &link] {
            let there = stat_there(path).unwrap().unwrap();
            let case = format!("{share:?} {open_here} {saved} {locked} {}", path.display());
            assert_eq!(listed_other(path, &there), told.then_some(theirs), "{case}");
            fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
            let read = super::read_there(path, Some(&there), 9);
            assert_eq!(matches!(read, Ok(None)), told, "{case}: {read:?}");
        }
        mode(0o755);
    }
}

#[test]
fn read_regular_nofollow_refuses_a_link_and_reads_a_file() {
    let t = tempfile::tempdir().unwrap();
    let file = t.file("f", "text");
    let link = t.path().join("link");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    assert!(read_regular_nofollow(&link, 10).is_err());
    assert_eq!(read_regular_nofollow(&file, 10).unwrap(), b"text");
    assert_eq!(read_regular_nofollow(&file, 3).unwrap_err().kind(), io::ErrorKind::FileTooLarge);
}

#[test]
fn create_new_numbered_skips_a_planted_symlink_and_a_taken_name() {
    let t = tempfile::tempdir().unwrap();
    let victim = t.file("victim", "keep");
    std::os::unix::fs::symlink(&victim, t.path().join("Shot.png")).unwrap();
    t.file("Shot (2).png", "older");
    let (mut f, path) = create_new_numbered(t.path(), "Shot.png").unwrap();
    io::Write::write_all(&mut f, b"new").unwrap();
    assert_eq!(path, t.path().join("Shot (3).png"));
    assert_eq!(fs::read_to_string(&victim).unwrap(), "keep");
    assert_eq!(fs::read_to_string(t.path().join("Shot (2).png")).unwrap(), "older");
    assert_eq!(fs::read_to_string(&path).unwrap(), "new");
}

#[test]
fn a_temp_file_never_opens_what_a_planted_link_at_its_name_leads_to() {
    let t = tempfile::tempdir().unwrap();
    let victim = t.file("victim", "keep");
    let names = [".a.1.tmp", ".a.2.tmp"].map(|n| t.path().join(n));
    std::os::unix::fs::symlink(&victim, &names[0]).unwrap();
    let (mut f, made) = create_temp_named(names.clone().into_iter(), None).unwrap();
    io::Write::write_all(&mut f, b"new").unwrap();
    assert_eq!(made, names[1]);
    assert_eq!(fs::read_to_string(&victim).unwrap(), "keep");
}

#[test]
fn unique_path_numbers_a_name_whose_last_dot_is_not_an_extension() {
    let t = tempfile::tempdir().unwrap();
    t.file("Mr. Smith", "");
    t.file("a.txt", "");
    assert_eq!(unique_path(t.path(), "Mr. Smith"), t.path().join("Mr. Smith (2)"));
    assert_eq!(unique_path(t.path(), "a.txt"), t.path().join("a (2).txt"));
    assert_eq!(unique_path(t.path(), "b.txt"), t.path().join("b.txt"));
}

#[test]
fn shell_quote_wraps_in_single_quotes_and_escapes_them() {
    assert_eq!(shell_quote("plain"), "'plain'");
    assert_eq!(shell_quote("it's"), "'it'\\''s'");
    assert_eq!(shell_quote(""), "''");
}

#[test]
fn shell_paths_quote_only_paths_a_shell_would_split_or_expand() {
    let paths = [
        Path::new("/home/u/notes-2.txt"),
        Path::new("/home/u/Café/été.txt"),
        Path::new("/home/u/My Documents/a.txt"),
        Path::new("/home/u/a&b(1).txt"),
        Path::new("/home/u/it's"),
        Path::new("/home/u/say \"$HOME\" `x`"),
        Path::new("/home/u/x!!"),
        Path::new("/home/u/*.c"),
    ];
    assert_eq!(
        shell_paths(paths),
        [
            "/home/u/notes-2.txt",
            "/home/u/Café/été.txt",
            "'/home/u/My Documents/a.txt'",
            "'/home/u/a&b(1).txt'",
            "'/home/u/it'\\''s'",
            "'/home/u/say \"$HOME\" `x`'",
            "'/home/u/x!!'",
            "'/home/u/*.c'",
        ]
        .join(" ")
    );
    assert_eq!(shell_paths([Path::new("/home/u/a\u{a0}b")]), "'/home/u/a\u{a0}b'");
    assert_eq!(shell_paths(std::iter::empty()), "");
}

#[test]
fn shell_paths_escape_control_characters_and_backslashes_inside_dollar_quotes() {
    assert_eq!(shell_paths([Path::new("/tmp/a\n$b")]), "$'/tmp/a\\012$b'");
    assert_eq!(shell_paths([Path::new("/tmp/\x1b[31m it's!")]), "$'/tmp/\\033[31m it\\047s\\041'");
    assert_eq!(shell_paths([Path::new("/tmp/csi\u{9b}2J")]), "$'/tmp/csi\\302\\2332J'");
    assert_eq!(
        shell_paths([Path::new("/tmp/a\\';id #")]),
        "$'/tmp/a\\134\\047;id #'",
        "no backslash is left for fish to read as escaping the quote"
    );
}

#[test]
fn shell_paths_reach_a_shell_as_one_literal_argument_each() {
    let names = [
        "a\n$b",
        "x!!",
        "it's",
        "\x1b[0m\r",
        "\u{9b}c",
        "a\\';id #",
        "say \"$HOME\" `x` \\",
        "\u{1}7",
        "plain",
        "a b",
    ];
    let paths: Vec<std::path::PathBuf> = names.iter().map(|n| Path::new("/t").join(n)).collect();
    let line = shell_paths(paths.iter().map(|p| p.as_path()));
    assert!(!line.contains('\n'), "{line:?}");
    let out = std::process::Command::new("bash")
        .args(["-c", &format!("printf '%s\\0' {line}")])
        .output()
        .unwrap();
    let got: Vec<&[u8]> = out.stdout.split(|b| *b == 0).filter(|w| !w.is_empty()).collect();
    let want: Vec<Vec<u8>> =
        paths.iter().map(|p| p.to_string_lossy().into_owned().into_bytes()).collect();
    assert_eq!(got, want);
}

#[test]
fn zip_members_keep_a_name_that_is_not_utf8() {
    use std::ffi::OsStr;
    let path = Path::new(OsStr::from_bytes(b"/d/\xff dir/a\xff.txt"));
    let paths = [path.to_path_buf()];
    let (dir, names) = members(&paths);
    assert_eq!(dir.as_os_str(), OsStr::from_bytes(b"/d/\xff dir"));
    assert_eq!(names, [OsStr::from_bytes(b"a\xff.txt")]);
}

#[test]
fn a_move_takes_a_listed_name_off_the_old_list_only() {
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    a.file("x.txt", "1");
    a.file("y.txt", "2");
    a.file(".hidden", "x.txt\ny.txt\n");
    let sc = |_: &str| Some(String::new());
    put_in(&a.join("y.txt"), "y.txt", false, &b, DropOp::Copy, &[], &sc).unwrap();
    put_in(&a.join("x.txt"), "x.txt", false, &b, DropOp::Move, &[], &sc).unwrap();
    assert_eq!(fs::read_to_string(a.join(".hidden")).unwrap(), "y.txt\n");
    assert!(!b.join(".hidden").exists());
}

#[test]
fn put_in_moves_copies_and_names_a_copy_in_the_same_folder() {
    let t = tempfile::tempdir().unwrap();
    let a = t.path().join("a");
    let b = t.path().join("b");
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    a.file("x.txt", "1");
    let sc = |_: &str| Some(String::new());
    assert_eq!(
        put_in(&a.join("x.txt"), "x.txt", false, &b, DropOp::Move, &[], &sc).unwrap(),
        "x.txt"
    );
    assert!(b.join("x.txt").exists() && !a.join("x.txt").exists());
    let name =
        put_in(&b.join("x.txt"), "x.txt", false, &b, DropOp::Copy, &["x.txt".into()], &sc).unwrap();
    assert_eq!(name, "Copy of x.txt");
    assert!(b.join("Copy of x.txt").exists());
}

#[test]
fn put_in_keeps_a_non_utf8_name() {
    let t = tempfile::tempdir().unwrap();
    let (a, b, c) = (t.path().join("a"), t.path().join("b"), t.path().join("c"));
    for d in [&a, &b, &c] {
        fs::create_dir(d).unwrap();
    }
    let name = std::ffi::OsStr::from_bytes(b"caf\xe9.txt");
    fs::write(a.join(name), "hi").unwrap();
    let sc = |_: &str| None;

    let moved = put_in(&a.join(name), "caf\u{fffd}.txt", false, &b, DropOp::Move, &[], &sc);
    assert_eq!(moved.unwrap(), name);
    assert!(b.join(name).is_file());

    let copied = put_in(&b.join(name), "caf\u{fffd}.txt", false, &c, DropOp::Copy, &[], &sc);
    assert_eq!(copied.unwrap(), name);
    assert!(c.join(name).is_file());

    fs::write(b.join(name), "again").unwrap();
    let again = put_in_with(
        &b.join(name),
        "caf\u{fffd}.txt",
        false,
        &c,
        DropOp::Copy,
        &[],
        &sc,
        yes(Seen::of(&c.join(name))).as_ref(),
    );
    assert_eq!(again.unwrap(), name);
    assert_eq!(fs::read_to_string(c.join(name)).unwrap(), "again");
}

#[test]
fn put_in_shortcut_writes_the_callers_text() {
    let t = tempfile::tempdir().unwrap();
    t.file("doc.txt", "");
    let name = put_in(
        &t.path().join("doc.txt"),
        "doc.txt",
        false,
        t.path(),
        DropOp::Shortcut,
        &[],
        &|n| Some(format!("[Desktop Entry]\nName={n}\n")),
    )
    .unwrap();
    assert_eq!(name, "Shortcut to doc.txt.desktop");
    assert_eq!(
        fs::read_to_string(t.path().join("Shortcut to doc.txt.desktop")).unwrap(),
        "[Desktop Entry]\nName=Shortcut to doc.txt\n"
    );
}

#[test]
fn put_in_refuses_a_destination_inside_the_source() {
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("Reports");
    let deep = src.join("2005").join("Q1");
    fs::create_dir_all(&deep).unwrap();
    src.file("x.txt", "1");
    let sc = |_: &str| Some(String::new());
    let before = fs::read_dir(&src).unwrap().count();

    for dir in [src.clone(), deep.clone(), src.join("2005").join("..").join("2005")] {
        for op in [DropOp::Copy, DropOp::Move] {
            let err = put_in(&src, "Reports", false, &dir, op, &[], &sc).unwrap_err();
            assert!(matches!(err, PutError::Subfolder), "{dir:?} {op:?}");
            assert_eq!(
                err.to_string(),
                "The destination folder is a subfolder of the source folder."
            );
        }
    }
    assert_eq!(fs::read_dir(&src).unwrap().count(), before);
    assert!(fs::read_dir(&deep).unwrap().next().is_none());

    // A folder copied beside itself is not its own subfolder.
    let away = t.folder("elsewhere");
    assert_eq!(put_in(&src, "Reports", false, &away, DropOp::Copy, &[], &sc).unwrap(), "Reports");
    assert!(away.join("Reports").join("x.txt").exists());
    assert!(
        put_in(&src, "Reports", false, &src, DropOp::Shortcut, &[], &|n| {
            Some(format!("[Desktop Entry]\nName={n}\n"))
        })
        .is_ok()
    );
}

#[test]
fn a_link_to_a_folder_goes_into_its_target_but_the_folder_does_not() {
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("Reports");
    let deep = src.folder("2005");
    let link = t.path().join("Link");
    std::os::unix::fs::symlink(&src, &link).unwrap();
    let sc = |_: &str| Some(String::new());

    assert_eq!(put_in(&link, "Link", false, &src, DropOp::Copy, &[], &sc).unwrap(), "Link");
    assert_eq!(fs::read_link(src.join("Link")).unwrap(), src);
    for dir in [link.clone(), link.join("2005")] {
        let err = put_in(&src, "Reports", false, &dir, DropOp::Move, &[], &sc).unwrap_err();
        assert!(matches!(err, PutError::Subfolder), "{dir:?}: {err}");
    }
    assert!(src.is_dir());

    assert_eq!(put_in(&link, "Link", false, &deep, DropOp::Move, &[], &sc).unwrap(), "Link");
    assert_eq!(fs::read_link(deep.join("Link")).unwrap(), src);
    assert!(fs::symlink_metadata(&link).is_err());
}

#[test]
fn put_in_refuses_a_move_into_the_same_folder() {
    let t = tempfile::tempdir().unwrap();
    t.file("x.txt", "1");
    let sc = |_: &str| None;
    let e = put_in(
        &t.path().join("x.txt"),
        "x.txt",
        false,
        t.path(),
        DropOp::Move,
        &["x.txt".into()],
        &sc,
    )
    .unwrap_err();
    assert!(matches!(e, PutError::SameFolder));
    assert_eq!(fs::read_dir(t.path()).unwrap().count(), 1);
}

#[test]
fn put_in_numbers_past_an_existing_name() {
    let t = tempfile::tempdir().unwrap();
    let a = t.path().join("a");
    let b = t.path().join("b");
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    a.file("x.txt", "source");
    b.file("x.txt", "destination");
    let sc = |_: &str| Some(String::new());

    let put = |op| put_in(&a.join("x.txt"), "x.txt", false, &b, op, &[], &sc).unwrap();
    assert_eq!(put(DropOp::Copy), "x (2).txt");
    assert_eq!(put(DropOp::Move), "x (3).txt");
    assert_eq!(fs::read_to_string(b.join("x.txt")).unwrap(), "destination");
    assert_eq!(fs::read_to_string(b.join("x (3).txt")).unwrap(), "source");
    assert!(!a.join("x.txt").exists());
}

#[test]
fn put_in_with_replace_overwrites_a_file_by_copy_and_by_move() {
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    a.file("x.txt", "source");
    b.file("x.txt", "destination");
    let sc = |_: &str| None;
    let put = |op| {
        put_in_with(
            &a.join("x.txt"),
            "x.txt",
            false,
            &b,
            op,
            &[],
            &sc,
            yes(Seen::of(&b.join("x.txt"))).as_ref(),
        )
    };

    assert_eq!(put(DropOp::Copy).unwrap(), "x.txt");
    assert_eq!(fs::read_to_string(b.join("x.txt")).unwrap(), "source");
    assert!(a.join("x.txt").exists(), "a copy keeps its source");

    b.file("x.txt", "destination");
    assert_eq!(put(DropOp::Move).unwrap(), "x.txt");
    assert_eq!(fs::read_to_string(b.join("x.txt")).unwrap(), "source");
    assert!(!a.join("x.txt").exists(), "a move takes its source");
    assert_eq!(fs::read_dir(&b).unwrap().count(), 1, "no .part file left");
}

#[test]
fn put_in_with_replace_merges_a_folder() {
    let t = tempfile::tempdir().unwrap();
    let (src, dest) = (t.path().join("src/Reports"), t.path().join("dest"));
    fs::create_dir_all(src.join("q1")).unwrap();
    fs::create_dir_all(dest.join("Reports/q1")).unwrap();
    src.file("same.txt", "new");
    src.file("q1/deep.txt", "new deep");
    src.file("mine.txt", "mine");
    dest.file("Reports/same.txt", "old");
    dest.file("Reports/q1/deep.txt", "old deep");
    dest.file("Reports/theirs.txt", "theirs");
    let sc = |_: &str| None;
    let put = |op| {
        put_in_with(
            &src,
            "Reports",
            false,
            &dest,
            op,
            &[],
            &sc,
            yes_all(&src, &dest.join("Reports")).as_ref(),
        )
    };

    assert_eq!(put(DropOp::Copy).unwrap(), "Reports");
    let read = |p: &str| fs::read_to_string(dest.join("Reports").join(p)).unwrap();
    assert_eq!(read("same.txt"), "new");
    assert_eq!(read("q1/deep.txt"), "new deep");
    assert_eq!(read("mine.txt"), "mine");
    assert_eq!(read("theirs.txt"), "theirs");
    assert!(src.join("same.txt").exists(), "a copy keeps its source");

    dest.file("Reports/same.txt", "old");
    assert_eq!(put(DropOp::Move).unwrap(), "Reports");
    assert_eq!(read("same.txt"), "new");
    assert_eq!(read("theirs.txt"), "theirs");
    assert!(!src.exists(), "a moved folder is removed once merged");
}

#[test]
fn a_merge_puts_a_file_answered_keep_both_beside_the_one_there() {
    for op in [DropOp::Copy, DropOp::Move] {
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src/Reports"), t.path().join("dest"));
        fs::create_dir_all(src.join("q1")).unwrap();
        fs::create_dir_all(dest.join("Reports/q1")).unwrap();
        src.file("q1/a.txt", "new");
        dest.file("Reports/q1/a.txt", "old");
        dest.file("Reports/q1/a (2).txt", "taken");
        let over = Replacing {
            seen: Seen::of(&dest.join("Reports")).unwrap(),
            files: BTreeMap::new(),
            beside: [PathBuf::from("q1/a.txt")].into(),
            ..Replacing::default()
        };
        let sc = |_: &str| None;
        let put = put_in_with(&src, "Reports", false, &dest, op, &[], &sc, Some(&over));
        assert_eq!(put.unwrap(), "Reports", "{op:?}");
        let read = |p: &str| fs::read_to_string(dest.join("Reports/q1").join(p)).unwrap();
        assert_eq!(read("a.txt"), "old", "{op:?}: the file there stays");
        assert_eq!(read("a (2).txt"), "taken", "{op:?}");
        assert_eq!(read("a (3).txt"), "new", "{op:?}: the one coming in lands beside");
        assert_eq!(src.exists(), op == DropOp::Copy, "{op:?}: a move empties the source");
    }
}

#[test]
fn a_merge_replaces_only_the_files_answered_yes() {
    // A file that changed or came after the prompt counts as not answered.
    let t = tempfile::tempdir().unwrap();
    let (src, dest) = (t.path().join("src/R"), t.path().join("dest"));
    for op in [DropOp::Copy, DropOp::Move] {
        fs::create_dir_all(src.join("q1")).unwrap();
        fs::create_dir_all(dest.join("R/q1")).unwrap();
        for (name, new, old) in [
            ("yes.txt", "new", "old"),
            ("renumbered.txt", "new", "old"),
            ("q1/no.txt", "new", "old"),
            ("changed.txt", "new", "old"),
            ("q1/late.txt", "new", "late"),
        ] {
            fs::write(src.join(name), new).unwrap();
            fs::write(dest.join("R").join(name), old).unwrap();
        }
        src.file("mine.txt", "mine");
        let seen = |n: &str| Seen::of(&dest.join("R").join(n)).unwrap();
        let answered = Replacing {
            seen: Seen::of(&dest.join("R")).unwrap(),
            files: [
                (PathBuf::from("yes.txt"), seen("yes.txt")),
                (PathBuf::from("renumbered.txt"), seen("renumbered.txt").renumbered()),
                (PathBuf::from("changed.txt"), seen("changed.txt")),
            ]
            .into_iter()
            .collect(),
            skipped: [PathBuf::from("q1/no.txt")].into(),
            ..Default::default()
        };
        dest.file("R/changed.txt", "changed since");
        let sc = |_: &str| None;
        let never = AtomicBool::new(false);
        let id = crate::undo::file_id(&src).unwrap();
        let landed = put_in_until(
            &src,
            "R",
            false,
            None,
            &dest,
            op,
            &[],
            &sc,
            Some(&answered),
            None,
            &never,
        )
        .unwrap();
        assert_eq!(landed.name, "R", "{op:?}");
        let stayed = match op {
            DropOp::Move => Stayed::Part(id),
            _ => Stayed::Nothing,
        };
        assert_eq!(landed.left.stayed, stayed, "{op:?}");
        let named: Vec<_> =
            (landed.left.named.iter()).map(|l| (l.path.to_str().unwrap(), l.why.clone())).collect();
        let told = [("changed.txt", Why::Kept), ("q1/late.txt", Why::Taken)];
        assert_eq!(named, told, "{op:?}");
        let read = |p: &str| fs::read_to_string(dest.join("R").join(p)).unwrap();
        assert_eq!(read("q1/late.txt"), "late", "{op:?}");
        assert_eq!(read("yes.txt"), "new", "{op:?}");
        assert_eq!(read("renumbered.txt"), "new", "{op:?}");
        assert_eq!(read("q1/no.txt"), "old", "{op:?}");
        assert_eq!(read("changed.txt"), "changed since", "{op:?}");
        assert_eq!(read("mine.txt"), "mine", "{op:?}");
        let kept = |p: &str| src.join(p).exists();
        assert!(kept("q1/no.txt"), "{op:?}");
        assert!(kept("changed.txt"), "{op:?}");
        assert_eq!(kept("yes.txt"), op == DropOp::Copy, "{op:?}");
        fs::remove_dir_all(&dest).unwrap();
    }
}

#[test]
fn put_in_with_replace_numbers_a_file_onto_a_folder() {
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    fs::create_dir_all(a.join("Reports")).unwrap();
    fs::create_dir_all(b.join("x.txt")).unwrap();
    a.file("x.txt", "file");
    b.file("Reports", "file");
    let sc = |_: &str| None;
    let put = |name: &str, op| {
        put_in_with(
            &a.join(name),
            name,
            false,
            &b,
            op,
            &[],
            &sc,
            yes(Seen::of(&b.join(name))).as_ref(),
        )
    };
    assert_eq!(put("x.txt", DropOp::Copy).unwrap(), "x (2).txt");
    assert_eq!(put("Reports", DropOp::Move).unwrap(), "Reports (2)");
    assert!(b.join("x.txt").is_dir() && b.join("Reports").is_file());
    assert!(b.join("Reports (2)").is_dir() && !a.join("Reports").exists());
}

#[test]
fn a_folder_kept_beside_another_numbers_its_whole_name() {
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    fs::create_dir_all(a.join("photos.2024")).unwrap();
    fs::create_dir_all(b.join("photos.2024")).unwrap();
    a.file("x.txt", "a");
    b.file("x.txt", "b");
    let sc = |_: &str| None;
    let put = |name: &str, op| put_in_with(&a.join(name), name, false, &b, op, &[], &sc, None);
    assert_eq!(put("photos.2024", DropOp::Copy).unwrap(), "photos.2024 (2)");
    assert_eq!(put("photos.2024", DropOp::Move).unwrap(), "photos.2024 (3)");
    assert_eq!(put("x.txt", DropOp::Copy).unwrap(), "x (2).txt");
    fs::create_dir(a.join("photos.2024")).unwrap();
    let latin1 = std::ffi::OsStr::from_bytes(b"caf\xe9.txt");
    fs::write(a.join(latin1), "a").unwrap();
    let beside =
        |name: &OsStr| put_in(&a.join(name), "", false, &a, DropOp::Copy, &[], &sc).unwrap();
    assert_eq!(beside("photos.2024".as_ref()), "Copy of photos.2024");
    assert_eq!(beside("photos.2024".as_ref()), "Copy of photos.2024 (2)");
    assert_eq!(beside("x.txt".as_ref()), "Copy of x.txt");
    assert_eq!(beside("x.txt".as_ref()), "Copy of x (2).txt");
    assert_eq!(beside(latin1).as_bytes(), b"Copy of caf\xe9.txt");
}

#[test]
fn a_merge_with_a_kind_mismatch_inside_changes_nothing() {
    let t = tempfile::tempdir().unwrap();
    let (src, dest) = (t.path().join("src/Reports"), t.path().join("dest"));
    fs::create_dir_all(src.join("q1")).unwrap();
    fs::create_dir_all(dest.join("Reports/q1/deep")).unwrap();
    src.file("same.txt", "new");
    dest.file("Reports/same.txt", "old");
    src.file("q1/deep", "a file onto a folder");
    let sc = |_: &str| None;
    for op in [DropOp::Copy, DropOp::Move] {
        let err = put_in_with(
            &src,
            "Reports",
            false,
            &dest,
            op,
            &[],
            &sc,
            yes(Seen::of(&dest.join("Reports"))).as_ref(),
        )
        .unwrap_err();
        assert!(err.is_occupied(), "{op:?}: {err}");
        let (_, text) = op.whole_failure("Reports", &err);
        assert!(text.contains("because of 'q1/deep' in it: "), "{text}");
        assert_eq!(fs::read_to_string(dest.join("Reports/same.txt")).unwrap(), "old");
        assert!(src.join("same.txt").exists());
    }
    fs::remove_file(src.join("q1/deep")).unwrap();
    std::os::unix::fs::symlink(t.path(), src.join("q1/deep")).unwrap();
    let err = put_in_with(
        &src,
        "Reports",
        false,
        &dest,
        DropOp::Copy,
        &[],
        &sc,
        yes(Seen::of(&dest.join("Reports"))).as_ref(),
    )
    .unwrap_err();
    assert!(err.is_occupied(), "a link onto a folder: {err}");
}

#[test]
fn a_merge_past_the_depth_limit_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let deep = "d/".repeat(MAX_DEPTH + 1);
    let (src, dest) = (t.path().join("src/R"), t.path().join("dest"));
    fs::create_dir_all(src.join(&deep)).unwrap();
    fs::create_dir_all(dest.join("R").join(&deep)).unwrap();
    src.file("top.txt", "new");
    let sc = |_: &str| None;
    let err = put_in_with(
        &src,
        "R",
        false,
        &dest,
        DropOp::Copy,
        &[],
        &sc,
        yes(Seen::of(&dest.join("R"))).as_ref(),
    )
    .unwrap_err();
    assert!(matches!(&err, PutError::Io(e) if e.kind() == io::ErrorKind::InvalidInput));
    assert!(!dest.join("R/top.txt").exists());
}

#[test]
fn a_merge_never_replaces_a_file_with_a_link_to_it() {
    let links: [fn(&Path, &Path) -> io::Result<()>; 2] = [
        |file, link| std::os::unix::fs::symlink(file, link),
        |file, link| fs::hard_link(file, link),
    ];
    let sc = |_: &str| None;
    for (op, link) in
        [DropOp::Copy, DropOp::Move].into_iter().flat_map(|op| links.map(|link| (op, link)))
    {
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src/R"), t.path().join("dest"));
        fs::create_dir_all(src.join("q1")).unwrap();
        dest.file("R/q1/x.txt", "keep");
        src.file("a.txt", "a");
        link(&dest.join("R/q1/x.txt"), &src.join("q1/x.txt")).unwrap();
        let put = |over: Option<Replacing>| {
            let (over, stop) = (over.as_ref(), &AtomicBool::new(false));
            put_in_until(&src, "R", false, None, &dest, op, &[], &sc, over, None, stop)
        };

        // Linked after the question.
        let mut asked = yes(Seen::of(&dest.join("R"))).unwrap();
        let seen = Seen::of(&dest.join("R/q1/x.txt")).unwrap();
        asked.files.insert("q1/x.txt".into(), seen);
        let err = put(Some(asked)).unwrap_err();
        let (_, text) = op.whole_failure("R", &err.error);
        assert!(text.contains("'q1/x.txt' in it: The source and"), "{text}");
        assert!(!dest.join("R/a.txt").exists(), "nothing was merged");

        let all = yes_all(&src, &dest.join("R"));
        assert!(all.as_ref().is_some_and(|r| r.files.is_empty()), "asked");
        let landing = put(all).unwrap();
        assert!(landing.left.is_empty(), "nothing to tell: {op:?}");
        assert_eq!(fs::read_to_string(dest.join("R/a.txt")).unwrap(), "a");
        for side in [&src, &dest.join("R")] {
            let kept = fs::read_to_string(side.join("q1/x.txt")).unwrap();
            assert_eq!(kept, "keep", "{op:?} {}", side.display());
        }
    }
}

#[test]
fn a_stale_answer_numbers_instead_of_replacing() {
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    a.file("x.txt", "mine");
    b.file("x.txt", "asked about");
    let seen = Seen::of(&b.join("x.txt"));
    fs::remove_file(b.join("x.txt")).unwrap();
    b.file("x.txt", "another batch's");
    let sc = |_: &str| None;
    for (op, want) in [(DropOp::Copy, "x (2).txt"), (DropOp::Move, "x (3).txt")] {
        let Landing { name, replaced, .. } = put_in_until(
            &a.join("x.txt"),
            "x.txt",
            false,
            None,
            &b,
            op,
            &[],
            &sc,
            yes(seen).as_ref(),
            None,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!((name.to_str().unwrap(), replaced), (want, false));
    }
    assert_eq!(fs::read_to_string(b.join("x.txt")).unwrap(), "another batch's");
}

#[test]
fn a_merge_with_an_unreadable_folder_changes_nothing() {
    let t = tempfile::tempdir().unwrap();
    let (src, dest) = (t.path().join("src/R"), t.path().join("dest"));
    fs::create_dir_all(src.join("locked")).unwrap();
    fs::create_dir_all(dest.join("R")).unwrap();
    src.file("a.txt", "a");
    src.file("locked/b.txt", "b");
    fs::set_permissions(src.join("locked"), fs::Permissions::from_mode(0o000)).unwrap();
    let sc = |_: &str| None;
    let seen = Seen::of(&dest.join("R"));
    let err = put_in_with(&src, "R", false, &dest, DropOp::Copy, &[], &sc, yes(seen).as_ref());
    fs::set_permissions(src.join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(err, Err(PutError::Io(_))));
    assert!(!dest.join("R/a.txt").exists());
}

#[test]
fn dangling_links_at_the_next_names_are_passed_over() {
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    a.file("x.txt", "new");
    b.file("x.txt", "old");
    std::os::unix::fs::symlink(t.path().join("nowhere"), b.join(super::parts::own())).unwrap();
    std::os::unix::fs::symlink(t.path().join("nowhere"), b.join("x (2).txt")).unwrap();
    let sc = |_: &str| None;
    let seen = Seen::of(&b.join("x.txt"));
    put_in_with(&a.join("x.txt"), "x.txt", false, &b, DropOp::Copy, &[], &sc, yes(seen).as_ref())
        .unwrap();
    assert_eq!(fs::read_to_string(b.join("x.txt")).unwrap(), "new");
    for (op, landed) in [(DropOp::Copy, "x (3).txt"), (DropOp::Move, "x (4).txt")] {
        let name = put_in(&a.join("x.txt"), "x.txt", false, &b, op, &[], &sc).unwrap();
        assert_eq!(name, landed, "{op:?}");
    }
}

#[test]
fn a_move_to_another_drive_refuses_a_fifo_up_front() {
    let t = tempfile::tempdir().unwrap();
    let (src, dest) = (t.path().join("src"), t.path().join("dest"));
    fs::create_dir_all(src.join("only/here")).unwrap();
    fs::create_dir_all(&dest).unwrap();
    mkfifo(&src.join("only/here/pipe"));
    let (go, top) = (AtomicBool::new(false), (&BTreeMap::new(), Path::new("")));
    let err = preflight_merge(&src, Some(&dest), top, true, true, &go).unwrap_err();
    assert!(matches!(&err, PutError::Io(e) if e.kind() == io::ErrorKind::InvalidInput));
    assert!(preflight_merge(&src, Some(&dest), top, true, false, &go).is_ok());
}

#[test]
fn a_changed_target_is_swapped_back_and_numbered() {
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    a.file("x.txt", "new");
    b.file("x.txt", "another job's");
    let asked_about = (0, 0);
    let from = fs::metadata(a.join("x.txt")).unwrap();
    for (moving, want) in [(false, "x (2).txt"), (true, "x (3).txt")] {
        match replace_file(
            &a.join("x.txt"),
            &b.join("x.txt"),
            &from,
            None,
            moving,
            asked_about,
            &AtomicBool::new(false),
        ) {
            Ok((Swap::Numbered(name), _)) => assert_eq!(name, want),
            Ok(_) => panic!("expected to land numbered beside another job's file"),
            Err(e) => panic!("{e}"),
        }
        assert_eq!(fs::read_to_string(b.join("x.txt")).unwrap(), "another job's");
        assert_eq!(fs::read_to_string(b.join(want)).unwrap(), "new");
    }
    assert!(!a.join("x.txt").exists());
    let names: Vec<_> = fs::read_dir(&b).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names.len(), 3, "no temporary file left: {names:?}");
}

#[test]
fn a_failed_swap_back_keeps_both_files() {
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    a.file("x.txt", "new");
    b.file("x.txt", "another job's");
    let from = fs::metadata(a.join("x.txt")).unwrap();
    FAIL_SWAP_BACK.with(|f| f.set(true));
    let swap = replace_file(
        &a.join("x.txt"),
        &b.join("x.txt"),
        &from,
        None,
        false,
        (0, 0),
        &AtomicBool::new(false),
    );
    FAIL_SWAP_BACK.with(|f| f.set(false));
    match swap {
        Ok((Swap::Displaced(aside), _)) => {
            assert_eq!(aside, "x (2).txt");
            assert_eq!(fs::read_to_string(b.join(&aside)).unwrap(), "another job's");
        }
        Ok(_) => panic!("expected the other file moved aside"),
        Err(e) => panic!("{e}"),
    }
    assert_eq!(fs::read_to_string(b.join("x.txt")).unwrap(), "new");
    assert_eq!(fs::read_dir(&b).unwrap().count(), 2, "no temporary file left");
}

/// Copies `a/x.txt` ("new") over `b/x.txt` ("old") while that is `expect`, with the swap back made
/// to fail and the job stopped while the swap was out, after `meanwhile` ran.
fn stopped_in_swap(
    t: &Path,
    expect: Option<(u64, u64)>,
    meanwhile: impl FnOnce(),
) -> Result<Swap, PutError> {
    let (a, b) = (t.join("a"), t.join("b"));
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    a.file("x.txt", "new");
    b.file("x.txt", "old");
    let (src, dest) = (a.join("x.txt"), b.join("x.txt"));
    let expect = expect.unwrap_or_else(|| {
        let m = fs::metadata(&dest).unwrap();
        (m.dev(), m.ino())
    });
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    dead::hold("exchange", &dest);
    let run = {
        let (src, dest, stop) = (src.clone(), dest.clone(), stop.clone());
        std::thread::spawn(move || {
            FAIL_SWAP_BACK.with(|f| f.set(true));
            let from = fs::metadata(&src).unwrap();
            replace_file(&src, &dest, &from, None, false, expect, &stop).map(|(swap, _)| swap)
        })
    };
    dead::reached("exchange", &dest);
    meanwhile();
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    dead::let_go("exchange", &dest);
    run.join().unwrap()
}

#[test]
fn a_stopped_swap_that_cannot_swap_back_moves_the_other_file_to_a_visible_name() {
    for (expect, what) in [(Some((0, 0)), "another file there"), (None, "the replaced file")] {
        let t = tempfile::tempdir().unwrap();
        let b = t.path().join("b");
        match stopped_in_swap(t.path(), expect, || {}) {
            Ok(Swap::Displaced(aside)) => assert_eq!(aside, "x (2).txt", "{what}"),
            Ok(_) => panic!("expected it moved aside: {what}"),
            Err(e) => panic!("{what}: {e}"),
        }
        assert_eq!(fs::read_to_string(b.join("x (2).txt")).unwrap(), "old", "{what}");
        assert_eq!(fs::read_to_string(b.join("x.txt")).unwrap(), "new", "{what}");
        assert_eq!(fs::read_dir(&b).unwrap().count(), 2, "no part left: {what}");
    }
}

#[test]
fn a_stopped_replace_whose_name_was_removed_meanwhile_puts_the_replaced_file_back() {
    let t = tempfile::tempdir().unwrap();
    let b = t.path().join("b");
    let removed = stopped_in_swap(t.path(), None, || fs::remove_file(b.join("x.txt")).unwrap());
    assert!(
        matches!(&removed, Err(PutError::Io(e)) if e.kind() == io::ErrorKind::Interrupted),
        "{:?}",
        removed.err()
    );
    assert_eq!(fs::read_to_string(b.join("x.txt")).unwrap(), "old");
    assert_eq!(fs::read_dir(&b).unwrap().count(), 1, "no part left");
}

#[test]
fn a_swap_back_failure_moves_the_other_file_aside_on_a_second_try() {
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    a.file("x.txt", "new");
    b.file("x.txt", "another job's");
    let from = fs::metadata(a.join("x.txt")).unwrap();
    FAIL_SWAP_BACK.with(|f| f.set(true));
    FAIL_KEEP_ASIDE.set(1);
    let swap = replace_file(
        &a.join("x.txt"),
        &b.join("x.txt"),
        &from,
        None,
        false,
        (0, 0),
        &AtomicBool::new(false),
    );
    FAIL_SWAP_BACK.with(|f| f.set(false));
    match swap {
        Ok((Swap::Displaced(aside), _)) => assert_eq!(aside, "x (2).txt"),
        Ok(_) => panic!("expected the other file moved aside"),
        Err(e) => panic!("{e}"),
    }
    assert_eq!(fs::read_to_string(b.join("x (2).txt")).unwrap(), "another job's");
}

#[test]
fn a_replace_by_move_whose_rename_crosses_mounts_refuses_a_stuck_original_before_the_copy() {
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    a.file("x.txt", "new");
    b.file("x.txt", "old");
    let (src, dest) = (a.join("x.txt"), b.join("x.txt"));
    let m = fs::metadata(&dest).unwrap();
    fs::set_permissions(&a, fs::Permissions::from_mode(0o555)).unwrap();
    let from = fs::metadata(&src).unwrap();
    crate::trash::CROSS_MOUNTS.set(true);
    let replaced =
        replace_file(&src, &dest, &from, None, true, (m.dev(), m.ino()), &AtomicBool::new(false));
    crate::trash::CROSS_MOUNTS.set(false);
    fs::set_permissions(&a, fs::Permissions::from_mode(0o755)).unwrap();
    let Err(PutError::Io(e)) = replaced else {
        panic!("refused before the copy: {:?}", replaced.map(|(_, left)| left));
    };
    assert_eq!(e.kind(), io::ErrorKind::PermissionDenied, "{e}");
    assert_eq!(fs::read_to_string(&dest).unwrap(), "old");
    assert_eq!(fs::read_to_string(&src).unwrap(), "new");
    assert_eq!(names_in(&b), ["x.txt"]);
}

/// Copies or moves `a/x.txt` ("new") over `b/x.txt` ("old") without `RENAME_EXCHANGE`, hard links
/// only when `link`. The plain rename waits for `meanwhile`; `stop_it` stops the job then.
fn plain_replace(
    t: &Path,
    moving: bool,
    link: bool,
    stop_it: bool,
    meanwhile: impl FnOnce(),
) -> Result<Swap, PutError> {
    plain_replace_with(t, moving, link, stop_it, || {}, meanwhile)
}

/// [`plain_replace`], running `seams` first on the thread that replaces.
fn plain_replace_with(
    t: &Path,
    moving: bool,
    link: bool,
    stop_it: bool,
    seams: impl FnOnce() + Send + 'static,
    meanwhile: impl FnOnce(),
) -> Result<Swap, PutError> {
    plain_replace_left(t, moving, link, stop_it, seams, meanwhile).map(|(swap, _)| swap)
}

/// [`plain_replace_with`], with what the move left at its source.
fn plain_replace_left(
    t: &Path,
    moving: bool,
    link: bool,
    stop_it: bool,
    seams: impl FnOnce() + Send + 'static,
    meanwhile: impl FnOnce(),
) -> Result<(Swap, LeftOut), PutError> {
    let (a, b) = (t.join("a"), t.join("b"));
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    a.file("x.txt", "new");
    b.file("x.txt", "old");
    let (src, dest) = (a.join("x.txt"), b.join("x.txt"));
    let m = fs::metadata(&dest).unwrap();
    let expect = (m.dev(), m.ino());
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    dead::hold("rename", &dest);
    let run = {
        let (src, dest, stop) = (src.clone(), dest.clone(), stop.clone());
        std::thread::spawn(move || {
            NO_EXCHANGE.with(|f| f.set(true));
            NO_LINK.with(|f| f.set(!link));
            seams();
            let from = fs::metadata(&src).unwrap();
            replace_file(&src, &dest, &from, None, moving, expect, &stop)
        })
    };
    if !run.is_finished() {
        let reached = std::panic::catch_unwind(|| dead::reached_soon("rename", &dest));
        if reached.is_err() {
            dead::let_go("rename", &dest);
            panic!("the plain rename never ran: {:?}", run.join().unwrap().err());
        }
    }
    meanwhile();
    stop.store(stop_it, std::sync::atomic::Ordering::Relaxed);
    dead::let_go("rename", &dest);
    run.join().unwrap()
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = (fs::read_dir(dir).unwrap().flatten())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn a_plain_replace_that_returned_after_the_give_up_puts_the_original_back() {
    for moving in [false, true] {
        let t = tempfile::tempdir().unwrap();
        let r = plain_replace(t.path(), moving, true, true, || {});
        assert!(
            matches!(&r, Err(PutError::Io(e)) if e.kind() == io::ErrorKind::Interrupted),
            "moving {moving}: {:?}",
            r.err()
        );
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        assert_eq!(fs::read_to_string(b.join("x.txt")).unwrap(), "old");
        assert_eq!(names_in(&b), ["x.txt"], "moving {moving}: no part or link stays");
        assert_eq!(fs::read_to_string(a.join("x.txt")).unwrap(), "new");
    }
}

#[test]
fn a_plain_replace_removes_the_link_it_kept_of_the_original() {
    for moving in [false, true] {
        let t = tempfile::tempdir().unwrap();
        let r = plain_replace(t.path(), moving, true, false, || {});
        assert!(matches!(r, Ok(Swap::Replaced)), "moving {moving}");
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        assert_eq!(fs::read_to_string(b.join("x.txt")).unwrap(), "new");
        assert_eq!(names_in(&b), ["x.txt"], "moving {moving}: no part or link stays");
        assert_eq!(names_in(&a).is_empty(), moving);
    }
}

#[test]
fn a_plain_replace_whose_name_another_writer_took_after_the_give_up_leaves_theirs_and_the_source() {
    for far in [false, true] {
        let t = tempfile::tempdir().unwrap();
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        let seams = move || crate::trash::CROSS_MOUNTS.set(far);
        let r = plain_replace_with(t.path(), far, true, true, seams, || {
            b.file("theirs.tmp", "theirs");
            fs::rename(b.join("theirs.tmp"), b.join("x.txt")).unwrap();
        });
        assert!(
            matches!(&r, Err(PutError::Io(e)) if e.kind() == io::ErrorKind::Interrupted),
            "moving to another drive {far}: {r:?}",
            r = r.as_ref().map(|_| ())
        );
        assert_eq!(fs::read_to_string(b.join("x.txt")).unwrap(), "theirs");
        assert_eq!(names_in(&b), ["x (2).txt", "x.txt"], "no part stays");
        assert_eq!(fs::read_to_string(b.join("x (2).txt")).unwrap(), "old");
        assert_eq!(fs::read_to_string(a.join("x.txt")).unwrap(), "new");
    }
}

#[test]
fn a_replaced_file_that_cannot_take_its_name_back_is_kept_under_a_visible_name() {
    for moving in [false, true] {
        let t = tempfile::tempdir().unwrap();
        let seams = || {
            FAIL_PUT_BACK.set(true);
            FAIL_KEEP_ASIDE.set(2);
        };
        let r = plain_replace_left(t.path(), moving, true, true, seams, || {});
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        let Ok((Swap::Displaced(n), left)) = r else {
            panic!("moving {moving}: {:?}", r.err());
        };
        assert_eq!(n, "x (2).txt", "moving {moving}");
        assert_eq!(names_in(&b), ["x (2).txt", "x.txt"], "moving {moving}: no part stays");
        assert_eq!(fs::read_to_string(b.join("x (2).txt")).unwrap(), "old");
        assert_eq!(fs::read_to_string(b.join("x.txt")).unwrap(), "new");
        assert_eq!(names_in(&a).is_empty(), moving);
        assert!(left.is_empty(), "moving {moving}");
    }
}

#[test]
fn a_moved_plain_replace_whose_name_another_writer_took_before_a_failed_put_back_keeps_the_source()
{
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    let x = b.join("x.txt");
    dead::hold("put back", &x);
    let saver = {
        let (b, x) = (b.clone(), x.clone());
        std::thread::spawn(move || {
            let saved = std::panic::catch_unwind(|| {
                dead::reached_soon("put back", &x);
                b.file("theirs.tmp", "theirs");
                fs::rename(b.join("theirs.tmp"), &x).unwrap();
            });
            dead::let_go("put back", &x);
            saved.unwrap();
        })
    };
    let seams = || FAIL_PUT_BACK.set(true);
    let r = plain_replace_with(t.path(), true, true, true, seams, || {});
    saver.join().expect("the put back reached its rename");
    assert!(
        matches!(&r, Err(PutError::Io(e)) if e.kind() == io::ErrorKind::Interrupted),
        "{:?}",
        r.err()
    );
    assert_eq!(fs::read_to_string(a.join("x.txt")).unwrap(), "new");
    assert_eq!(fs::read_to_string(&x).unwrap(), "theirs");
    assert_eq!(names_in(&b), ["x (2).txt", "x.txt"]);
    assert_eq!(fs::read_to_string(b.join("x (2).txt")).unwrap(), "old");
}

#[test]
fn a_plain_replace_whose_rename_went_through_but_failed_is_reported_landed() {
    for (moving, stop_it) in [(false, false), (true, false), (false, true), (true, true)] {
        let t = tempfile::tempdir().unwrap();
        let seams = || PLAIN_RENAME.set(PlainRename::AnswerLost);
        let r = plain_replace_with(t.path(), moving, true, stop_it, seams, || {});
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        let case = format!("moving {moving}, stopped {stop_it}");
        if stop_it {
            assert!(
                matches!(&r, Err(PutError::Io(e)) if e.kind() == io::ErrorKind::Interrupted),
                "{case}: {:?}",
                r.err()
            );
            assert_eq!(fs::read_to_string(b.join("x.txt")).unwrap(), "old", "{case}");
            assert_eq!(fs::read_to_string(a.join("x.txt")).unwrap(), "new", "{case}");
        } else {
            assert!(matches!(r, Ok(Swap::Replaced)), "{case}: {:?}", r.err());
            assert_eq!(fs::read_to_string(b.join("x.txt")).unwrap(), "new", "{case}");
            assert_eq!(names_in(&a).is_empty(), moving, "{case}");
        }
        assert_eq!(names_in(&b), ["x.txt"], "{case}: no part or link stays");
    }
}

#[test]
fn a_plain_replace_whose_answer_and_next_looks_are_lost_keeps_the_original_under_a_visible_name() {
    // Where the mount answers again, the old file seems to be there until the server is asked.
    for (moving, answers) in [(false, false), (true, false), (false, true), (true, true)] {
        let t = tempfile::tempdir().unwrap();
        let seams = move || match answers {
            true => PLAIN_RENAME.set(PlainRename::Refused),
            false => PLAIN_RENAME.set(PlainRename::MountDown),
        };
        let mut server = None;
        let act = || server = answers.then(|| other_client(t.path(), &[("ask", Other::Lands)]));
        let r = plain_replace_with(t.path(), moving, true, false, seams, act);
        server.into_iter().for_each(|s| s.join().expect("the server is asked"));
        let b = t.path().join("b");
        assert!(
            matches!(&r, Err(PutError::Io(e)) if e.raw_os_error() == Some(libc::EIO)),
            "moving {moving}: {r:?}",
            r = r.as_ref().map(|_| ())
        );
        assert_eq!(names_in(&b), ["x (2).txt", "x.txt"], "moving {moving}");
        assert_eq!(fs::read_to_string(b.join("x (2).txt")).unwrap(), "old");
        assert_eq!(fs::read_to_string(b.join("x.txt")).unwrap(), "new");
    }
}

#[test]
fn a_put_back_onto_a_name_another_client_freed_puts_the_original_there() {
    for moving in [false, true] {
        let t = tempfile::tempdir().unwrap();
        let (a, x) = (t.path().join("a"), t.path().join("b/x.txt"));
        dead::hold("put back", &x);
        let remover = {
            let x = x.clone();
            std::thread::spawn(move || {
                let removed = std::panic::catch_unwind(|| {
                    dead::reached_soon("put back", &x);
                    fs::remove_file(&x).unwrap();
                });
                dead::let_go("put back", &x);
                removed.unwrap();
            })
        };
        let seams = || FAIL_PUT_BACK.set(true);
        let r = plain_replace_with(t.path(), moving, true, true, seams, || {});
        remover.join().expect("the put back reached its rename");
        assert!(
            matches!(&r, Err(PutError::Io(e)) if e.kind() == io::ErrorKind::Interrupted),
            "moving {moving}: {r:?}",
            r = r.as_ref().map(|_| ())
        );
        assert_eq!(fs::read_to_string(&x).unwrap(), "old", "moving {moving}");
        assert_eq!(names_in(&t.path().join("b")), ["x.txt"], "moving {moving}");
        if moving {
            assert_eq!(fs::read_to_string(a.join("x.txt")).unwrap(), "new");
        }
    }
}

/// What another client does while [`other_client`] holds the put back at a step.
#[derive(Clone, Copy, Debug)]
enum Other {
    /// Removes `b/x.txt`.
    Removes,
    /// Saves its own file over `b/x.txt` by a rename.
    Saves,
    /// Writes `b/x.txt` in place, keeping its inode.
    Edits,
    /// The put's rename onto `b/x.txt`, whose answer was lost, shows.
    Lands,
}

impl Other {
    fn act(self, t: &Path) {
        let b = t.join("b");
        match self {
            Other::Removes => fs::remove_file(b.join("x.txt")).unwrap(),
            Other::Saves => {
                b.file("theirs.tmp", "theirs");
                fs::rename(b.join("theirs.tmp"), b.join("x.txt")).unwrap();
            }
            Other::Edits => fs::write(b.join("x.txt"), "edited").unwrap(),
            Other::Lands => {
                let mut copies = names_in(&b).into_iter().map(|n| b.join(n));
                let part = copies.find(|p| fs::read(p).unwrap() == b"new");
                fs::rename(part.unwrap_or(t.join("a/x.txt")), b.join("x.txt")).unwrap();
            }
        }
    }
}

/// Holds the put back onto `t`'s `b/x.txt` at each of `steps` in turn while another client acts.
fn other_client(t: &Path, steps: &[(&'static str, Other)]) -> std::thread::JoinHandle<()> {
    let (t, x, steps) = (t.to_path_buf(), t.join("b/x.txt"), steps.to_vec());
    for (step, _) in &steps {
        dead::hold(step, &x);
    }
    std::thread::spawn(move || {
        let acted = std::panic::catch_unwind(|| {
            for (step, other) in &steps {
                dead::reached_soon(step, &x);
                other.act(&t);
                dead::let_go(step, &x);
            }
        });
        for (step, _) in &steps {
            dead::let_go(step, &x);
        }
        acted.unwrap();
    })
}

#[test]
fn a_plain_replace_leaves_what_another_computer_put_there_and_lands_beside_it() {
    use Other::*;
    // When the save shows here, and whether a program here has the old file open to read, which an
    // SMB share then tells for the name.
    for (step, other, open) in
        [("ask", Saves, false), ("ask", Edits, false), ("exchange", Saves, true)]
    {
        for (op, link) in [(DropOp::Copy, true), (DropOp::Move, true), (DropOp::Copy, false)] {
            if open && !link {
                continue;
            }
            let t = tempfile::tempdir().unwrap();
            let (new, x) = (t.file("a/x.txt", "new"), t.file("b/x.txt", "old"));
            let dir = x.parent().unwrap();
            let old = open.then(|| fs::File::open(&x).unwrap());
            if open {
                on_share(dir, Share::Numbered);
            }
            let client = other_client(t.path(), &[(step, other)]);
            let over = yes(Seen::of(&x));
            NO_EXCHANGE.set(true);
            NO_LINK.set(!link);
            let sc = |_: &str| None;
            let (over, stop) = (over.as_ref(), AtomicBool::new(false));
            let r = put_in_until(&new, "x.txt", false, None, dir, op, &[], &sc, over, None, &stop);
            NO_EXCHANGE.set(false);
            NO_LINK.set(false);
            drop(old);
            let case = format!("{step}, {other:?}, {op:?}, linked {link}");
            client.join().unwrap_or_else(|_| panic!("{case}: not reached"));
            let landed = r.map(|l| (l.name, l.replaced)).map_err(|e| e.error);
            assert_eq!(landed.ok(), Some(("x (2).txt".into(), false)), "{case}");
            assert_eq!(names_in(dir), ["x (2).txt", "x.txt"], "{case}: no part stays");
            assert_eq!(fs::read_to_string(dir.join("x (2).txt")).unwrap(), "new", "{case}");
            let theirs = if matches!(other, Edits) { "edited" } else { "theirs" };
            assert_eq!(fs::read_to_string(&x).unwrap(), theirs, "{case}");
        }
    }
}

/// Every name in `t`'s `a` and `b` (as `a/x.txt`) with its contents.
fn every_name(t: &Path) -> BTreeMap<String, String> {
    (["a", "b"].iter())
        .flat_map(|d| names_in(&t.join(d)).into_iter().map(move |n| format!("{d}/{n}")))
        .map(|n| (n.clone(), fs::read_to_string(t.join(&n)).unwrap()))
        .collect()
}

/// How a put was reported: "stopped", "replaced" or "displaced to NAME".
fn told(r: &Result<(Swap, LeftOut), PutError>) -> String {
    match r {
        Ok((Swap::Replaced, _)) => "replaced".into(),
        Ok((Swap::Displaced(n) | Swap::Numbered(n), _)) => {
            format!("displaced to {}", n.to_string_lossy())
        }
        Err(PutError::Io(e)) if e.kind() == io::ErrorKind::Interrupted => "stopped".into(),
        Err(e) => format!("failed: {e:?}"),
    }
}

#[test]
fn a_plain_replace_whose_landing_another_client_replaced_before_the_put_back_stops_with_the_original_beside_it()
 {
    for moving in [false, true] {
        let t = tempfile::tempdir().unwrap();
        let steps = [("put back", Other::Removes), ("take back", Other::Saves)];
        let other = other_client(t.path(), &steps);
        let seams = || FAIL_PUT_BACK.set(true);
        let r = plain_replace_with(t.path(), moving, true, true, seams, || {});
        other.join().expect("the put back reached its rename and its take back");
        assert!(
            matches!(&r, Err(PutError::Io(e)) if e.kind() == io::ErrorKind::Interrupted),
            "moving {moving}: {r:?}",
            r = r.as_ref().map(|_| ())
        );
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        assert_eq!(fs::read_to_string(a.join("x.txt")).unwrap(), "new");
        assert_eq!(names_in(&b), ["x (2).txt", "x.txt"], "moving {moving}");
        assert_eq!(fs::read_to_string(b.join("x.txt")).unwrap(), "theirs");
        assert_eq!(fs::read_to_string(b.join("x (2).txt")).unwrap(), "old");
    }
}

#[derive(Clone, Copy, Debug)]
enum Put {
    Copy,
    /// A move on one drive, which gives the file a second name first.
    Move,
    /// A move to another drive, which copies and removes the source once the put is not stopped.
    Far,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Seam {
    RenameBackFails,
    /// The look at `dest` once it is no longer the file placed fails with `EIO`.
    LookFails,
    /// The drive is a FUSE mount, whose inodes may stay with a name.
    Fuse,
    /// The drive is a CIFS share, whose inodes may stay with a name.
    Cifs,
    /// A file made anew under the freed inode number of the one put holds the name.
    Reborn,
}

#[test]
fn every_way_through_a_put_back_is_told_and_leaves_each_file_a_name() {
    // Another file goes only when another client removed or saved over its one name.
    use Other::*;
    use Put::*;
    use Seam::*;
    type Row = (
        Put,
        &'static [Seam],
        &'static [(&'static str, Other)],
        &'static str,
        &'static [(&'static str, &'static str)],
    );
    const BACK: &[(&str, &str)] = &[("a/x.txt", "new"), ("b/x.txt", "old")];
    const BESIDE: &[(&str, &str)] =
        &[("a/x.txt", "new"), ("b/x (2).txt", "old"), ("b/x.txt", "theirs")];
    const MOVED: &[(&str, &str)] = &[("b/x (2).txt", "old"), ("b/x.txt", "new")];
    const EDITED: &[(&str, &str)] = &[("b/x (2).txt", "old"), ("b/x.txt", "edited")];
    const EDITED_COPY: &[(&str, &str)] =
        &[("a/x.txt", "new"), ("b/x (2).txt", "old"), ("b/x.txt", "edited")];
    const EDITED_BOTH: &[(&str, &str)] =
        &[("a/x.txt", "edited"), ("b/x (2).txt", "old"), ("b/x.txt", "edited")];
    // The put, how the drive answers, what another client does at which step, the report, and
    // every name left.
    let mut rows: Vec<Row> = vec![
        (
            Copy,
            &[RenameBackFails],
            &[],
            "displaced to x (2).txt",
            &[("a/x.txt", "new"), ("b/x (2).txt", "old"), ("b/x.txt", "new")],
        ),
        (Move, &[RenameBackFails], &[], "displaced to x (2).txt", MOVED),
        (Far, &[RenameBackFails], &[], "displaced to x (2).txt", MOVED),
        (Move, &[RenameBackFails], &[("put back", Edits)], "replaced", EDITED),
        (Copy, &[RenameBackFails], &[("put back", Edits)], "replaced", EDITED_COPY),
        (Far, &[RenameBackFails], &[("put back", Edits)], "replaced", EDITED),
    ];
    // Where the inode cannot tell an edit from another client's save over the name, or from a file
    // made anew under its freed number, a copy or a move to another drive stops.
    let unsure: [&[Seam]; 3] =
        [&[RenameBackFails, Fuse], &[RenameBackFails, Cifs], &[RenameBackFails, Reborn]];
    for drive in unsure {
        rows.extend::<[Row; 3]>([
            // Its two names are of one file.
            (Move, drive, &[("put back", Edits)], "stopped", EDITED_BOTH),
            (Copy, drive, &[("put back", Edits)], "stopped", EDITED_COPY),
            (Far, drive, &[("put back", Edits)], "stopped", EDITED_COPY),
        ]);
    }
    for put in [Copy, Move, Far] {
        rows.extend::<[Row; 9]>([
            (put, &[], &[], "stopped", BACK),
            // A share tells of what another computer did once it is asked.
            (put, &[], &[("ask", Saves)], "stopped", BESIDE),
            (put, &[], &[("ask", Removes)], "stopped", BACK),
            (put, &[RenameBackFails, LookFails], &[("put back", Saves)], "stopped", BESIDE),
            // The window `put_back` names: a save while the original is renamed back is replaced.
            (put, &[], &[("put back", Saves)], "stopped", BACK),
            (put, &[], &[("put back", Removes)], "stopped", BACK),
            (put, &[RenameBackFails], &[("put back", Removes)], "stopped", BACK),
            (put, &[RenameBackFails], &[("put back", Saves)], "stopped", BESIDE),
            (
                put,
                &[RenameBackFails],
                &[("put back", Removes), ("take back", Saves)],
                "stopped",
                BESIDE,
            ),
        ]);
    }
    for (put, drive, steps, report, names) in rows {
        let t = tempfile::tempdir().unwrap();
        let mut other = None;
        let seams = move || {
            FAIL_PUT_BACK.set(drive.contains(&RenameBackFails));
            FAIL_LOOK.set(drive.contains(&LookFails));
            let fs = if drive.contains(&Fuse) {
                0x6573_5546
            } else if drive.contains(&Cifs) {
                0xff53_4d42
            } else {
                0x6969
            };
            FS_TYPE.set(Some(fs));
            REBORN.set(drive.contains(&Reborn));
            crate::trash::CROSS_MOUNTS.set(matches!(put, Far));
        };
        let moving = !matches!(put, Copy);
        let act = || other = Some(other_client(t.path(), steps));
        let r = plain_replace_left(t.path(), moving, true, true, seams, act);
        let case = format!("{put:?}, {drive:?}, {steps:?}");
        other.unwrap().join().unwrap_or_else(|_| panic!("{case}: a step was not reached"));
        assert_eq!(told(&r), report, "{case}");
        let names: BTreeMap<String, String> =
            (names.iter()).map(|(n, c)| (n.to_string(), c.to_string())).collect();
        assert_eq!(every_name(t.path()), names, "{case}");
    }
}

#[test]
fn a_failed_plain_replace_on_a_phone_of_a_file_the_same_size_is_reported_failed() {
    // A phone tells what a rename put only by kind and size.
    for moving in [false, true] {
        let t = tempfile::tempdir().unwrap();
        let seams = || {
            crate::trash::GADGET_RENAME.set(Some(|_: &Path, _: &Path| None));
            PLAIN_RENAME.set(PlainRename::Refused);
        };
        let r = plain_replace_with(t.path(), moving, false, false, seams, || {});
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        assert!(
            matches!(&r, Err(PutError::Io(e)) if e.raw_os_error() == Some(libc::EIO)),
            "moving {moving}: {r:?}",
            r = r.as_ref().map(|_| ())
        );
        assert_eq!(fs::read_to_string(b.join("x.txt")).unwrap(), "old");
        assert_eq!(fs::read_to_string(a.join("x.txt")).unwrap(), "new");
        assert_eq!(names_in(&b), ["x.txt"], "moving {moving}: no part stays");
    }
}

#[test]
fn without_hard_links_a_plain_replace_that_returned_after_the_give_up_stays_done() {
    let t = tempfile::tempdir().unwrap();
    let r = plain_replace(t.path(), false, false, true, || {});
    assert!(matches!(r, Ok(Swap::Replaced)), "{:?}", r.err());
    assert_eq!(fs::read_to_string(t.path().join("b/x.txt")).unwrap(), "new");
}

#[test]
fn the_target_asked_about_is_swapped_out() {
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    a.file("x.txt", "new");
    b.file("x.txt", "old");
    let m = fs::symlink_metadata(b.join("x.txt")).unwrap();
    let from = fs::metadata(a.join("x.txt")).unwrap();
    let swap = replace_file(
        &a.join("x.txt"),
        &b.join("x.txt"),
        &from,
        None,
        false,
        (m.dev(), m.ino()),
        &AtomicBool::new(false),
    );
    assert!(matches!(swap, Ok((Swap::Replaced, _))));
    assert_eq!(fs::read_to_string(b.join("x.txt")).unwrap(), "new");
    assert_eq!(fs::read_dir(&b).unwrap().count(), 1);
}

#[test]
fn a_stuck_original_refuses_the_move_to_another_drive() {
    let t = tempfile::tempdir().unwrap();
    let (src, dest) = (t.path().join("src"), t.path().join("dest"));
    fs::create_dir_all(src.join("R/locked")).unwrap();
    fs::create_dir_all(dest.join("R")).unwrap();
    src.file("R/locked/a.txt", "a");
    fs::set_permissions(src.join("R/locked"), fs::Permissions::from_mode(0o555)).unwrap();
    let go = AtomicBool::new(false);
    let top = (&BTreeMap::new(), Path::new(""));
    let merge = preflight_merge(&src.join("R"), Some(&dest.join("R")), top, true, true, &go);
    let file = refuse_stuck_original(&src.join("R/locked/a.txt"));
    fs::set_permissions(src.join("R/locked"), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        merge.unwrap_err().to_string(),
        "locked: What is in a read-only folder could not be removed after the copy. Copy it instead."
    );
    assert!(matches!(&file, Err(PutError::Io(e)) if e.kind() == io::ErrorKind::PermissionDenied));
    assert!(refuse_stuck_original(&src.join("R")).is_ok());
}

#[test]
fn the_read_only_check_steps_per_folder_and_stops_on_cancel() {
    // Steps keep a slow drive from reading as stuck.
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("proj");
    fs::create_dir_all(src.join("a/c")).unwrap();
    fs::create_dir_all(src.join("b")).unwrap();
    let m = std::sync::Arc::new(crate::progress::Meter::default());
    let walked =
        crate::progress::metered(&m, || refuse_read_only_folders(&src, &AtomicBool::new(false)));
    assert!(walked.is_ok(), "{walked:?}");
    assert_eq!(m.stirring().0, 4, "proj, a, a/c and b");
    fs::set_permissions(src.join("b"), fs::Permissions::from_mode(0o555)).unwrap();
    let cancelled = refuse_read_only_folders(&src, &AtomicBool::new(true));
    fs::set_permissions(src.join("b"), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        matches!(&cancelled, Err(PutError::Io(e)) if e.kind() == io::ErrorKind::Interrupted),
        "{cancelled:?}"
    );
}

#[test]
fn a_read_only_folder_inside_refuses_the_move_to_another_drive_before_the_copy() {
    // One it cannot even read is left to the copy, which asks about it.
    let shm = tempfile::tempdir_in("/dev/shm").unwrap();
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("proj");
    fs::create_dir_all(src.join("sub/locked")).unwrap();
    fs::create_dir_all(src.join("closed")).unwrap();
    src.file("sub/locked/a.txt", "a");
    fs::set_permissions(src.join("closed"), fs::Permissions::from_mode(0o000)).unwrap();
    let closed = refuse_read_only_folders(&src, &AtomicBool::new(false));
    fs::set_permissions(src.join("sub/locked"), fs::Permissions::from_mode(0o555)).unwrap();
    let refused = refuse_read_only_folders(&src, &AtomicBool::new(false));
    let crossing = fs::metadata(shm.path()).unwrap().dev() != fs::metadata(t.path()).unwrap().dev();
    let put =
        crossing.then(|| put_in(&src, "proj", false, shm.path(), DropOp::Move, &[], &|_| None));
    for d in ["sub/locked", "closed"] {
        fs::set_permissions(src.join(d), fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert!(closed.is_ok(), "a folder it cannot read is the copy's to ask about");
    let Err(PutError::Io(e)) = refused else {
        panic!("refused: {refused:?}");
    };
    assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
    assert!(e.to_string().starts_with("sub/locked: What is in a read-only folder"), "{e}");
    if let Some(put) = put {
        assert!(
            matches!(put, Err(PutError::Io(ref e)) if e.kind() == io::ErrorKind::PermissionDenied)
        );
        assert!(walkdir(shm.path()).is_empty());
        assert!(src.join("sub/locked/a.txt").exists());
    }
}

#[test]
fn a_move_whose_rename_crosses_mounts_refuses_a_read_only_folder_before_the_copy() {
    // `EXDEV` also comes between two mounts of one file system (a bind mount).
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("proj");
    fs::create_dir_all(src.join("locked")).unwrap();
    fs::create_dir_all(t.path().join("dest")).unwrap();
    src.file("locked/a.txt", "a");
    fs::set_permissions(src.join("locked"), fs::Permissions::from_mode(0o555)).unwrap();
    let to = t.path().join("dest/proj");
    crate::trash::CROSS_MOUNTS.set(true);
    let moved = crate::trash::move_whole_until(&src, &to, &AtomicBool::new(false));
    crate::trash::CROSS_MOUNTS.set(false);
    fs::set_permissions(src.join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
    let e = moved.expect_err("refused");
    assert_eq!(e.kind(), io::ErrorKind::PermissionDenied, "{e}");
    assert!(!to.exists());
    assert!(src.join("locked/a.txt").exists());
}

#[test]
fn a_replace_merge_by_move_whose_rename_crosses_mounts_refuses_a_read_only_folder_up_front() {
    let t = tempfile::tempdir().unwrap();
    let (src, dest) = (t.path().join("proj"), t.path().join("dest"));
    fs::create_dir_all(src.join("locked")).unwrap();
    fs::create_dir_all(dest.join("proj")).unwrap();
    src.file("a.txt", "a");
    src.file("locked/b.txt", "b");
    fs::set_permissions(src.join("locked"), fs::Permissions::from_mode(0o555)).unwrap();
    crate::trash::CROSS_MOUNTS.set(true);
    let put = put_in_with(
        &src,
        "proj",
        false,
        &dest,
        DropOp::Move,
        &["proj".into()],
        &|_| None,
        yes(Seen::of(&dest.join("proj"))).as_ref(),
    );
    crate::trash::CROSS_MOUNTS.set(false);
    fs::set_permissions(src.join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        matches!(&put, Err(PutError::Io(e)) if e.kind() == io::ErrorKind::PermissionDenied),
        "{put:?}"
    );
    assert!(names_in(&dest.join("proj")).is_empty());
    assert_eq!(names_in(&src), ["a.txt", "locked"]);
}

#[test]
fn two_mounts_of_one_drive_are_told_apart() {
    if !reprisebus::testsession::alone_with_mounts() {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let (a, bound) = (t.path().join("a"), t.path().join("bound"));
    fs::create_dir_all(a.join("sub")).unwrap();
    fs::create_dir(&bound).unwrap();
    crate::testfs::bind(&a, &bound);
    use super::mounts::crosses_mounts;
    assert!(crosses_mounts(&bound.join("sub"), &a).unwrap());
    assert!(!crosses_mounts(&a.join("sub"), &a).unwrap());
}

#[test]
fn a_file_moved_across_mounts_out_of_a_read_only_folder_is_refused_before_the_copy() {
    let t = tempfile::tempdir().unwrap();
    let (locked, dest) = (t.path().join("locked"), t.path().join("dest"));
    fs::create_dir_all(&locked).unwrap();
    fs::create_dir_all(&dest).unwrap();
    locked.file("a.txt", "a");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
    crate::trash::CROSS_MOUNTS.set(true);
    let put = put_in(&locked.join("a.txt"), "a.txt", false, &dest, DropOp::Move, &[], &|_| None);
    crate::trash::CROSS_MOUNTS.set(false);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        matches!(&put, Err(PutError::Io(e)) if e.kind() == io::ErrorKind::PermissionDenied),
        "{put:?}"
    );
    assert!(names_in(&dest).is_empty());
    assert!(locked.join("a.txt").exists());
}

#[test]
fn an_empty_read_only_folder_moves_to_another_drive() {
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("proj");
    let dest = t.path().join("dest");
    fs::create_dir_all(src.join("cache")).unwrap();
    fs::create_dir_all(&dest).unwrap();
    src.file("a.txt", "a");
    fs::set_permissions(src.join("cache"), fs::Permissions::from_mode(0o555)).unwrap();
    crate::trash::CROSS_MOUNTS.set(true);
    let put = put_in(&src, "proj", false, &dest, DropOp::Move, &[], &|_| None);
    crate::trash::CROSS_MOUNTS.set(false);
    for p in [src.join("cache"), dest.join("proj/cache")] {
        let _ = fs::set_permissions(p, fs::Permissions::from_mode(0o755));
    }
    assert_eq!(put.unwrap(), "proj");
    assert!(dest.join("proj/cache").is_dir());
    assert!(!src.exists());
}

#[test]
fn the_read_only_check_never_follows_a_link_out_of_the_folder() {
    let t = tempfile::tempdir().unwrap();
    let (src, locked) = (t.path().join("proj"), t.path().join("locked"));
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(&locked).unwrap();
    std::os::unix::fs::symlink(&locked, src.join("ln")).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
    let got = refuse_read_only_folders(&src, &AtomicBool::new(false));
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(got.is_ok(), "a link moves as a link: {got:?}");
}

#[test]
fn the_into_itself_check_finds_the_source_above_the_destination_by_inode() {
    let src = (7, 42);
    let id_of = |p: &Path| match p.to_str() {
        Some("/mnt/bind") => Some(src),
        Some(other) => Some((7, other.len() as u64)),
        None => None,
    };
    assert!(
        under_by_id(src, Path::new("/mnt/bind/sub/deeper"), id_of),
        "a bind mount of the source holds the destination"
    );
    assert!(under_by_id(src, Path::new("/mnt/bind"), id_of));
    assert!(!under_by_id(src, Path::new("/mnt/other/sub"), id_of));
}

#[test]
fn the_into_itself_check_passes_a_sibling_and_the_folder_above() {
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    fs::create_dir_all(a.join("in")).unwrap();
    fs::create_dir_all(&b).unwrap();
    assert!(inside(&a, &a.join("in"), false));
    assert!(!inside(&a, &b, false));
    assert!(!inside(&a, t.path(), true));
}

#[test]
fn a_copied_merge_skips_a_fifo_and_a_half_item() {
    let t = tempfile::tempdir().unwrap();
    let (src, dest) = (t.path().join("src/Reports"), t.path().join("dest"));
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(dest.join("Reports")).unwrap();
    mkfifo(&src.join("pipe"));
    src.file("a.txt", "a");
    let half = own_part();
    src.file(&half, "half");
    FS_TYPE.set(Some(libc::MSDOS_SUPER_MAGIC as u64));
    let sc = |_: &str| None;
    put_in_with(
        &src,
        "Reports",
        false,
        &dest,
        DropOp::Copy,
        &[],
        &sc,
        yes(Seen::of(&dest.join("Reports"))).as_ref(),
    )
    .unwrap();
    FS_TYPE.set(None);
    assert!(dest.join("Reports/a.txt").exists());
    assert!(fs::symlink_metadata(dest.join("Reports/pipe")).is_err());
    assert!(!dest.join("Reports").join(half).exists());
}

#[test]
fn a_copied_link_replaces_as_a_link_and_leaves_its_target_alone() {
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    t.file("target.txt", "target");
    std::os::unix::fs::symlink(t.path().join("target.txt"), a.join("x.txt")).unwrap();
    b.file("x.txt", "old");
    let sc = |_: &str| None;
    put_in_with(
        &a.join("x.txt"),
        "x.txt",
        false,
        &b,
        DropOp::Copy,
        &[],
        &sc,
        yes(Seen::of(&b.join("x.txt"))).as_ref(),
    )
    .unwrap();
    let target = t.path().join("target.txt");
    assert_eq!(fs::read_link(b.join("x.txt")).unwrap(), target);
    assert_eq!(fs::read_to_string(target).unwrap(), "target");
}

#[test]
fn replacing_a_hard_link_to_itself_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    a.file("x.txt", "one");
    fs::hard_link(a.join("x.txt"), b.join("x.txt")).unwrap();
    let sc = |_: &str| None;
    let err = put_in_with(
        &a.join("x.txt"),
        "x.txt",
        false,
        &b,
        DropOp::Move,
        &[],
        &sc,
        yes(Seen::of(&b.join("x.txt"))).as_ref(),
    )
    .unwrap_err();
    assert!(matches!(err, PutError::SameFile));
    assert_eq!(err.to_string(), "The source and destination are the same file.");
    assert!(a.join("x.txt").exists() && b.join("x.txt").exists());
}

#[test]
fn a_long_name_is_replaced_without_running_past_the_limit() {
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    let name = format!("{}.txt", "n".repeat(250));
    fs::write(a.join(&name), "new").unwrap();
    fs::write(b.join(&name), "old").unwrap();
    let sc = |_: &str| None;
    put_in_with(
        &a.join(&name),
        &name,
        false,
        &b,
        DropOp::Copy,
        &[],
        &sc,
        yes(Seen::of(&b.join(&name))).as_ref(),
    )
    .unwrap();
    assert_eq!(fs::read_to_string(b.join(&name)).unwrap(), "new");
    assert_eq!(fs::read_dir(&b).unwrap().count(), 1);
}

#[test]
fn a_copy_into_its_own_folder_through_a_link_is_a_copy_of() {
    let t = tempfile::tempdir().unwrap();
    let a = t.folder("a");
    a.file("x.txt", "x");
    std::os::unix::fs::symlink(&a, t.path().join("via")).unwrap();
    let sc = |_: &str| None;
    let name = put_in_with(
        &a.join("x.txt"),
        "x.txt",
        false,
        &t.path().join("via"),
        DropOp::Copy,
        &["x.txt".into()],
        &sc,
        yes(Seen::of(&a.join("x.txt"))).as_ref(),
    )
    .unwrap();
    assert_eq!(name, "Copy of x.txt");
    assert_eq!(fs::read_to_string(a.join("x.txt")).unwrap(), "x");
}

#[test]
fn copy_new_refuses_an_existing_destination() {
    let t = tempfile::tempdir().unwrap();
    let from = t.path().join("a");
    let to = t.path().join("b");
    fs::write(&from, "new").unwrap();
    fs::write(&to, "old").unwrap();
    let e = copy_new(&from, Top::Follow, &to).unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read_to_string(&to).unwrap(), "old");
    fs::remove_file(&to).unwrap();
    copy_new(&from, Top::Follow, &to).unwrap();
    assert_eq!(fs::read_to_string(&to).unwrap(), "new");
}

#[test]
fn copy_new_removes_the_destination_when_the_read_fails() {
    // `/proc/self/mem` is a regular file whose read at offset 0 is `EIO`.
    let t = tempfile::tempdir().unwrap();
    let to = t.path().join("b");
    assert!(copy_new(Path::new("/proc/self/mem"), Top::Follow, &to).is_err());
    assert!(!to.exists());
}

#[test]
fn put_in_refuses_a_fifo_or_a_socket_as_the_source() {
    let t = tempfile::tempdir().unwrap();
    mkfifo(&t.path().join("pipe"));
    let _socket = std::os::unix::net::UnixListener::bind(t.path().join("socket")).unwrap();
    let dest = t.folder("dest");
    let sc = |_: &str| None;
    for name in ["pipe", "socket"] {
        let src = t.path().join(name);
        let e = put_in(&src, name, false, &dest, DropOp::Copy, &[], &sc).unwrap_err();
        assert_eq!(e.to_string(), "Only files and folders can be copied.");
        assert!(matches!(e, PutError::Io(e) if e.kind() == io::ErrorKind::InvalidInput));
        assert!(fs::read_dir(&dest).unwrap().next().is_none());
    }
}

#[test]
fn a_copy_of_a_sparse_file_keeps_its_holes() {
    use std::os::unix::fs::FileExt;
    const SIZE: u64 = 64 << 20;
    let t = tempfile::tempdir().unwrap();
    let (src, dest) = (t.path().join("disk.img"), t.path().join("dest"));
    fs::create_dir(&dest).unwrap();
    // Two stretches with a hole at each end, one from the start to the end, and a hole alone.
    let island = 3 * 4096;
    for starts in [&[5 << 20, 20 << 20][..], &[0, SIZE - island], &[]] {
        let file = fs::File::create(&src).unwrap();
        file.set_len(SIZE).unwrap();
        for (i, &at) in starts.iter().enumerate() {
            file.write_all_at(&vec![i as u8 + 1; island as usize], at).unwrap();
        }
        let meter = std::sync::Arc::new(crate::progress::Meter::default());
        let sc = |_: &str| None;
        crate::progress::metered(&meter, || {
            put_in(&src, "", false, &dest, DropOp::Copy, &[], &sc).unwrap()
        });
        let copy = dest.join("disk.img");
        assert!(fs::read(&src).unwrap() == fs::read(&copy).unwrap(), "{starts:?}");
        let blocks = |p: &Path| fs::metadata(p).unwrap().blocks();
        assert!(blocks(&copy) <= blocks(&src) + 64, "{starts:?}: {} blocks", blocks(&copy));
        assert_eq!(meter.snapshot().bytes, SIZE);
        let rest = super::copy::CLONED_AT.take();
        assert_eq!(rest, Some(crate::progress::Rest::Flushing));
        fs::remove_file(copy).unwrap();
    }
}

#[test]
fn a_range_copy_is_done_by_hand_only_where_the_first_call_copies_nothing() {
    use super::copy::{Ranged, ranged};
    let failed = |errno| Err(io::Error::from_raw_os_error(errno));
    let got = |went, begun| ranged(went, begun).map_err(|e| e.raw_os_error());
    for (went, first) in [(7, Ranged::Went(7)), (0, Ranged::ByHand)] {
        let later = Ranged::Went(went);
        assert_eq!((got(Ok(went), false), got(Ok(went), true)), (Ok(first), Ok(later)));
    }
    for (errno, first, later) in [
        (libc::EINTR, Ok(Ranged::Again), Ok(Ranged::Again)),
        (libc::EXDEV, Ok(Ranged::ByHand), Err(Some(libc::EXDEV))),
        (libc::EIO, Err(Some(libc::EIO)), Err(Some(libc::EIO))),
    ] {
        assert_eq!((got(failed(errno), false), got(failed(errno), true)), (first, later));
    }
}

#[test]
fn copy_dir_all_copies_a_link_as_a_link_instead_of_following_it() {
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("Reports");
    fs::create_dir_all(src.join("2005")).unwrap();
    src.file("x.txt", "1");
    std::os::unix::fs::symlink("..", src.join("loop")).unwrap();
    let dest = t.path().join("Copy");

    copy_dir_all(&src, &dest).unwrap();

    let link = dest.join("loop");
    assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
    assert_eq!(fs::read_link(&link).unwrap(), Path::new(".."));
    assert!(dest.join("2005").is_dir());
    assert_eq!(fs::read_to_string(dest.join("x.txt")).unwrap(), "1");
}

#[test]
fn a_failed_copy_removes_what_it_made() {
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("Reports");
    src.file("open/a.txt", "1");
    mkfifo(&src.join("open/pipe"));
    src.file("shut/b.txt", "2");
    fs::set_permissions(src.join("shut"), fs::Permissions::from_mode(0o000)).unwrap();
    let dest = t.path().join("Copy");

    let r = copy_dir_all(&src, &dest);
    fs::set_permissions(src.join("shut"), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(r.is_err());
    assert!(!dest.exists());
}

#[test]
fn can_write_follows_the_folders_write_and_search_bits() {
    let t = tempfile::tempdir().unwrap();
    assert!(can_write(t.path()));
    fs::set_permissions(t.path(), fs::Permissions::from_mode(0o555)).unwrap();
    let shut = can_write(t.path());
    fs::set_permissions(t.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!shut, "a 0555 folder is not writable");
}

#[test]
fn a_stopped_copy_fails_interrupted_and_removes_what_it_made() {
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("Reports");
    src.file("2005/a.txt", "1");
    let dest = t.path().join("Copy");
    let e = copy_dir_until(&src, Top::Follow, &dest, &AtomicBool::new(true)).unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::Interrupted);
    assert!(!dest.exists());
    assert!(src.join("2005/a.txt").exists());
}

#[test]
fn a_stopped_put_moves_copies_and_links_nothing() {
    let t = tempfile::tempdir().unwrap();
    let src = t.file("empty.txt", "");
    let dest = t.folder("dest");
    let stop = AtomicBool::new(true);
    for op in [DropOp::Move, DropOp::Copy, DropOp::Shortcut] {
        let put = put_in_until(
            &src,
            "empty.txt",
            false,
            None,
            &dest,
            op,
            &[],
            &|_| Some(String::new()),
            None,
            None,
            &stop,
        );
        assert!(put.is_err(), "{op:?} refuses once stopped");
    }
    assert!(src.exists());
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
}

#[test]
fn a_move_to_another_drive_stopped_during_the_flush_keeps_the_source() {
    let shm = tempfile::tempdir_in("/dev/shm").unwrap();
    let t = tempfile::tempdir().unwrap();
    let dev = |p: &Path| fs::metadata(p).unwrap().dev();
    if dev(shm.path()) == dev(t.path()) {
        eprintln!("/dev/shm and the temp dir share a device: nothing to cross");
        return;
    }
    let src = shm.file("x.txt", "new");
    let (free, taken) = (t.path().join("free"), t.path().join("taken"));
    fs::create_dir_all(&free).unwrap();
    taken.file("x.txt", "old");
    for dir in [&free, &taken] {
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        super::put::IN_FLUSH
            .set(Some(Box::new(move || flag.store(true, std::sync::atomic::Ordering::Relaxed))));
        let put = put_in_until(
            &src,
            "x.txt",
            false,
            None,
            dir,
            DropOp::Move,
            &[],
            &|_| None,
            yes(Seen::of(&dir.join("x.txt"))).as_ref(),
            None,
            &stop,
        );
        assert!(
            matches!(&put, Err(Unlanded { error: PutError::Io(e), .. }) if e.kind() == io::ErrorKind::Interrupted),
            "the move into {} is interrupted: {put:?}",
            dir.display()
        );
    }
    assert_eq!(fs::read_to_string(&src).unwrap(), "new");
    assert_eq!(fs::read_dir(&free).unwrap().count(), 0);
    assert_eq!(fs::read_dir(&taken).unwrap().count(), 1, "no copy is left beside the file");
    assert_eq!(fs::read_to_string(taken.join("x.txt")).unwrap(), "old");
}

#[test]
fn a_replace_move_to_another_drive_keeps_a_file_changed_during_its_copy() {
    let shm = tempfile::tempdir_in("/dev/shm").unwrap();
    let t = tempfile::tempdir().unwrap();
    let dev = |p: &Path| fs::metadata(p).unwrap().dev();
    if dev(shm.path()) == dev(t.path()) {
        eprintln!("/dev/shm and the temp dir share a device: nothing to cross");
        return;
    }
    let file = shm.path().join("report.txt");
    let folder = shm.path().join("proj");
    fs::write(&file, "draft").unwrap();
    folder.file("notes.txt", "draft");
    t.file("report.txt", "old");
    t.file("proj/notes.txt", "old");
    for (src, saved, replace) in [
        (&file, file.clone(), yes(Seen::of(&t.path().join("report.txt")))),
        (
            &folder,
            folder.join("notes.txt"),
            Some(Replacing {
                seen: Seen::of(&t.path().join("proj")).unwrap(),
                files: merge_clashes(&folder, &t.path().join("proj"), true).into_iter().collect(),
                ..Default::default()
            }),
        ),
    ] {
        let path = saved.clone();
        super::put::IN_FLUSH.set(Some(Box::new(move || {
            fs::write(&path, "draft, saved again").unwrap();
        })));
        let name = src.file_name().unwrap().to_str().unwrap();
        let landed = put_in_until(
            src,
            name,
            false,
            None,
            t.path(),
            DropOp::Move,
            &[],
            &|_| None,
            replace.as_ref(),
            None,
            &AtomicBool::new(false),
        )
        .unwrap();
        let path = if src == &file { "" } else { "notes.txt" };
        assert_eq!(named(&landed.left), [(path.to_string(), Why::Changed)]);
        assert_eq!(fs::read_to_string(&saved).unwrap(), "draft, saved again");
    }
    assert_eq!(fs::read_to_string(t.path().join("report.txt")).unwrap(), "draft");
    assert_eq!(fs::read_to_string(t.path().join("proj/notes.txt")).unwrap(), "draft");
}

#[test]
fn a_file_saved_into_while_the_new_one_is_copied_stays_with_that_one_beside_it() {
    let put = |src: &Path, dir: &Path| {
        let over = yes_all(src, &dir.join(src.file_name().unwrap()));
        let stop = AtomicBool::new(false);
        let op = DropOp::Move;
        put_in_until(src, "x", false, None, dir, op, &[], &|_| None, over.as_ref(), None, &stop)
            .map(|_| ())
            .map_err(|e| e.error)
    };
    let restore = |src: &Path, dir: &Path| {
        let dest = dir.join("x.txt");
        let seen = Seen::of(&dest).unwrap();
        let stop = AtomicBool::new(false);
        let put = super::put::put_restored(src, (&dest, &dest), seen, &stop);
        put.landed.map(|_| ())
    };
    type Put<'a> = &'a dyn Fn(&Path, &Path) -> Result<(), PutError>;
    for (what, put) in [("file", &put as Put), ("folder", &put), ("restore", &restore)] {
        for saved in [true, false] {
            let t = tempfile::tempdir().unwrap();
            let (from, to) = (t.path().join("from"), t.path().join("to"));
            let inside = if what == "folder" { "D" } else { "" };
            for (dir, body) in [(&from, "new"), (&to, "old")] {
                fs::create_dir_all(dir.join(inside)).unwrap();
                fs::write(dir.join(inside).join("x.txt"), body).unwrap();
            }
            let there = to.join(inside).join("x.txt");
            let path = there.clone();
            super::put::IN_FLUSH.set(Some(Box::new(move || match saved {
                true => fs::write(&path, "old, saved").unwrap(),
                false => fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap(),
            })));
            crate::trash::CROSS_MOUNTS.set(true);
            let src = if what == "folder" { "D" } else { "x.txt" };
            let done = put(&from.join(src), &to);
            crate::trash::CROSS_MOUNTS.set(false);
            done.unwrap();
            let holds = names_in(&to.join(inside))
                .into_iter()
                .map(|n| fs::read_to_string(to.join(inside).join(n)).unwrap());
            let holds: Vec<_> = holds.collect();
            match saved {
                true => assert_eq!(holds, ["new", "old, saved"], "{what}"),
                false => assert_eq!(holds, ["new"], "{what}: other rights are no save"),
            }
        }
    }
}

#[test]
fn a_merge_back_puts_a_link_back_as_a_link() {
    for cross in [false, true] {
        let t = tempfile::tempdir().unwrap();
        let (from, into) = (t.path().join("moved"), t.path().join("proj"));
        fs::create_dir_all(from.join("sub")).unwrap();
        fs::create_dir_all(into.join("sub")).unwrap();
        t.file("target.txt", "t");
        from.file("sub/a.txt", "a");
        std::os::unix::fs::symlink("../target.txt", from.join("ln")).unwrap();
        crate::trash::CROSS_MOUNTS.set(cross);
        let got = merge_back(&from, &into, &AtomicBool::new(false));
        crate::trash::CROSS_MOUNTS.set(false);
        assert_eq!(got.unwrap(), LeftOut::default(), "crossing mounts {cross}");
        assert_eq!(
            fs::read_link(into.join("ln")).unwrap(),
            Path::new("../target.txt"),
            "crossing mounts {cross}"
        );
        assert_eq!(fs::read_to_string(into.join("sub/a.txt")).unwrap(), "a");
        assert!(!from.exists(), "crossing mounts {cross}: the moved folder goes");
    }
}

#[test]
fn a_merge_back_cut_short_keeps_each_file_in_one_folder_and_may_run_again() {
    const FILES: [&str; 3] = ["a.txt", "locked/x.txt", "z.txt"];
    let cases = [("part goes back", false, false), ("none", true, false), ("cancel", false, true)];
    for (case, taken, cancel) in cases {
        let t = tempfile::tempdir().unwrap();
        let (from, into) = (t.path().join("moved"), t.path().join("proj"));
        for dir in [&from, &into] {
            fs::create_dir_all(dir.join("locked")).unwrap();
        }
        for n in FILES {
            fs::write(from.join(n), n).unwrap();
        }
        if taken {
            into.file("a.txt", "theirs");
        }
        let mode = |mode| {
            let rights = fs::Permissions::from_mode(mode);
            fs::set_permissions(into.join("locked"), rights).unwrap();
        };
        mode(if cancel { 0o755 } else { 0o555 });
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        super::copy::BEFORE_ENTRY.set(Some(Box::new(move |to: &Path| {
            stopped.store(cancel && to.ends_with("locked"), Ordering::Relaxed);
        })));
        let got = merge_back(&from, &into, &stop);
        super::copy::BEFORE_ENTRY.set(None);
        mode(0o755);
        let own = |dir: &Path, n: &str| fs::read_to_string(dir.join(n)).is_ok_and(|b| b == n);
        assert!(FILES.iter().all(|n| own(&from, n) != own(&into, n)), "{case}");
        assert_eq!(own(&into, "a.txt"), !taken, "{case}");
        match got.map(|left| named(&left)) {
            Ok(left) => {
                assert!(!taken && !cancel, "{case}: the Undo is gone");
                assert!(
                    matches!(&left[..], [(path, Why::Failed(why))]
                        if path.is_empty() && why.starts_with("locked/x.txt: ")),
                    "{left:?}"
                );
            }
            Err(e) => assert!(taken || cancel, "{case}: {e}"),
        }
        let again = merge_back(&from, &into, &AtomicBool::new(false)).unwrap();
        let stays = if taken { vec![("a.txt".to_string(), Why::Taken)] } else { Vec::new() };
        assert_eq!(named(&again), stays, "{case}");
        assert!(FILES.iter().all(|n| own(&into, n) || taken && *n == "a.txt"), "{case}");
    }
}

#[test]
fn a_merge_back_stopped_once_everything_went_back_is_done() {
    let t = tempfile::tempdir().unwrap();
    let (from, into) = (t.path().join("moved"), t.path().join("proj"));
    fs::create_dir_all(&from).unwrap();
    fs::create_dir_all(&into).unwrap();
    from.file("a.txt", "a");
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    dead::hold("merged back", &from);
    let run = {
        let (from, into, stop) = (from.clone(), into.clone(), stop.clone());
        std::thread::spawn(move || merge_back(&from, &into, &stop))
    };
    let reached = std::panic::catch_unwind(|| dead::reached_soon("merged back", &from));
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    dead::let_go("merged back", &from);
    let got = run.join().unwrap();
    reached.expect("the merge back returned");
    assert!(got.as_ref().is_ok_and(LeftOut::is_empty), "{got:?}");
    assert_eq!(fs::read_to_string(into.join("a.txt")).unwrap(), "a");
    assert!(!from.exists());
}

#[test]
fn land_part_fails_without_a_trace_and_touches_nothing_that_took_its_name() {
    let t = tempfile::tempdir().unwrap();
    let to = t.path().join("Photos");
    for fail in [true, false] {
        let e = land_part(
            &to,
            |part| {
                fs::create_dir(part)?;
                fs::write(part.join("a.jpg"), "ours")?;
                to.file("notes.txt", "theirs");
                Ok(())
            },
            |_| match fail {
                true => Err(io::Error::new(io::ErrorKind::Interrupted, "stopped")),
                false => Ok(()),
            },
            &AtomicBool::new(false),
        )
        .unwrap_err();
        let kind = [io::ErrorKind::AlreadyExists, io::ErrorKind::Interrupted][fail as usize];
        assert_eq!(e.kind(), kind);
        assert_eq!(fs::read_to_string(to.join("notes.txt")).unwrap(), "theirs");
        assert_eq!(fs::read_dir(&to).unwrap().count(), 1, "nothing of ours in Photos");
        assert_eq!(fs::read_dir(t.path()).unwrap().count(), 1, "no part left");
        fs::remove_dir_all(&to).unwrap();
    }
    let stop = AtomicBool::new(false);
    let e = land_part(
        &to,
        |part| {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            fs::write(part, "ours")
        },
        |_| Ok(()),
        &stop,
    )
    .unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::Interrupted, "stopped before the rename");
    assert_eq!(fs::read_dir(t.path()).unwrap().count(), 0);
}

#[test]
fn a_clash_inside_the_part_is_not_a_taken_part_name() {
    let t = tempfile::tempdir().unwrap();
    let calls = std::cell::Cell::new(0);
    land_part(
        &t.path().join("Photos"),
        |part| {
            calls.set(calls.get() + 1);
            fs::create_dir(part)?;
            fs::remove_dir(part)?;
            Err(io::ErrorKind::AlreadyExists.into())
        },
        |_| Ok(()),
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert_eq!(calls.get(), 1, "the tree is built once");
    assert_eq!(fs::read_dir(t.path()).unwrap().count(), 0);
}

#[test]
fn a_folder_copy_onto_a_drive_that_reads_two_names_as_one_fails_after_one_build() {
    let t = tempfile::tempdir().unwrap();
    let src = t.folder("Build");
    src.file("Makefile", "upper");
    src.file("makefile", "lower");
    let usb = t.folder("usb");
    let builds = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = builds.clone();
    // A case-folding drive: `makefile` finds the `Makefile` just copied.
    super::copy::BEFORE_ENTRY.set(Some(Box::new(move |to: &Path| {
        if to.file_name() == Some("makefile".as_ref()) {
            seen.set(seen.get() + 1);
            assert_eq!(seen.get(), 1, "the tree is built once");
            fs::write(to, "upper").unwrap();
        }
    })));
    let err = put_in(&src, "Build", false, &usb, DropOp::Copy, &[], &|_| None).unwrap_err();
    super::copy::BEFORE_ENTRY.take();
    assert_eq!(builds.get(), 1);
    let PutError::Io(e) = err else {
        panic!("an io error, got {err:?}");
    };
    assert_eq!(e.kind(), io::ErrorKind::InvalidFilename);
    assert_eq!(
        e.to_string(),
        "makefile: Its folder already holds a name this drive reads as the same."
    );
    assert_eq!(fs::read_dir(&usb).unwrap().count(), 0);
}

#[test]
fn a_failed_folder_copy_keeps_a_folder_put_at_its_name_while_it_ran() {
    let t = tempfile::tempdir().unwrap();
    let src = t.folder("src");
    src.file("a.txt", "1");
    src.file("b.txt", "2");
    let dest = t.path().join("copy");
    let (at, away) = (dest.clone(), t.path().join("away"));
    super::copy::BEFORE_ENTRY.set(Some(Box::new(move |to: &Path| {
        if to.file_name() == Some("a.txt".as_ref()) {
            fs::rename(&at, &away).unwrap();
            at.file("sub/keep.txt", "kept");
            at.file("b.txt", "kept");
        }
    })));
    let made = super::copy::build_dir(&src, Top::Follow, &dest, &AtomicBool::new(false));
    super::copy::BEFORE_ENTRY.take();
    assert!(made.is_err(), "b.txt is taken, so the copy fails");
    assert_eq!(fs::read_to_string(dest.join("sub/keep.txt")).unwrap(), "kept");
    assert_eq!(fs::read_to_string(dest.join("b.txt")).unwrap(), "kept");
}

#[test]
fn a_folder_copy_is_not_at_its_name_until_it_is_whole() {
    let t = tempfile::tempdir().unwrap();
    let src = t.folder("Reports");
    src.file("a.txt", "1");
    let dest = t.path().join("Copy");
    let stop = AtomicBool::new(false);
    land_part(
        &dest,
        |part| super::copy::build_dir(&src, Top::Follow, part, &stop).map(drop),
        |part| {
            assert!(!dest.exists());
            assert_eq!(fs::read_to_string(part.join("a.txt")).unwrap(), "1");
            Ok(())
        },
        &stop,
    )
    .unwrap();
    assert_eq!(fs::read_to_string(dest.join("a.txt")).unwrap(), "1");
    assert_eq!(fs::read_dir(t.path()).unwrap().count(), 2, "no part left");
}

#[test]
fn a_move_to_another_drive_whose_name_is_taken_during_the_flush_lands_numbered() {
    let shm = tempfile::tempdir_in("/dev/shm").unwrap();
    let t = tempfile::tempdir().unwrap();
    let dev = |p: &Path| fs::metadata(p).unwrap().dev();
    if dev(shm.path()) == dev(t.path()) {
        eprintln!("/dev/shm and the temp dir share a device: nothing to cross");
        return;
    }
    let src = shm.folder("Photos");
    src.file("a.jpg", "a");
    let theirs = t.path().join("Photos");
    let at = theirs.clone();
    super::put::IN_FLUSH.set(Some(Box::new(move || fs::create_dir(&at).unwrap())));
    let Landing { name, .. } = put_in_until(
        &src,
        "Photos",
        false,
        None,
        t.path(),
        DropOp::Move,
        &[],
        &|_| None,
        None,
        None,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(name, "Photos (2)");
    assert_eq!(fs::read_dir(&theirs).unwrap().count(), 0);
    assert_eq!(fs::read_to_string(t.path().join("Photos (2)/a.jpg")).unwrap(), "a");
    assert!(!src.exists());
    assert_eq!(fs::read_dir(t.path()).unwrap().count(), 2, "no part left");
}

#[test]
fn a_failed_copy_of_a_read_only_folder_leaves_nothing_behind() {
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("Module");
    let locked = src.join("a-locked");
    let bad = src.join("b-bad");
    locked.file("a.txt", "a");
    fs::write(&bad, "x").unwrap();
    fs::set_permissions(&bad, fs::Permissions::from_mode(0o000)).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
    let dest = t.path().join("Copy");
    let e = copy_dir_until(&src, Top::Follow, &dest, &AtomicBool::new(false)).unwrap_err();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
    assert!(!dest.exists());
}

#[test]
fn a_copy_of_a_folder_whose_listing_breaks_off_fails_and_names_that_folder() {
    let t = tempfile::tempdir().unwrap();
    let (src, dir) = (t.path().join("src"), t.path().join("to"));
    fs::create_dir_all(src.join("sub")).unwrap();
    fs::create_dir(&dir).unwrap();
    for n in ["a.txt", "b.txt"] {
        fs::write(src.join("sub").join(n), "x").unwrap();
    }
    super::erase::BREAKS_OFF.set(Some(fs::metadata(src.join("sub")).unwrap().ino()));
    let (text, _) = copy_failure(&src, &dir, None);
    super::erase::BREAKS_OFF.set(None);
    assert!(text.starts_with("Cannot copy 'src/sub': "), "{text}");
    assert_eq!(walkdir(&dir), Vec::<String>::new());
}

/// The box text of a failed copy of `src` into `dir`, and the error's kind.
fn copy_failure(src: &Path, dir: &Path, replace: Option<&Replacing>) -> (String, io::ErrorKind) {
    let err =
        put_in_with(src, "src", false, dir, DropOp::Copy, &[], &|_| None, replace).unwrap_err();
    let PutError::Io(e) = &err else {
        panic!("an io error, got {err:?}");
    };
    (DropOp::Copy.failure("src", &err).1, e.kind())
}

#[test]
fn a_failed_folder_copy_names_the_entry_by_its_path_under_the_folder() {
    let t = tempfile::tempdir().unwrap();
    let (src, dest) = (t.path().join("src"), t.path().join("dest"));
    fs::create_dir_all(src.join("sub")).unwrap();
    fs::create_dir(&dest).unwrap();
    let shut = |p: &Path, mode| fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
    let denied = "Access is denied";

    src.file("f200000", "x");
    shut(&src.join("f200000"), 0o000);
    assert_eq!(
        copy_failure(&src, &dest, None),
        (format!("Cannot copy 'src/f200000': {denied}."), io::ErrorKind::PermissionDenied)
    );
    fs::remove_file(src.join("f200000")).unwrap();

    src.file("sub/locked", "x");
    shut(&src.join("sub/locked"), 0o000);
    assert_eq!(
        copy_failure(&src, &dest, None),
        (format!("Cannot copy 'src/sub/locked': {denied}."), io::ErrorKind::PermissionDenied)
    );
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);

    fs::create_dir_all(dest.join("src")).unwrap();
    let onto = yes(Seen::of(&dest.join("src")));
    assert_eq!(
        copy_failure(&src, &dest, onto.as_ref()).0,
        format!("Cannot copy 'src/sub/locked': {denied}."),
        "a merge names the entry under the pasted folder too"
    );
    fs::remove_dir(dest.join("src")).unwrap();

    shut(&src, 0o000);
    let top = copy_failure(&src, &dest, None);
    shut(&src, 0o755);
    assert_eq!(top, (format!("Cannot copy 'src': {denied}."), io::ErrorKind::PermissionDenied));
}

#[test]
fn a_merge_paste_names_the_folder_it_cannot_read_by_its_path_under_the_folder() {
    let t = tempfile::tempdir().unwrap();
    let (src, dest) = (t.path().join("src"), t.path().join("dest"));
    fs::create_dir_all(src.join("a/sub")).unwrap();
    fs::create_dir_all(dest.join("src")).unwrap();
    let shut = |p: &Path, mode| fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
    let merge = || {
        let onto = yes(Seen::of(&dest.join("src")));
        copy_failure(&src, &dest, onto.as_ref())
    };
    let denied = "Access is denied";

    shut(&src.join("a"), 0o300);
    let got = merge();
    shut(&src.join("a"), 0o755);
    assert_eq!(got, (format!("Cannot copy 'src/a': {denied}."), io::ErrorKind::PermissionDenied));

    shut(&src.join("a/sub"), 0o300);
    let got = merge();
    shut(&src.join("a/sub"), 0o755);
    assert_eq!(
        got,
        (format!("Cannot copy 'src/a/sub': {denied}."), io::ErrorKind::PermissionDenied)
    );

    shut(&src, 0o300);
    let got = merge();
    shut(&src, 0o755);
    assert_eq!(got, (format!("Cannot copy 'src': {denied}."), io::ErrorKind::PermissionDenied));
    assert_eq!(fs::read_dir(dest.join("src")).unwrap().count(), 0);
}

#[test]
fn a_copied_read_only_folder_keeps_its_mode_but_off_a_disc() {
    for (disc, folder, file) in [(false, 0o555, 0o444), (true, 0o755, 0o644)] {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().canonicalize().unwrap().join("Module");
        src.file("locked/inner/a.txt", "a");
        let closed = ["locked/inner/a.txt", "locked/inner", "locked"];
        for (name, mode) in closed.iter().zip([0o444, 0o555, 0o555]) {
            fs::set_permissions(src.join(name), fs::Permissions::from_mode(mode)).unwrap();
        }
        if disc {
            closed[1..].iter().for_each(|name| on_share(&src.join(name), Share::Disc));
        }
        let dest = t.path().join("Copy");
        copy_dir_all(&src, &dest).unwrap();
        let mode = |name| fs::metadata(dest.join(name)).unwrap().permissions().mode() & 0o777;
        assert_eq!(closed.map(mode), [file, folder, folder], "disc: {disc}");
        assert_eq!(fs::read_to_string(dest.join("locked/inner/a.txt")).unwrap(), "a");
        for p in [&src, &dest] {
            for name in &closed[1..] {
                fs::set_permissions(p.join(name), fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
    }
}

#[test]
fn copy_dir_all_leaves_an_existing_destination_alone() {
    let t = tempfile::tempdir().unwrap();
    let src = t.folder("Reports");
    src.file("new.txt", "new");
    let dest = t.folder("Taken");
    dest.file("old.txt", "old");

    let e = copy_dir_all(&src, &dest).unwrap_err();

    assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read_to_string(dest.join("old.txt")).unwrap(), "old");
    assert!(!dest.join("new.txt").exists());
}

#[test]
fn zip_members_take_a_name_like_an_option_as_a_name() {
    // bsdtar reads `-C` and `@` even past the double dash.
    let paths: [PathBuf; 4] = ["/d/-x".into(), "/d/-Cy".into(), "/d/@z".into(), "/d/a-b".into()];
    let (dir, names) = members(&paths);
    assert_eq!(dir, Path::new("/d"));
    assert_eq!(names, ["./-x", "./-Cy", "./@z", "a-b"]);
}

#[test]
fn mount_root_is_a_device_change_from_the_parent() {
    assert!(mount_root(0x803, 0x801), "a directory on another device is a mount root");
    assert!(!mount_root(0x801, 0x801), "a directory on its parent's device is not");
}

#[test]
fn a_subvolume_is_renamed_and_named_as_one_where_it_cannot_go() {
    use crate::trash::move_to_free;
    let t = tempfile::tempdir().unwrap();
    let (vms, moved) = (t.path().join("home/VMs"), t.path().join("home/Machines"));
    fs::create_dir_all(&vms).unwrap();
    let home = t.path().join("home");
    super::mounts::OWN_DEVICE.set(Some(vms.clone()));
    let refused = |r: io::Result<()>| r.unwrap_err().to_string();
    let cannot = "which Explorer cannot delete, merge or move to another drive";
    assert_eq!(
        refused(refuse_mount_point(&vms)),
        format!("{} is a btrfs subvolume, {cannot}", vms.display())
    );
    assert_eq!(
        refused(refuse_holding_mount(&home)),
        format!("{} contains the btrfs subvolume {}, {cannot}", home.display(), vms.display())
    );
    let (path, _) = crate::dialogops::deletable(&[home.clone(), vms.clone()], false).unwrap_err();
    assert_eq!(path, vms);
    move_to_free(&vms, &moved).unwrap();
    super::mounts::OWN_DEVICE.set(None);
    assert!(moved.is_dir() && !vms.exists());

    let proc = Path::new("/proc");
    for refused in [refused(refuse_mount_point(proc)), refused(move_to_free(proc, &vms))] {
        assert_eq!(refused, "/proc is the root of a mounted drive");
    }
}

#[test]
fn a_drive_is_mounted_where_the_table_lists_it_or_the_mount_id_changes() {
    let at = Path::new("/home/ann/VMs");
    let ids = |own: Option<u64>| move |p: &Path| if p == at { own } else { Some(30) };
    let listed = [at.to_path_buf()];
    for (mounts, own, mounted) in [
        (&listed[..], Some(30), Some(true)),
        (&[], Some(31), Some(true)),
        (&[], Some(30), Some(false)),
        (&[], None, None),
    ] {
        let got = super::mounts::mounted_in(at, mounts, &ids(own));
        assert_eq!(got, mounted, "{mounts:?} {own:?}");
    }
}

#[test]
fn is_mount_point_takes_the_root_and_not_a_plain_folder_or_a_link() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.folder("Plain");
    let link = t.path().join("Root link");
    std::os::unix::fs::symlink("/", &link).unwrap();

    assert!(is_mount_point(Path::new("/")));
    assert!(!is_mount_point(&dir));
    assert!(!is_mount_point(&link));
    assert!(!is_mount_point(&t.path().join("gone")));
    assert!(refuse_mount_point(&dir).is_ok());
    assert_eq!(refuse_mount_point(Path::new("/")).unwrap_err().kind(), io::ErrorKind::ResourceBusy);
}

#[test]
fn mount_under_finds_a_folder_on_another_device_and_skips_links() {
    // `Mounted` stands in for a mount: the lookup puts it and what is under it on device 2.
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("Stuff");
    let mounted = root.join("Docs").join("Mounted");
    fs::create_dir_all(mounted.join("deep")).unwrap();
    root.file("a.txt", "a");
    let linked = t.folder("Linked");
    std::os::unix::fs::symlink(&mounted, linked.join("to mount")).unwrap();
    let dev_of = |p: &Path| Ok(if p.starts_with(&mounted) { 2 } else { 1 });

    let walk = |root: &Path, dev_of: &dyn Fn(&Path) -> std::io::Result<u64>| {
        mount_under(root, Some(dev_of), &[]).unwrap()
    };
    assert_eq!(walk(&root, &dev_of), Some(mounted.clone()));
    assert_eq!(walk(&linked, &dev_of), None);
    assert_eq!(walk(&root.join("a.txt"), &dev_of), None);
    assert_eq!(walk(&root, &|_: &Path| Ok(1)), None);
    assert!(refuse_holding_mount(&root).is_ok());
}

#[test]
fn the_search_for_a_mount_steps_per_folder() {
    // Steps keep a slow drive from reading as stuck.
    let t = tempfile::tempdir().unwrap();
    fs::create_dir_all(t.path().join("a/b")).unwrap();
    fs::create_dir_all(t.path().join("c")).unwrap();
    let m = std::sync::Arc::new(crate::progress::Meter::default());
    let found = crate::progress::metered(&m, || {
        mount_under(t.path(), Some(&|_: &Path| Ok(1)), &[]).unwrap()
    });
    assert_eq!((found, m.stirring().0), (None, 4), "the root, a, a/b and c");
}

#[test]
fn mount_under_finds_a_mount_table_entry_at_or_under_the_folder() {
    // A bind mount on the same drive shows only in the mount table.
    let t = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(t.path()).unwrap().join("Public");
    fs::create_dir_all(root.join("inner")).unwrap();
    let table = |entries: &[PathBuf]| mount_under(&root, None, entries).unwrap();

    assert_eq!(table(&[PathBuf::from("/"), root.join("inner")]), Some(root.join("inner")));
    assert_eq!(table(std::slice::from_ref(&root)), Some(root.clone()));
    assert_eq!(table(&[root.with_file_name("Public2")]), None);
    assert_eq!(table(&[]), None);
    let linked = t.path().join("link");
    std::os::unix::fs::symlink(&root, &linked).unwrap();
    assert_eq!(
        mount_under(&linked, None, &[root.join("inner")]).unwrap(),
        None,
        "a link holds nothing"
    );
}

#[test]
fn erase_removes_a_plain_folder_and_only_the_link_of_a_link() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("Folder");
    dir.file("sub/a.txt", "a");
    let link = t.path().join("Link");
    std::os::unix::fs::symlink(&dir, &link).unwrap();

    erase(&link).unwrap();
    assert!(!link.exists() && dir.join("sub/a.txt").exists());
    erase(&dir).unwrap();
    assert!(!dir.exists());
}

#[test]
fn trash_in_keeps_a_record_and_takes_a_gone_path_as_done() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("Trash");
    let file = t.file("notes.txt", "n");

    trash_in(&root, &file).unwrap();

    assert!(!file.exists());
    assert_eq!(fs::read_to_string(root.join("files/notes.txt")).unwrap(), "n");
    let info = fs::read_to_string(root.join("info/notes.txt.trashinfo")).unwrap();
    assert_eq!(crate::trash::original_path(&info, None).as_deref(), Some(file.as_path()));
    trash_in(&root, &file).expect("a gone path is already deleted");
}

#[test]
fn delete_erases_a_name_that_is_not_utf8() {
    let t = tempfile::tempdir().unwrap();
    let raw = t.path().join(std::ffi::OsStr::from_bytes(b"a\xffb.txt"));
    let lossy = t.path().join("a\u{fffd}b.txt");
    fs::write(&raw, "raw").unwrap();
    fs::write(&lossy, "lossy").unwrap();

    let mut trashing = crate::trash::Trashing::begin();
    let plan = crate::bincap::Plan::Erase(Marked::at(&raw));
    delete(&raw, plan, &mut trashing).unwrap();

    assert!(!raw.exists());
    assert_eq!(fs::read_to_string(&lossy).unwrap(), "lossy");
}

#[test]
fn modifier_op_takes_ctrl_shift_and_alt() {
    assert_eq!(modifier_op(false, false, false), None);
    assert_eq!(modifier_op(true, false, false), Some(DropOp::Copy));
    assert_eq!(modifier_op(false, true, false), Some(DropOp::Move));
    assert_eq!(modifier_op(false, false, true), Some(DropOp::Shortcut));
    assert_eq!(modifier_op(true, true, false), Some(DropOp::Shortcut));
    assert_eq!(modifier_op(true, false, true), Some(DropOp::Shortcut));
}

fn set_user_test(path: &Path) {
    let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: both strings are NUL-terminated and the value is one byte.
    let rc =
        unsafe { libc::setxattr(c.as_ptr(), c"user.test".as_ptr(), c"1".as_ptr().cast(), 1, 0) };
    assert_eq!(rc, 0, "{}: {}", path.display(), io::Error::last_os_error());
}

fn user_test(path: &Path) -> Option<Vec<u8>> {
    let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    let mut buf = [0u8; 8];
    // SAFETY: both strings are NUL-terminated and `buf` is writable for its length.
    let n = unsafe {
        libc::getxattr(c.as_ptr(), c"user.test".as_ptr(), buf.as_mut_ptr().cast(), buf.len())
    };
    usize::try_from(n).ok().map(|n| buf[..n].to_vec())
}

fn an_hour_ago() -> std::time::SystemTime {
    std::time::SystemTime::now() - std::time::Duration::from_secs(3600)
}

fn set_mtime(path: &Path, t: std::time::SystemTime) {
    fs::File::open(path).unwrap().set_times(fs::FileTimes::new().set_modified(t)).unwrap();
}

#[test]
fn copy_new_keeps_the_mtime_and_xattrs() {
    let t = tempfile::tempdir().unwrap();
    let from = t.file("photo.jpg", "jpeg");
    set_user_test(&from);
    set_mtime(&from, an_hour_ago());
    let to = t.path().join("copy.jpg");

    copy_new(&from, Top::Follow, &to).unwrap();

    let modified = |p: &Path| fs::metadata(p).unwrap().modified().unwrap();
    assert_eq!(modified(&to), modified(&from));
    assert_eq!(user_test(&to).as_deref(), Some(&b"1"[..]));
}

#[test]
fn copy_dir_all_keeps_folder_modes_and_mtimes() {
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("private");
    let inner = src.folder("inner");
    inner.file("a.txt", "a");
    fs::set_permissions(&inner, fs::Permissions::from_mode(0o2750)).unwrap();
    fs::set_permissions(&src, fs::Permissions::from_mode(0o700)).unwrap();
    set_mtime(&inner, an_hour_ago());
    set_mtime(&src, an_hour_ago());
    let dest = t.path().join("copy");

    copy_dir_all(&src, &dest).unwrap();

    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode(&dest), 0o700);
    assert_eq!(mode(&dest.join("inner")), 0o2750, "a subfolder keeps setgid");
    let modified = |p: &Path| fs::metadata(p).unwrap().modified().unwrap();
    assert_eq!(modified(&dest), modified(&src));
    assert_eq!(modified(&dest.join("inner")), modified(&inner));
}

#[test]
fn a_copy_off_a_drive_carries_no_attributes_and_no_trust() {
    let t = tempfile::tempdir().unwrap();
    let from = t.file("app.desktop", "[Desktop Entry]\nType=Application\nExec=true\n");
    crate::apps::set_trusted(&from).unwrap();
    set_user_test(&from);
    let copy = |name: &str, from_drive: bool| {
        let to = t.path().join(name);
        fs::copy(&from, &to).unwrap();
        let file = fs::OpenOptions::new().write(true).open(&to).unwrap();
        let from_file = fs::File::open(&from).unwrap();
        super::fileio::copy_xattrs_as(&from, &file, from_drive, Some(&from_file));
        to
    };
    let off = copy("off.desktop", true);
    assert_eq!(user_test(&off), None);
    assert!(crate::apps::read_trusted(&off).is_none());
    let local = copy("local.desktop", false);
    assert_eq!(user_test(&local).as_deref(), Some(&b"1"[..]));
    assert!(crate::apps::read_trusted(&local).is_some(), "the trust marker is made anew");
}

#[test]
fn a_copy_leaves_a_drive_only_from_a_drive_mount_onto_another_mount() {
    use super::fileio::off_a_drive;
    // A btrfs drive: the table lists the mount's 0:61, while each subvolume's files report a
    // device number of their own.
    let info = &b"36 1 8:2 / / rw - ext4 /dev/sda2 rw\n\
        90 36 8:17 / /run/media/u/STICK rw - vfat /dev/sdb1 rw\n\
        95 36 0:61 / /run/media/u/SSD rw - btrfs /dev/sdc1 rw\n"[..];
    let (root, stick, ssd) = (Some(36), Some(90), Some(95));
    assert!(off_a_drive(Some(info), stick, root));
    assert!(off_a_drive(Some(info), ssd, root), "off the btrfs drive");
    assert!(!off_a_drive(Some(info), stick, stick), "within the drive");
    assert!(!off_a_drive(Some(info), root, stick), "onto the drive");
    assert!(off_a_drive(Some(info), Some(7), root), "a mount the table lacks");
    assert!(off_a_drive(None, stick, root), "no table");
    assert!(off_a_drive(Some(info), None, root), "a source with no mount id");
    assert!(off_a_drive(Some(info), None, None), "two unknown mounts");
}

#[test]
fn a_paths_mount_id_is_its_open_files() {
    let t = tempfile::tempdir().unwrap();
    let file = t.file("a", "");
    let id = super::fileio::mount_id(fs::File::open(&file).unwrap());
    assert!(id.is_some());
    assert_eq!(super::fileio::path_mount_id(&file), id);
    assert_eq!(super::fileio::path_mount_id(&t.path().join("gone")), None);
}

#[test]
fn a_files_mount_id_names_the_mount_it_is_on() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().canonicalize().unwrap();
    let id = super::fileio::mount_id(fs::File::open(&path).unwrap()).expect("a mount id");
    let info = fs::read("/proc/self/mountinfo").unwrap();
    let mount = crate::places::mount_by_id(&info, id).expect("the table lists the mount");
    let point = mount.point();
    assert!(path.starts_with(&point), "{} on {}", path.display(), point.display());
}

#[test]
fn copy_new_keeps_a_read_only_launcher_trusted() {
    let t = tempfile::tempdir().unwrap();
    let from = t.file("app.desktop", "[Desktop Entry]\nType=Application\nExec=true\n");
    crate::apps::set_trusted(&from).unwrap();
    fs::set_permissions(&from, fs::Permissions::from_mode(0o555)).unwrap();
    let to = t.path().join("copy.desktop");

    copy_new(&from, Top::Follow, &to).unwrap();

    assert!(crate::apps::read_trusted(&to).is_some());
    assert_eq!(fs::metadata(&to).unwrap().permissions().mode() & 0o7777, 0o555);
}

#[test]
fn a_copied_file_drops_its_set_id_bits() {
    let t = tempfile::tempdir().unwrap();
    let (share, mine) = (t.path().join("share"), t.path().join("mine"));
    fs::create_dir_all(share.join("tools")).unwrap();
    fs::create_dir_all(&mine).unwrap();
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o7777;
    for file in [share.join("tools/sh"), share.join("one")] {
        fs::write(&file, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o6755)).unwrap();
    }
    let paste = |name: &str| {
        let sc = |_: &str| None;
        put_in(&share.join(name), name, false, &mine, DropOp::Copy, &[], &sc).unwrap();
    };
    paste("tools");
    paste("one");
    copy_new(&share.join("one"), Top::Follow, &mine.join("two")).unwrap();

    assert_eq!(mode(&mine.join("tools/sh")), 0o755, "a pasted folder's file");
    assert_eq!(mode(&mine.join("one")), 0o755, "a pasted file");
    assert_eq!(mode(&mine.join("two")), 0o755, "a new copy");
}

#[test]
fn a_copy_of_a_trusted_launcher_written_over_in_place_trusts_only_its_trusted_text() {
    use crate::apps::tests::{Flipping, trusted_good};
    let t = tempfile::tempdir().unwrap();
    let from = trusted_good(t.path());
    let _flip = Flipping::over(&from);
    for n in 0..300 {
        let to = t.path().join(format!("copy{n}.desktop"));
        copy_new(&from, Top::Follow, &to).unwrap();
        if let Some(text) = crate::apps::read_trusted(&to) {
            assert_eq!(text, crate::apps::tests::GOOD);
        }
        fs::remove_file(&to).unwrap();
    }
}

#[test]
fn a_failed_save_says_why_without_the_errno() {
    const FAT: u64 = 0x4d44;
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().display();
    let said = |name: &str, errno| {
        let path = dir.path().join(name);
        save_why(&path, &save_error(&path, io::Error::from_raw_os_error(errno)))
    };
    let shut = format!("you do not have permission to save in {at}.");
    assert_eq!(said("a.txt", libc::EACCES), shut);
    assert_eq!(said("a.txt", libc::EROFS), format!("{at} is on a read-only drive."));
    assert_eq!(said("a.txt", libc::ENOSPC), "the drive is full.");
    assert_eq!(said("a.txt", libc::ENOENT), format!("{at} no longer exists."));
    FS_TYPE.set(Some(FAT));
    let unfit = said("a:b.txt", libc::EINVAL);
    FS_TYPE.set(None);
    assert_eq!(unfit, "This drive cannot hold a name with the character ':'.");
    let stick = dir.folder("STICK");
    crate::places::PULLED.set(Some(stick));
    let pulled = said("STICK/a.txt", libc::ENOENT);
    crate::places::PULLED.set(None);
    assert_eq!(pulled, "the drive STICK is not connected.");
}

#[test]
fn a_failed_save_names_the_folder_as_picked_through_a_linked_folder() {
    let dir = tempfile::tempdir().unwrap();
    let (real, linked) = (dir.path().join("real"), dir.path().join("pics"));
    real.file("b.png", b"old");
    std::os::unix::fs::symlink(&real, &linked).unwrap();
    std::os::unix::fs::symlink("b.png", real.join("link.png")).unwrap();
    let other = dir.folder("other");
    std::os::unix::fs::symlink(real.join("b.png"), other.join("planted.png")).unwrap();
    let share = dir.path().join("gvfs/smb-share:server=nas,share=public");
    let denied = || io::Error::from(io::ErrorKind::PermissionDenied);
    let refused =
        |link: PathBuf| io::Error::new(io::ErrorKind::PermissionDenied, LinkRefused { link });
    for (to, e, named, case) in [
        (linked.join("b.png"), denied(), &linked, "a linked folder is named as picked"),
        (linked.join("link.png"), denied(), &real, "a linked file is named where it leads"),
        (
            other.join("planted.png"),
            refused(other.join("planted.png")),
            &other,
            "a refused link is named by its own folder",
        ),
        (
            linked.join("link.png"),
            refused(real.join("hop.png")),
            &real,
            "a link refused at a later hop is named by its own folder",
        ),
        (share.join("b.png"), denied(), &"public on nas".into(), "a share by its name"),
    ] {
        let why = format!("you do not have permission to save in {}.", named.display());
        assert_eq!(save_why(&to, &e), why, "{case}");
    }
}

/// [`super::write_document_with`] over what is there now.
fn write_document_with(
    path: &Path,
    fill: impl FnOnce(&fs::File) -> io::Result<()>,
) -> io::Result<()> {
    let there = stat_there(path)?;
    super::write_document_with(path, there.as_ref(), fill)
}

fn write_document(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_document_with(path, |mut f| f.write_all(bytes))
}

#[test]
fn write_document_keeps_the_mode() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    let real = dir.file("real.txt", "old");
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    write_document(&real, b"new").expect("save");
    assert_eq!(std::fs::read_to_string(&real).expect("read"), "new");
    assert_eq!(std::fs::metadata(&real).expect("stat").permissions().mode() & 0o777, 0o600);

    assert!(
        std::fs::read_dir(dir)
            .expect("dir")
            .flatten()
            .all(|e| { !e.file_name().to_string_lossy().ends_with(".tmp") })
    );

    let mode = |p: &Path| std::fs::metadata(p).expect("stat").permissions().mode() & 0o777;
    let (probe, fresh) = (dir.join("probe"), dir.join("fresh.txt"));
    std::fs::File::create(&probe).expect("create");
    write_document(&fresh, b"new").expect("save");
    assert_eq!(mode(&fresh), mode(&probe), "a new document gets the mode any new file gets");
}

/// A temp dir whose `doc` is this thread's document portal root, with `doc/id/dir` made in it.
fn document_portal() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().join("doc");
    std::fs::create_dir_all(root.join("id/dir")).expect("mkdir");
    std::fs::create_dir(tmp.path().join("outside")).expect("mkdir");
    crate::dropdata::DOCUMENT_ROOT.set(Some(root.clone()));
    (tmp, root)
}

fn is_empty_dir(dir: &Path) -> bool {
    std::fs::read_dir(dir).expect("dir").next().is_none()
}

#[test]
fn write_document_below_the_document_root_writes_and_keeps_mode() {
    let (_tmp, root) = document_portal();
    let doc = root.file("id/dir/a.txt", "old");
    std::fs::set_permissions(&doc, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    write_document(&doc, b"new").expect("save");
    assert_eq!(std::fs::read_to_string(&doc).expect("read"), "new");
    assert_eq!(std::fs::metadata(&doc).expect("stat").permissions().mode() & 0o777, 0o600);
    let fresh = root.join("id/dir/b.txt");
    write_document(&fresh, b"b").expect("save a new file");
    assert_eq!(std::fs::read_to_string(&fresh).expect("read"), "b");
}

#[test]
fn write_document_below_the_document_root_refuses_a_linked_folder() {
    let (tmp, root) = document_portal();
    let outside = tmp.path().join("outside");
    std::os::unix::fs::symlink(&outside, root.join("id/dir/link")).expect("symlink");
    assert!(write_document(&root.join("id/dir/link/a.txt"), b"new").is_err());
    assert!(write_in_place(&root.join("id/dir/link/a.txt"), |_| Ok(())).is_err());
    assert!(write_document_making_folders(&root.join("id/dir/link/a.txt"), None, b"new").is_err());
    assert!(is_empty_dir(&outside));
}

#[test]
fn write_document_below_the_document_root_refuses_a_folder_turned_into_a_link() {
    let (tmp, root) = document_portal();
    let doc = root.file("id/dir/a.txt", "old");
    let opened = std::fs::File::open(&doc).expect("open");
    std::fs::rename(root.join("id/dir"), root.join("id/moved")).expect("move");
    let outside = tmp.path().join("outside");
    std::os::unix::fs::symlink(&outside, root.join("id/dir")).expect("symlink");
    assert!(write_document(&doc, b"new").is_err());
    drop(opened);
    assert!(is_empty_dir(&outside));
    assert_eq!(std::fs::read_to_string(root.join("id/moved/a.txt")).expect("read"), "old");
}

#[test]
fn write_document_below_the_document_root_refuses_a_link_as_the_file() {
    let (tmp, root) = document_portal();
    let target = tmp.file("outside/target.txt", "kept");
    let link = root.join("id/dir/a.txt");
    std::os::unix::fs::symlink(&target, &link).expect("symlink");
    let refused = write_document(&link, b"new").expect_err("a link is refused");
    assert_eq!(refused.raw_os_error(), Some(libc::ELOOP));
    assert!(write_in_place(&link, |_| Ok(())).is_err());
    assert_eq!(std::fs::read_to_string(&target).expect("read"), "kept");
    assert!(std::fs::symlink_metadata(&link).expect("lstat").file_type().is_symlink());
}

#[test]
fn write_document_below_the_document_root_makes_no_folder() {
    let (_tmp, root) = document_portal();
    let doc = root.join("id/new/a.txt");
    assert!(write_document_making_folders(&doc, None, b"new").is_err());
    assert!(!root.join("id/new").exists());
}

#[test]
fn write_document_refuses_a_path_reaching_the_document_root_through_dot_dot() {
    let (tmp, root) = document_portal();
    let outside = tmp.path().join("outside");
    std::os::unix::fs::symlink(&outside, root.join("id/dir/link")).expect("symlink");
    let doc = outside.join("../doc/id/dir/link/a.txt");
    let refused = write_document(&doc, b"new").expect_err("a path through .. is refused");
    assert_eq!(refused.kind(), std::io::ErrorKind::PermissionDenied);
    assert!(write_in_place(&doc, |_| Ok(())).is_err());
    assert!(is_empty_dir(&outside));
}

#[test]
fn write_atomic_through_a_dangling_link_creates_its_target_and_keeps_the_link() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    std::fs::create_dir(dir.join("conf")).expect("mkdir");
    std::fs::create_dir_all(dir.join("dotfiles/gtk")).expect("mkdir");
    let link = dir.join("conf/bookmarks");
    std::os::unix::fs::symlink("../dotfiles/gtk/bookmarks", &link).expect("symlink");
    write_atomic(&link, b"a\n").expect("save");
    assert!(std::fs::symlink_metadata(&link).expect("lstat").file_type().is_symlink());
    assert_eq!(std::fs::read_to_string(dir.join("dotfiles/gtk/bookmarks")).expect("read"), "a\n");
}

#[test]
fn write_atomic_through_a_link_into_a_missing_folder_refuses_and_makes_none() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    std::fs::create_dir_all(dir.join("conf")).expect("mkdir");
    std::fs::create_dir(dir.join("nas")).expect("mkdir");
    let link = dir.join("conf/bookmarks");
    std::os::unix::fs::symlink(dir.join("nas/dotfiles/bookmarks"), &link).expect("symlink");
    let e = write_atomic(&link, b"a\n").expect_err("refused");
    assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
    assert_eq!(std::fs::read_dir(dir.join("nas")).expect("dir").count(), 0);
    assert!(std::fs::symlink_metadata(&link).expect("lstat").file_type().is_symlink());
}

#[test]
fn an_edit_clears_old_temp_files_of_its_file() {
    type Edit = fn(&Path, &str);
    let edits: [Edit; 2] = [
        |file, line| drop(locked_edit(file, false, |_| Ok::<_, ()>(line.into())).unwrap().unwrap()),
        |file, line| {
            crate::pins::edit_at(file, |b| !line.is_empty() && b.pin(Path::new("/srv/a"))).unwrap();
        },
    ];
    for edit in edits {
        let dir = tempfile::tempdir().unwrap();
        let [file, old, fresh, other] = [
            "bookmarks",
            ".bookmarks.0123456789abcdef.tmp",
            ".bookmarks.fedcba9876543210.tmp",
            ".bookmarks.mine.tmp",
        ]
        .map(|name| dir.path().join(name));
        for f in [&old, &fresh, &other] {
            fs::write(f, "file:///half").unwrap();
        }
        for f in [&old, &other] {
            let two_hours_ago =
                std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 60 * 60);
            fs::File::options().write(true).open(f).unwrap().set_modified(two_hours_ago).unwrap();
        }
        edit(&file, "");
        assert!(old.exists(), "an edit that changes nothing clears nothing");
        edit(&file, "file:///srv/a\n");
        assert!(!old.exists());
        assert!(fresh.exists(), "it may be another writer's, mid-write");
        assert!(other.exists(), "a name no write gives its temp file stays");
    }
}

#[test]
fn write_document_replaces_a_symlink_target_and_writes_hard_links_in_place() {
    let dir = std::env::temp_dir().join(format!("reprisefs-document-links-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("store")).expect("mkdir");
    let real = dir.join("store/doc.txt");
    let link = dir.join("doc.txt");
    std::fs::write(&real, "old").expect("write");
    std::os::unix::fs::symlink("store/doc.txt", &link).expect("symlink");
    let before = std::fs::metadata(&real).expect("stat").ino();

    write_document(&link, b"new").expect("save");

    let lstat = std::fs::symlink_metadata(&link).expect("lstat");
    assert!(lstat.file_type().is_symlink());
    assert_eq!(std::fs::read_to_string(&real).expect("read"), "new");
    assert_ne!(
        std::fs::metadata(&real).expect("stat").ino(),
        before,
        "the target is a new inode renamed over the old one"
    );

    let other = dir.join("store/other.txt");
    std::fs::hard_link(&real, &other).expect("hard link");
    let before = std::fs::metadata(&real).expect("stat").ino();
    write_document(&other, b"both").expect("save");
    assert_eq!(std::fs::metadata(&real).expect("stat").ino(), before);
    assert_eq!(std::fs::read_to_string(&real).expect("read"), "both");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn write_document_keeps_xattrs_but_drops_the_trust_marker() {
    let dir = std::env::temp_dir().join(format!("reprisefs-document-xattr-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let doc = dir.file("doc.txt", "old");
    set_user_test(&doc);
    crate::apps::set_trusted(&doc).unwrap();

    write_document(&doc, b"new").expect("save");

    assert_eq!(std::fs::read_to_string(&doc).expect("read"), "new");
    assert_eq!(user_test(&doc).as_deref(), Some(&b"1"[..]));
    assert!(!crate::apps::looks_allowed(&doc), "no marker");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn write_document_refuses_a_read_only_file() {
    let dir = std::env::temp_dir().join(format!("reprisefs-document-ro-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let doc = dir.file("doc.txt", "old");
    std::fs::set_permissions(&doc, std::fs::Permissions::from_mode(0o444)).expect("chmod");

    let err = write_document(&doc, b"new").expect_err("save must fail");

    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(std::fs::read_to_string(&doc).expect("read"), "old");
    assert_eq!(std::fs::read_dir(&dir).expect("dir").count(), 1);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn is_read_only_is_true_for_a_file_without_write_permission() {
    let dir = tempfile::tempdir().expect("tempdir");
    let doc = dir.file("doc.txt", "old");
    assert!(!is_read_only(&doc));
    assert!(!is_read_only(&dir.path().join("missing.txt")));
    std::fs::set_permissions(&doc, std::fs::Permissions::from_mode(0o400)).expect("chmod");
    let root = std::fs::OpenOptions::new().write(true).open(&doc).is_ok();
    assert_eq!(is_read_only(&doc), !root);
}

#[test]
fn write_document_fills_a_file_with_no_name_so_a_kill_leaves_none() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let doc = tmp.file("doc.txt", "old");
    let names = || {
        let mut n: Vec<_> = (std::fs::read_dir(tmp.path()).expect("list"))
            .map(|e| e.expect("entry").file_name())
            .collect();
        n.sort();
        n
    };
    write_document_with(&doc, |mut f| {
        assert_eq!(names(), ["doc.txt"]);
        f.write_all(b"new")
    })
    .expect("save");
    assert_eq!(std::fs::read_to_string(&doc).expect("read"), "new");
    assert_eq!(names(), ["doc.txt"]);

    on_share(tmp.path(), Share::Numbered);
    let other = tmp.path().join("other.txt");
    write_document_with(&other, |mut f| {
        assert_eq!(names().len(), 2, "on an SMB share it has one");
        f.write_all(b"new")
    })
    .expect("save");
    assert_eq!(std::fs::read_to_string(&other).expect("read"), "new");
    assert_eq!(names(), ["doc.txt", "other.txt"]);
}

#[test]
fn write_document_writes_in_place_in_a_folder_it_cannot_write() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.folder("shared");
    let doc = dir.file("doc.txt", "old");
    let before = std::fs::metadata(&doc).expect("stat").ino();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("chmod");
    write_document(&doc, b"new").expect("save");
    assert_eq!(std::fs::read_to_string(&doc).expect("read"), "new");
    assert_eq!(std::fs::metadata(&doc).expect("stat").ino(), before);
    let failed = write_in_place(&doc, |mut f| {
        f.write_all(b"half")?;
        Err(std::io::Error::other("disk full"))
    });
    assert!(failed.is_err());
    assert_eq!(
        std::fs::read_to_string(&doc).expect("read"),
        "new",
        "the old bytes held in memory are put back"
    );
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("chmod");
}

#[test]
fn write_document_writes_another_users_file_in_place_so_it_keeps_its_owner() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let doc = tmp.file("doc.txt", "old");
    std::fs::set_permissions(&doc, std::fs::Permissions::from_mode(0o664)).expect("chmod");
    let before = std::fs::metadata(&doc).expect("stat");
    super::fileio::EUID.set(Some(before.uid() + 1));

    write_document(&doc, b"new").expect("save");
    let failed = write_document_with(&doc, |mut f| {
        f.write_all(b"half")?;
        Err(std::io::Error::other("disk full"))
    });
    super::fileio::EUID.set(None);

    let after = std::fs::metadata(&doc).expect("stat");
    assert_eq!(after.ino(), before.ino());
    assert_eq!(after.mode(), before.mode());
    assert_eq!(failed.expect_err("the write failed").to_string(), "disk full");
    assert_eq!(
        std::fs::read_to_string(&doc).expect("read"),
        "new",
        "a failed write puts the old bytes back"
    );
    let names: Vec<_> = (std::fs::read_dir(tmp.path()).expect("list"))
        .map(|e| e.expect("entry").file_name())
        .collect();
    assert_eq!(names, ["doc.txt"]);
}

/// A document `doc.txt` holding "old" with `mode`, in a fresh folder.
fn old_doc(mode: u32) -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let doc = tmp.file("doc.txt", "old");
    std::fs::set_permissions(&doc, std::fs::Permissions::from_mode(mode)).expect("chmod");
    (tmp, doc)
}

#[test]
fn a_save_on_a_full_drive_that_hides_it_keeps_the_old_text() {
    use crate::progress::Hidden;
    let full = io::ErrorKind::StorageFull;
    for (hidden, want) in
        [(Hidden::Error, full), (Hidden::Cut, full), (Hidden::Open, io::ErrorKind::Other)]
    {
        let (tmp, doc) = old_doc(0o644);
        let there = fs::symlink_metadata(&doc).unwrap();
        let save = || super::write_document(&doc, Some(&there), None, b"new");
        let saved = crate::testfs::hiding(hidden, 40 << 10, save);
        assert_eq!(saved.unwrap_err().kind(), want, "{hidden:?}");
        assert_eq!(texts(tmp.path()), BTreeMap::from([("doc.txt".into(), "old".into())]));
    }
}

fn texts(dir: &Path) -> BTreeMap<String, String> {
    (std::fs::read_dir(dir).expect("list"))
        .map(|e| e.expect("entry"))
        .map(|e| {
            let text = std::fs::read_to_string(e.path()).expect("read");
            (e.file_name().to_string_lossy().into_owned(), text)
        })
        .collect()
}

#[test]
fn a_save_on_a_drive_without_modes_replaces_the_file_and_opens_it_to_no_one_else() {
    for errno in [libc::EOPNOTSUPP, libc::ENOSYS] {
        let (tmp, doc) = old_doc(0o600);
        super::fileio::MODE_FAILS.set(Some(errno));
        let saved = write_document(&doc, b"new");
        let atomic = write_atomic(&doc, b"newer");
        super::fileio::MODE_FAILS.set(None);
        saved.expect("a document saves");
        atomic.expect("a settings file saves");
        assert_eq!(texts(tmp.path()), [("doc.txt".into(), "newer".into())].into());
        let mode = std::fs::metadata(&doc).expect("stat").mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
    }
}

#[test]
fn a_save_whose_mode_is_refused_writes_in_place_and_keeps_the_mode() {
    let (tmp, doc) = old_doc(0o664);
    let before = std::fs::metadata(&doc).expect("stat");
    super::fileio::MODE_FAILS.set(Some(libc::EPERM));
    let saved = write_document(&doc, b"new");
    super::fileio::MODE_FAILS.set(None);
    saved.expect("saved");
    let after = std::fs::metadata(&doc).expect("stat");
    assert_eq!((after.ino(), after.mode()), (before.ino(), before.mode()));
    assert_eq!(texts(tmp.path()), [("doc.txt".into(), "new".into())].into());
}

#[test]
fn a_save_on_a_drive_that_cannot_rename_over_a_file_writes_in_place() {
    for fs in [0xef53, 0x6969] {
        let (tmp, doc) = old_doc(0o644);
        super::fileio::RENAME_FAILS.set(&[(libc::EEXIST, false)]);
        FS_TYPE.set(Some(fs));
        let saved = write_document(&doc, b"new");
        FS_TYPE.set(None);
        saved.unwrap_or_else(|e| panic!("{fs:x}: {e}"));
        assert_eq!(texts(tmp.path()), [("doc.txt".into(), "new".into())].into(), "{fs:x}");
    }
}

#[test]
fn a_save_lets_go_of_the_old_file_before_its_last_look_on_nfs_alone() {
    for (fs, open) in [(0x6969, false), (0x4d44, true), (0xff53_4d42, true), (0xef53, true)] {
        let (_tmp, doc) = old_doc(0o644);
        let (at, there) = (doc.clone(), fs::metadata(&doc).unwrap());
        let looked = dead::during("ask", &doc, move || {
            assert_eq!(!crate::flock::tests::opened(&at).1.is_empty(), open, "{fs:x}: a document");
        });
        FS_TYPE.set(Some(fs));
        let saved = super::write_document(&doc, Some(&there), None, b"new");
        let kept = super::at::keep_open(&doc).is_some();
        FS_TYPE.set(None);
        looked.join().unwrap();
        saved.unwrap();
        assert_eq!(kept, open, "{fs:x}: a list or a shortcut");
    }
}

#[test]
fn a_save_on_fat_that_cannot_flush_the_file_under_its_name_fails() {
    let over: fn(&Path) -> io::Result<()> = |doc| write_document(doc, b"new");
    let beside: fn(&Path) -> io::Result<()> =
        |doc| write_numbered(doc, |f| f.write_all(b"new")).map(drop);
    for (save, how, files) in [(over, "over", 1), (beside, "beside", 2)] {
        for (fs, lands) in [(0x4d44, false), (0xef53, true)] {
            let (tmp, doc) = old_doc(0o644);
            let saved = crate::testfs::unflushable(fs, || save(&doc));
            assert_eq!(saved.is_ok(), lands, "{how} {fs:x}: {saved:?}");
            assert_eq!(texts(tmp.path()).len(), if lands { files } else { 1 }, "{how} {fs:x}");
        }
    }
}

#[test]
fn a_save_replaces_only_what_its_caller_looked_at() {
    let nothing = |_: &Path| {};
    let written = |doc: &Path| fs::write(doc, "hers").unwrap();
    let renamed = |doc: &Path| {
        fs::write(doc.with_extension("new"), "hers").unwrap();
        fs::rename(doc.with_extension("new"), doc).unwrap();
    };
    let removed = |doc: &Path| fs::remove_file(doc).unwrap();
    let shared = |doc: &Path| fs::set_permissions(doc, fs::Permissions::from_mode(0o664)).unwrap();
    let linked = |doc: &Path| fs::hard_link(doc, doc.with_file_name("also")).unwrap();
    let dangling = |doc: &Path| {
        fs::rename(doc, doc.with_file_name("kept")).unwrap();
        std::os::unix::fs::symlink("to.txt", doc).unwrap();
    };
    type Row = (&'static str, fn(&Path), fn(&Path), Option<&'static str>);
    let rows: [Row; 9] = [
        ("written to", nothing, written, Some("hers")),
        ("replaced", nothing, renamed, Some("hers")),
        ("removed", nothing, removed, None),
        ("given other rights", nothing, shared, Some("new")),
        ("free", removed, nothing, Some("new")),
        ("taken", removed, written, Some("hers")),
        ("taken through a link", dangling, written, Some("hers")),
        ("linked twice", linked, nothing, Some("new")),
        ("linked twice and written to", linked, written, Some("hers")),
    ];
    for (row, before, meanwhile, left) in rows {
        let (tmp, doc) = old_doc(0o644);
        before(&doc);
        super::fileio::AFTER_STAT.set(Some(meanwhile));
        let saved = write_document(&doc, b"new");
        super::fileio::AFTER_STAT.set(None);
        assert_eq!(fs::read_to_string(&doc).ok().as_deref(), left, "{row}");
        match left {
            Some("new") => saved.expect(row),
            _ => assert_eq!(saved.expect_err(row).kind(), io::ErrorKind::WouldBlock, "{row}"),
        }
        let hidden = texts(tmp.path()).into_keys().filter(|name| name.starts_with('.')).count();
        assert_eq!(hidden, 0, "{row}");
    }
}

#[test]
fn a_save_whose_rename_fails_leaves_the_old_file_whole() {
    let (tmp, doc) = old_doc(0o644);
    super::fileio::RENAME_FAILS.set(&[(libc::EIO, false)]);
    let failed = write_document(&doc, b"new").expect_err("the drive failed");
    assert_eq!(failed.raw_os_error(), Some(libc::EIO));
    assert!(!super::fileio::damaged(&failed));
    assert_eq!(texts(tmp.path()), [("doc.txt".into(), "old".into())].into());
}

#[test]
fn a_save_whose_drive_went_away_between_its_two_steps_names_the_file_with_the_new_text() {
    let (tmp, doc) = old_doc(0o644);
    super::fileio::RENAME_FAILS.set(&[(libc::EIO, true), (libc::EIO, false)]);
    let failed = write_document(&doc, b"new").expect_err("the drive is gone");
    let left = texts(tmp.path());
    let [(name, text)] = &left.iter().collect::<Vec<_>>()[..] else {
        panic!("{left:?}");
    };
    assert_eq!(*text, "new");
    assert_eq!(
        failed.to_string(),
        format!(
            "The drive cannot be read or written. The new version is in the hidden file {name} in the same folder"
        )
    );
    assert!(super::fileio::damaged(&failed));
}

#[test]
fn a_save_in_place_that_leaves_neither_text_whole_names_the_file_that_holds_one() {
    let no_rename = |_: &Path| super::fileio::RENAME_FAILS.set(&[(libc::EEXIST, false)]);
    let links = tempfile::tempdir().unwrap();
    let linked = |doc: &Path| std::fs::hard_link(doc, links.path().join("also")).unwrap();
    let locked = |doc: &Path| {
        std::fs::set_permissions(doc.parent().unwrap(), fs::Permissions::from_mode(0o555)).unwrap();
    };
    type Row<'a> = (&'a dyn Fn(&Path), &'a [&'a str], &'a [&'a str]);
    let rows: [Row; 3] =
        [(&no_rename, &["new"], &["old"]), (&linked, &["old"], &[]), (&locked, &[], &[])];
    for (i, (prepare, holds, silent)) in rows.into_iter().enumerate() {
        let (tmp, doc) = old_doc(0o644);
        prepare(&doc);
        super::fileio::REFILL_FAILS.set(true);
        let failed = write_document(&doc, b"new").expect_err("the drive is gone");
        super::fileio::REFILL_FAILS.set(false);
        assert_eq!(failed.kind(), io::ErrorKind::NotConnected, "row {i}: {failed}");
        let mut left = texts(tmp.path());
        assert_eq!(left.remove("doc.txt").as_deref(), Some(""));
        let said = failed.to_string();
        let (named, other): (Vec<_>, Vec<_>) = left.iter().partition(|(n, _)| said.contains(*n));
        assert_eq!(named.iter().map(|(_, t)| *t).collect::<Vec<_>>(), holds, "row {i}: {said}");
        assert_eq!(other.iter().map(|(_, t)| *t).collect::<Vec<_>>(), silent, "row {i}: {said}");
        std::fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    }
}

#[test]
fn a_file_in_its_place_counts_as_written_though_its_folder_cannot_be_flushed() {
    let tmp = tempfile::tempdir().unwrap();
    // No right to open the folder, which a flush needs.
    std::fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o300)).unwrap();
    write_atomic(&tmp.path().join("config.toml"), b"new").unwrap();
    std::fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn a_save_whose_drive_removed_the_old_file_and_then_failed_still_lands_the_new_one() {
    let (tmp, doc) = old_doc(0o644);
    super::fileio::RENAME_FAILS.set(&[(libc::EIO, true)]);
    write_document(&doc, b"new").expect("the free name is taken");
    assert_eq!(texts(tmp.path()), [("doc.txt".into(), "new".into())].into());
}

/// A file of another uid at `doc` in a fresh folder, with `secret` beside the folder.
fn others_file() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.folder("shared");
    let doc = dir.file("doc.txt", "old");
    let secret = tmp.file("secret", "secret");
    super::fileio::EUID.set(Some(std::fs::metadata(&doc).expect("stat").uid() + 1));
    (tmp, doc, secret)
}

#[test]
fn a_failed_in_place_write_restores_from_its_own_backup_when_the_name_is_swapped_for_a_link() {
    let (_tmp, doc, secret) = others_file();
    let dir = doc.parent().expect("folder").to_path_buf();
    let failed = write_document_with(&doc, |_| {
        let backup = (std::fs::read_dir(&dir).expect("list"))
            .map(|e| e.expect("entry").path())
            .find(|p| p != &doc)
            .expect("a backup beside the file");
        let mode = std::fs::metadata(&backup).expect("stat").permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "only the saver reads the backup");
        let link = dir.join("link");
        std::os::unix::fs::symlink(&secret, &link).expect("symlink");
        std::fs::rename(&link, &backup).expect("swap");
        Err(std::io::Error::other("disk full"))
    });
    super::fileio::EUID.set(None);
    assert!(failed.is_err());
    assert_eq!(std::fs::read_to_string(&doc).expect("read"), "old");
}

#[test]
fn an_in_place_write_refuses_a_link_swapped_in_after_the_stat() {
    let (_tmp, doc, secret) = others_file();
    super::fileio::AFTER_STAT.set(Some(|p| {
        std::fs::remove_file(p).expect("remove");
        let secret = p.parent().and_then(Path::parent).expect("up").join("secret");
        std::os::unix::fs::symlink(secret, p).expect("symlink");
    }));
    let failed = write_document(&doc, b"new");
    super::fileio::AFTER_STAT.set(None);
    super::fileio::EUID.set(None);
    assert!(failed.is_err());
    assert_eq!(std::fs::read_to_string(&secret).expect("read"), "secret");
}

#[test]
fn an_in_place_write_refuses_a_fifo_swapped_in_after_the_stat_without_waiting() {
    let (_tmp, doc, _) = others_file();
    super::fileio::EUID.set(None);
    let (tx, rx) = std::sync::mpsc::channel();
    let at = doc.clone();
    let uid = std::fs::metadata(&doc).map(|m| std::os::unix::fs::MetadataExt::uid(&m));
    std::thread::spawn(move || {
        super::fileio::EUID.set(Some(uid.expect("stat") + 1));
        super::fileio::AFTER_STAT.set(Some(|p| {
            std::fs::remove_file(p).expect("remove");
            mkfifo(p);
        }));
        let _ = tx.send(write_document(&at, b"new"));
    });
    let got = rx.recv_timeout(std::time::Duration::from_secs(60));
    if got.is_err() {
        // Free the stuck open so the thread ends.
        let _ = std::fs::File::open(&doc);
    }
    let failed = got.expect("the save returns at once");
    assert_eq!(
        failed.expect_err("a FIFO is refused").kind(),
        std::io::ErrorKind::WouldBlock,
        "the name no longer leads to the file the walk held"
    );
}

#[test]
fn an_in_place_write_refuses_another_file_renamed_in_after_the_stat() {
    let (_tmp, doc, _) = others_file();
    super::fileio::AFTER_STAT.set(Some(|p| {
        let other = p.with_file_name("other.txt");
        std::fs::write(&other, "other").expect("write");
        std::fs::rename(&other, p).expect("rename");
    }));
    let failed = write_document(&doc, b"new");
    super::fileio::AFTER_STAT.set(None);
    super::fileio::EUID.set(None);
    assert_eq!(failed.expect_err("refused").kind(), std::io::ErrorKind::WouldBlock);
    assert_eq!(std::fs::read_to_string(&doc).expect("read"), "other");
}

#[test]
fn a_save_keeps_a_name_too_long_for_its_temp_name_beside_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    for name in ["a".repeat(250), "é".repeat(127)] {
        let doc = tmp.path().join(&name);
        std::fs::write(&doc, "old").expect("write");
        super::fileio::EUID.set(Some(std::fs::metadata(&doc).expect("stat").uid()));
        let saved = write_document(&doc, b"new");
        super::fileio::EUID.set(None);
        saved.unwrap_or_else(|e| panic!("{} bytes: {e}", name.len()));
        assert_eq!(std::fs::read_to_string(&doc).expect("read"), "new");
    }
    let left: Vec<_> = (std::fs::read_dir(tmp.path()).expect("list"))
        .map(|e| e.expect("entry").file_name())
        .filter(|n| n.as_encoded_bytes().starts_with(b"."))
        .collect();
    assert!(left.is_empty(), "no temp file stays: {left:?}");
}

#[test]
fn a_temp_file_beside_a_255_byte_name_is_named_within_255_bytes() {
    let tmp = tempfile::tempdir().expect("tempdir");
    for name in ["a".repeat(255), "é".repeat(127)] {
        let (_f, made) = create_temp_beside(&tmp.path().join(&name), None)
            .unwrap_or_else(|e| panic!("{} bytes: {e}", name.len()));
        let made = made.file_name().expect("a name").to_str().expect("UTF-8");
        assert!(made.len() <= 255, "{} bytes", made.len());
        assert!(made.starts_with(&format!(".{}", &name[..64])), "{made}");
        assert!(made.ends_with(".tmp"), "{made}");
    }
}

#[test]
fn write_document_replaces_a_file_of_the_saving_uid() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let doc = tmp.file("doc.txt", "old");
    let before = std::fs::metadata(&doc).expect("stat");
    super::fileio::EUID.set(Some(before.uid()));
    write_document(&doc, b"new").expect("save");
    super::fileio::EUID.set(None);
    assert_ne!(
        std::fs::metadata(&doc).expect("stat").ino(),
        before.ino(),
        "a new inode renamed over the old one"
    );
}

/// The uids [`links_folder`] has the save run as, own every folder and own every link.
const SAVER: u32 = 5001;
const OWNER: u32 = 5002;
const OTHER: u32 = 5003;

/// A tempdir holding `secret` and a folder `shared` of `mode`. Saves run as [`SAVER`], every
/// folder is [`OWNER`]'s and every link [`OTHER`]'s.
fn links_folder(mode: u32) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let shared = tmp.folder("shared");
    fs::set_permissions(&shared, fs::Permissions::from_mode(mode)).expect("chmod");
    let secret = tmp.file("secret", "secret");
    super::fileio::EUID.set(Some(SAVER));
    super::fileio::FOLDER_UID.set(Some(OWNER));
    super::fileio::LINK_UID.set(Some(OTHER));
    (tmp, shared, secret)
}

fn unseam() {
    super::fileio::EUID.set(None);
    super::fileio::FOLDER_UID.set(None);
    super::fileio::LINK_UID.set(None);
    super::fileio::AFTER_LINK.set(None);
    super::fileio::AFTER_STAT.set(None);
}

#[test]
fn a_save_refuses_another_users_link_in_a_folder_others_may_write() {
    for mode in [0o1777, 0o775, 0o757, 0o1755] {
        let (_tmp, shared, secret) = links_folder(mode);
        let link = shared.join("notes.txt");
        std::os::unix::fs::symlink(&secret, &link).expect("symlink");
        let e = write_document(&link, b"new").expect_err("refused");
        unseam();
        assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied, "mode {mode:o}");
        assert!(e.get_ref().is_some_and(|i| i.is::<LinkRefused>()), "{e:?}");
        assert_eq!(e.to_string(), io::Error::from_raw_os_error(libc::EACCES).to_string());
        assert_eq!(fs::read_to_string(&secret).expect("read"), "secret");
    }
}

#[test]
fn a_save_follows_the_savers_the_folder_owners_and_roots_link_in_a_shared_folder() {
    for owner in [SAVER, OWNER, 0] {
        let (_tmp, shared, secret) = links_folder(0o1777);
        let link = shared.join("notes.txt");
        std::os::unix::fs::symlink(&secret, &link).expect("symlink");
        super::fileio::LINK_UID.set(Some(owner));
        let saved = write_document(&link, b"new");
        unseam();
        saved.unwrap_or_else(|e| panic!("a link of uid {owner}: {e}"));
        assert_eq!(fs::read_to_string(&secret).expect("read"), "new");
        assert!(fs::symlink_metadata(&link).expect("lstat").is_symlink());
    }
}

#[test]
fn a_save_making_folders_refuses_a_planted_link_and_makes_no_folder_where_it_leads() {
    let (tmp, shared, _) = links_folder(0o775);
    let victim = tmp.folder("victim");
    std::os::unix::fs::symlink(&victim, shared.join("drop")).expect("symlink");
    let e = write_document_making_folders(&shared.join("drop/backups/out.txt"), None, b"new")
        .expect_err("refused");
    unseam();
    assert!(e.get_ref().is_some_and(|i| i.is::<LinkRefused>()), "{e:?}");
    assert!(!victim.join("backups").exists());
}

#[test]
fn a_save_making_folders_makes_them_under_a_trusted_link() {
    let (tmp, shared, _) = links_folder(0o775);
    let mine = tmp.folder("mine");
    std::os::unix::fs::symlink(&mine, shared.join("drop")).expect("symlink");
    super::fileio::LINK_UID.set(Some(SAVER));
    let saved = write_document_making_folders(&shared.join("drop/a/b/out.txt"), None, b"new");
    unseam();
    saved.expect("saved");
    assert_eq!(fs::read_to_string(mine.join("a/b/out.txt")).expect("read"), "new");
}

#[test]
fn a_save_refuses_a_chain_whose_later_link_is_another_users_in_a_shared_folder() {
    // Only its owner writes the first link's folder, so that link is followed whoever owns it.
    for (to, planted) in
        [("../shared/planted", "the file"), ("../shared/planted/new.txt", "its folder")]
    {
        let (tmp, shared, secret) = links_folder(0o1777);
        let home = tmp.folder("home");
        let theirs = if planted == "the file" { &secret } else { &home };
        std::os::unix::fs::symlink(theirs, shared.join("planted")).expect("symlink");
        let mine = tmp.folder("mine");
        fs::set_permissions(&mine, fs::Permissions::from_mode(0o755)).expect("chmod");
        let link = mine.join("notes.txt");
        std::os::unix::fs::symlink(to, &link).expect("symlink");
        let e = write_document(&link, b"new").expect_err(planted);
        unseam();
        assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied, "{planted}");
        assert_eq!(fs::read_to_string(&secret).expect("read"), "secret", "{planted}");
        assert_eq!(fs::read_dir(&home).expect("list").count(), 0, "{planted}");
    }
}

#[test]
fn a_save_refuses_a_folder_another_user_swapped_for_a_link() {
    for mode in [0o1777, 0o775] {
        let (tmp, shared, _) = links_folder(mode);
        let home = tmp.folder("home");
        shared.file("proj/notes.txt", "old");
        fs::rename(shared.join("proj"), shared.join("proj.old")).expect("rename");
        std::os::unix::fs::symlink(&home, shared.join("proj")).expect("symlink");
        let e = write_document(&shared.join("proj/notes.txt"), b"new").expect_err("refused");
        unseam();
        assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied, "mode {mode:o}");
        assert_eq!(fs::read_dir(&home).expect("list").count(), 0, "mode {mode:o}");
    }
}

#[test]
fn a_save_lands_in_the_folder_it_checked_though_the_folder_is_swapped_after() {
    // By a rename and in place, the in-place backup beside it there.
    let tmp = tempfile::tempdir().expect("tempdir");
    let me = fs::metadata(tmp.path()).expect("stat").uid();
    for saver in [me, SAVER] {
        let (tmp, shared, _) = links_folder(0o775);
        let home = tmp.folder("home");
        shared.file("proj/notes.txt", "old");
        super::fileio::EUID.set(Some(saver));
        super::fileio::AFTER_STAT.set(Some(|p| {
            let proj = p.parent().expect("proj");
            let shared = proj.parent().expect("shared");
            fs::rename(proj, shared.join("proj.old")).expect("rename");
            let home = shared.parent().expect("tmp").join("home");
            std::os::unix::fs::symlink(home, proj).expect("symlink");
        }));
        let (old, at) = (shared.join("proj.old"), home.clone());
        let saved = write_document_with(&shared.join("proj/notes.txt"), |mut f| {
            let names = |d: &Path| fs::read_dir(d).expect("list").count();
            let beside = if saver == SAVER { 2 } else { 1 };
            assert_eq!(names(&old), beside, "uid {saver}: the backup is in the held folder");
            assert_eq!(names(&at), 0, "uid {saver}");
            f.write_all(b"new")
        });
        unseam();
        saved.expect("save");
        assert_eq!(
            fs::read_to_string(shared.join("proj.old/notes.txt")).expect("read"),
            "new",
            "uid {saver}"
        );
        assert_eq!(fs::read_dir(&home).expect("list").count(), 0, "uid {saver}");
    }
}

#[test]
fn a_save_follows_forty_links_and_refuses_a_forty_first() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    for n in 0..41 {
        std::os::unix::fs::symlink(format!("l{}", n + 1), dir.join(format!("l{n}")))
            .expect("symlink");
    }
    write_document(&dir.join("l1"), b"new").expect("forty links");
    assert_eq!(fs::read_to_string(dir.join("l41")).expect("read"), "new");
    let e = write_document(&dir.join("l0"), b"new").expect_err("forty-one links");
    assert_eq!(e.raw_os_error(), Some(libc::ELOOP));
}

#[test]
fn a_save_through_another_users_dangling_link_in_a_shared_folder_creates_nothing() {
    let (tmp, shared, _) = links_folder(0o1777);
    let target = tmp.path().join("autostart.desktop");
    std::os::unix::fs::symlink(&target, shared.join("notes.txt")).expect("symlink");
    let e = write_document(&shared.join("notes.txt"), b"new").expect_err("refused");
    unseam();
    assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied);
    assert!(fs::symlink_metadata(&target).is_err());
}

#[test]
fn a_save_through_a_dangling_link_creates_its_target_but_not_through_a_link_made_there() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let secret = tmp.file("secret", "secret");
    let (made, raced) = (tmp.path().join("made"), tmp.path().join("raced"));
    std::os::unix::fs::symlink("made.txt", &made).expect("symlink");
    std::os::unix::fs::symlink("raced.txt", &raced).expect("symlink");
    write_document(&made, b"new").expect("save");
    assert_eq!(fs::read_to_string(tmp.path().join("made.txt")).expect("read"), "new");
    assert!(fs::symlink_metadata(&made).expect("lstat").is_symlink());

    super::fileio::AFTER_STAT.set(Some(|p| {
        let secret = p.parent().expect("folder").join("secret");
        std::os::unix::fs::symlink(secret, p).expect("symlink");
    }));
    let e = write_document(&raced, b"new").expect_err("refused");
    unseam();
    assert_eq!(e.kind(), std::io::ErrorKind::WouldBlock);
    assert_eq!(fs::read_to_string(&secret).expect("read"), "secret");
}

#[test]
fn a_save_follows_the_link_it_checked_not_one_renamed_over_it() {
    let (tmp, shared, secret) = links_folder(0o775);
    let own = tmp.file("own.txt", "old");
    let link = shared.join("notes.txt");
    std::os::unix::fs::symlink(&own, &link).expect("symlink");
    super::fileio::LINK_UID.set(Some(SAVER));
    super::fileio::AFTER_LINK.set(Some(|p| {
        let folder = p.parent().expect("folder");
        let other = folder.join("other");
        let secret = folder.parent().expect("up").join("secret");
        std::os::unix::fs::symlink(secret, &other).expect("symlink");
        fs::rename(&other, p).expect("rename over");
    }));
    let saved = write_document(&link, b"new");
    unseam();
    saved.expect("save");
    assert_eq!(fs::read_link(&link).expect("link"), secret, "the swap ran");
    assert_eq!(fs::read_to_string(&own).expect("read"), "new");
    assert_eq!(fs::read_to_string(&secret).expect("read"), "secret");
}

#[test]
fn a_hard_linked_file_keeps_its_bytes_and_inode_when_the_write_fails_midway() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (a, b) = (tmp.path().join("a.txt"), tmp.path().join("b.txt"));
    std::fs::write(&a, "original text").expect("write");
    std::fs::hard_link(&a, &b).expect("link");

    let failed = write_in_place(&a, |mut f| {
        f.write_all(b"half")?;
        Err(std::io::Error::other("disk full"))
    });
    assert_eq!(failed.expect_err("the write failed").to_string(), "disk full");
    for p in [&a, &b] {
        assert_eq!(std::fs::read_to_string(p).expect("read"), "original text");
    }
    let (ma, mb) = (std::fs::metadata(&a).unwrap(), std::fs::metadata(&b).unwrap());
    assert_eq!(ma.ino(), mb.ino());
    assert_eq!(ma.nlink(), 2);
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 2, "the backup is gone");

    write_document(&a, b"new\ntext").expect("save");
    assert_eq!(std::fs::read_to_string(&b).expect("read"), "new\ntext");
    assert_eq!(std::fs::metadata(&b).unwrap().ino(), ma.ino());
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 2);
}

#[test]
fn a_raced_openat2_is_retried_and_gives_up_after_its_tries() {
    use super::at::{RACED_TRIES, retry_raced};
    let raced = || io::Error::from_raw_os_error(libc::EAGAIN);
    let mut calls = 0;
    let r = retry_raced(|| {
        calls += 1;
        if calls < 3 { Err(raced()) } else { Ok(calls) }
    });
    assert_eq!(r.unwrap(), 3, "succeeds on the third call");

    let mut calls = 0;
    let r: io::Result<()> = retry_raced(|| {
        calls += 1;
        Err(raced())
    });
    assert_eq!(r.unwrap_err().raw_os_error(), Some(libc::EAGAIN));
    assert_eq!(calls, RACED_TRIES);

    let mut calls = 0;
    let r: io::Result<()> = retry_raced(|| {
        calls += 1;
        Err(io::Error::from_raw_os_error(libc::EXDEV))
    });
    assert_eq!(r.unwrap_err().raw_os_error(), Some(libc::EXDEV));
    assert_eq!(calls, 1, "any other error is returned at once");
}

#[test]
fn removing_a_tree_refuses_a_bind_mount_of_its_own_file_system_that_the_mount_check_missed() {
    if !reprisebus::testsession::alone_with_mounts() {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let (keep, tree) = (t.path().join("keep"), t.path().join("tree"));
    std::fs::create_dir_all(tree.join("sub/bound")).unwrap();
    keep.file("mine", "");
    crate::testfs::bind(&keep, &tree.join("sub/bound"));
    let parent = fs::File::open(t.path()).unwrap();
    let removed = super::erase::remove_tree_at(
        std::os::fd::AsFd::as_fd(&parent),
        c"tree",
        None,
        None,
        None,
        super::erase::Tree::Theirs,
    );
    assert_eq!(removed.unwrap_err().kind(), io::ErrorKind::ResourceBusy);
    assert!(keep.join("mine").exists());

    // The kernel flags no change of its table when a folder above a mount is renamed.
    assert!(super::mounted_at(&tree.join("sub/bound")));
    let renamed = t.path().join("renamed");
    std::fs::rename(&tree, &renamed).unwrap();
    assert_eq!(super::erase(&renamed).unwrap_err().kind(), io::ErrorKind::ResourceBusy);
    assert!(keep.join("mine").exists(), "nor after a rename");
}

#[test]
fn a_file_system_without_noreplace_links_a_free_name_and_never_renames_over() {
    let t = tempfile::tempdir().unwrap();
    let (from, taken, free) = (t.path().join("tmp"), t.path().join("a"), t.path().join("b"));
    let folder = t.path().join("folder");
    fs::write(&from, "ours").unwrap();
    fs::write(&taken, "theirs").unwrap();
    fs::create_dir(&folder).unwrap();
    let from_c = c_path(&from).unwrap();
    let renames = |errno| {
        move |flags| match flags {
            libc::RENAME_NOREPLACE => Err(io::Error::from_raw_os_error(errno)),
            _ => panic!("a file is linked to its new name, never renamed"),
        }
    };
    let to = c_path(&taken).unwrap();
    for errno in [libc::EINVAL, libc::ENOSYS] {
        for from in [&from, &folder] {
            let from = c_path(from).unwrap();
            let refused = rename_free_by(renames(errno), (cwd(), &from), (cwd(), &to), false);
            assert_eq!(refused.unwrap_err().raw_os_error(), Some(libc::EEXIST));
        }
    }
    assert_eq!(fs::read(&taken).unwrap(), b"theirs");
    let rename = renames(libc::EINVAL);
    let to = c_path(&free).unwrap();
    rename_free_by(rename, (cwd(), &from_c), (cwd(), &to), false).unwrap();
    assert_eq!(fs::read(&free).unwrap(), b"ours");
    assert!(!from.exists());
}

#[test]
fn a_rename_on_a_share_without_noreplace_goes_by_what_the_server_has() {
    use super::at::{NO_NOREPLACE, rename_free};
    let renamed = |t: &Path, (step, name): (_, &str), act: Box<dyn FnOnce() + Send>| {
        let other = dead::during(step, &t.join(name), act);
        let dir = fs::File::open(t).unwrap();
        let [from, to] = ["from", "to"].map(|name| c_name(name.as_ref()).unwrap());
        NO_NOREPLACE.set(true);
        let done = rename_free(dir.as_fd(), &from, dir.as_fd(), &to);
        NO_NOREPLACE.set(false);
        other.join().expect("the server is asked");
        done
    };
    let t = tempfile::tempdir().unwrap();
    let (from, kept) = (t.file("from", "old"), t.path().join("from~"));
    let save = move || {
        fs::rename(&from, &kept).unwrap();
        fs::write(&from, "theirs").unwrap();
    };
    renamed(t.path(), ("ask", "from"), Box::new(save)).unwrap();
    assert_eq!(names_in(t.path()), ["from~", "to"]);
    assert_eq!(fs::read_to_string(t.path().join("to")).unwrap(), "theirs");

    // Nothing links a folder to its new name.
    let t = tempfile::tempdir().unwrap();
    t.file("from/ours.txt", "ours");
    let to = t.path().join("to");
    let made = renamed(t.path(), ("ask", "to"), Box::new(move || fs::create_dir(&to).unwrap()));
    assert_eq!(made.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(names_in(t.path()), ["from", "to"]);

    // The server unlinked the old name and lost its answer: the next one is that nothing has it.
    let t = tempfile::tempdir().unwrap();
    let from = t.file("from", "ours");
    renamed(t.path(), ("linked", "to"), Box::new(move || fs::remove_file(&from).unwrap())).unwrap();
    assert_eq!(fs::read_to_string(t.path().join("to")).unwrap(), "ours");

    // A symbolic link stands where the hard one was asked for.
    let t = tempfile::tempdir().unwrap();
    t.file("from", "ours");
    super::put::SOFT_LINK.set(true);
    renamed(t.path(), ("name held", "to"), Box::new(|| ())).unwrap();
    super::put::SOFT_LINK.set(false);
    assert_eq!(names_in(t.path()), ["to"]);
    assert_eq!(fs::read_to_string(t.path().join("to")).unwrap(), "ours");
}

#[test]
fn a_file_that_another_program_saves_under_a_name_while_ntfs_3g_renames_it_stays() {
    // Nobody saves, one program does, and it saves again while its first file is looked at.
    for (saves, left) in [
        (0, &[("to.txt", "mine")][..]),
        (1, &[("a.txt", "theirs 1"), ("kept", "mine"), ("to.txt", "mine")]),
        (
            2,
            &[
                ("a (2).txt", "theirs 1"),
                ("a.txt", "theirs 2"),
                ("kept", "mine"),
                ("to.txt", "mine"),
            ],
        ),
    ] {
        let t = tempfile::tempdir().unwrap();
        let (from, to) = (t.file("a.txt", "mine"), t.path().join("to.txt"));
        let (at, kept) = (from.clone(), t.path().join("kept"));
        let first = (saves > 0).then(|| {
            dead::during("linked", &to, move || {
                fs::rename(&at, kept).unwrap();
                fs::write(at, "theirs 1").unwrap();
            })
        });
        let at = from.clone();
        let second = (saves > 1)
            .then(|| dead::during("aside", &from, move || fs::write(at, "theirs 2").unwrap()));
        crate::testfs::by_name(libc::ENOENT, || crate::trash::rename_free(&from, &to)).unwrap();
        first.into_iter().chain(second).for_each(|other| other.join().unwrap());
        let there = names_in(t.path());
        let there: Vec<_> = there
            .iter()
            .map(|n| (n.as_str(), fs::read_to_string(t.path().join(n)).unwrap()))
            .collect();
        let there: Vec<_> = there.iter().map(|(name, text)| (*name, text.as_str())).collect();
        assert_eq!(there, left, "{saves}");
    }

    // The folder takes no name any more, so the file saved there stays hidden, and the error names it.
    let t = tempfile::tempdir().unwrap();
    let (from, to) = (t.file("a.txt", "mine"), t.path().join("to.txt"));
    let (at, folder) = (from.clone(), t.path().to_path_buf());
    let saves = dead::during("linked", &to, move || {
        fs::remove_file(&at).unwrap();
        fs::write(at, "theirs").unwrap();
    });
    let mode = |dir: &Path, mode| fs::set_permissions(dir, fs::Permissions::from_mode(mode));
    let shuts = dead::during("aside", &from, move || mode(&folder, 0o500).unwrap());
    let done = crate::testfs::by_name(libc::ENOENT, || crate::trash::rename_free(&from, &to));
    saves.join().unwrap();
    shuts.join().unwrap();
    mode(t.path(), 0o700).unwrap();
    let hidden = names_in(t.path()).remove(0);
    assert_eq!(fs::read_to_string(t.path().join(&hidden)).unwrap(), "theirs");
    let told = done.unwrap_err().to_string();
    assert!(told.contains(&hidden), "{told}");
}

#[test]
fn a_file_system_without_noreplace_or_links_takes_the_name_before_the_file_does() {
    const REPLACES: &str = "the drive replaces files";
    const REFUSES: &str = "the server replaces no file";
    const SAVED: &str = "another program saved over ours";
    const LOST: &str = "the answer of the rename got lost";
    const OTHER: &str = "the drives differ";
    const DENIED: &str = "the file may not leave its folder";
    const BUSY: &str = "a program elsewhere has the file open";
    const GONE: &str = "another computer removed the file";
    const THEIRS: &str = "another computer's empty file has the name";
    const FULL: &str = "a full drive takes no new file";
    for case in [REPLACES, REFUSES, SAVED, LOST, OTHER, DENIED, BUSY, GONE, THEIRS, FULL] {
        // No link reaches from one drive to another.
        let (near, far) = crate::testfs::two_drives();
        let (from, to) = (near.file("part", "ours"), far.path().join("photo.jpg"));
        let may_write = |mode| fs::set_permissions(far.path(), fs::Permissions::from_mode(mode));
        if case == FULL {
            may_write(0o500).unwrap();
        }
        let rename = |flags| {
            let refuse = |errno| Err(io::Error::from_raw_os_error(errno));
            if flags == libc::RENAME_NOREPLACE {
                return refuse(libc::EINVAL);
            }
            let held = fs::read(&to).ok();
            match case {
                REFUSES if held.is_some() => return refuse(libc::EPERM),
                REFUSES => {}
                FULL => may_write(0o700)?,
                OTHER => return refuse(libc::EXDEV),
                DENIED => return refuse(libc::EACCES),
                BUSY => return refuse(libc::EBUSY),
                GONE => return refuse(libc::ENOENT),
                THEIRS if held.is_some() => {
                    fs::rename(far.file("theirs", ""), &to)?;
                    return refuse(libc::EPERM);
                }
                THEIRS => {}
                _ => assert_eq!(held.as_deref(), Some(&b""[..]), "{case}: the name is ours"),
            }
            fs::copy(&from, &to)?;
            fs::remove_file(&from)?;
            if case == LOST { refuse(libc::EPERM) } else { Ok(()) }
        };
        let put = || {
            let (from, to) = (c_path(&from).unwrap(), c_path(&to).unwrap());
            rename_free_by(rename, (cwd(), &from), (cwd(), &to), false)
                .map_err(|e| e.raw_os_error())
        };
        let done = std::thread::scope(|s| {
            if case != SAVED {
                return put();
            }
            dead::hold("name held", &to);
            let put = s.spawn(put);
            dead::reached_soon("name held", &to);
            fs::write(&to, "theirs").unwrap();
            dead::let_go("name held", &to);
            put.join().unwrap()
        });
        let (answer, there, left) = match case {
            REPLACES | REFUSES | FULL => (Ok(()), Some("ours"), false),
            SAVED => (Err(Some(libc::EEXIST)), Some("theirs"), true),
            LOST => (Err(Some(libc::EPERM)), Some("ours"), false),
            DENIED => (Err(Some(libc::EACCES)), None, true),
            BUSY => (Err(Some(libc::EBUSY)), None, true),
            GONE => (Err(Some(libc::ENOENT)), None, true),
            THEIRS => (Err(Some(libc::EPERM)), Some(""), true),
            _ => (Err(Some(libc::EXDEV)), None, true),
        };
        let now = fs::read_to_string(&to).ok();
        assert_eq!((done, now.as_deref(), from.exists()), (answer, there, left), "{case}");
    }
}

#[test]
fn an_smb_share_is_asked_once_for_its_type_and_every_other_drive_each_time() {
    let (near, far) = crate::testfs::two_drives();
    let asked = std::cell::Cell::new(0);
    let ask = |dir: &Path, answer| {
        let answers = || {
            asked.set(asked.get() + 1);
            Ok(answer)
        };
        (super::at::type_at(dir, answers).unwrap(), asked.replace(0))
    };
    let (smb, ext4) = (super::unfit::SERVED[1], libc::EXT4_SUPER_MAGIC as u64);
    assert_eq!(ask(far.path(), ext4), (ext4, 1));
    assert_eq!(ask(near.path(), smb), (smb, 1));
    assert_eq!(ask(near.path(), smb), (smb, 0));
    assert_eq!(ask(far.path(), ext4), (ext4, 1), "beside a share");
    assert_eq!(ask(near.path(), smb), (smb, 0), "the share again");
}

#[test]
fn a_rename_on_an_smb_share_replaces_no_file_though_the_share_would() {
    let t = tempfile::tempdir().unwrap();
    on_share(t.path(), Share::Numbered);
    let (from, to) = (t.file("from", "ours"), t.file("to", "theirs"));
    let refused = crate::trash::rename_free(&from, &to).unwrap_err();
    assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read_to_string(&to).unwrap(), "theirs");
    fs::remove_file(&to).unwrap();
    crate::trash::rename_free(&from, &to).unwrap();
    assert_eq!(fs::read_to_string(&to).unwrap(), "ours");
    assert_eq!(names_in(t.path()), ["to"]);

    let (near, far) = crate::testfs::two_drives();
    on_share(far.path(), Share::Numbered);
    let name = c_name(OsStr::new("a.txt")).unwrap();
    near.file("a.txt", "ours");
    let [here, there] = [near.path(), far.path()].map(|dir| fs::File::open(dir).unwrap());
    let asked = |_| panic!("a move from another drive makes nothing on the share");
    let refused = rename_free_by(asked, (here.as_fd(), &name), (there.as_fd(), &name), false);
    assert_eq!(refused.unwrap_err().raw_os_error(), Some(libc::EXDEV));

    // A server that refuses the rename leaves no empty file under the name.
    let dir = fs::File::open(t.path()).unwrap();
    let to = c_name(OsStr::new("to")).unwrap();
    let refuses = |_| Err(io::Error::from_raw_os_error(libc::EBUSY));
    let refused = rename_free_by(refuses, (dir.as_fd(), &to), (dir.as_fd(), &name), false);
    assert_eq!(refused.unwrap_err().raw_os_error(), Some(libc::EBUSY));
    assert_eq!(names_in(t.path()), ["to"]);

    // No file can take the name first, so the share looks at least.
    fs::set_permissions(t.path(), fs::Permissions::from_mode(0o500)).unwrap();
    let flags = std::cell::Cell::new(0);
    let asked = |with| {
        flags.set(with);
        Err(io::Error::from_raw_os_error(libc::EACCES))
    };
    rename_free_by(asked, (dir.as_fd(), &to), (dir.as_fd(), &name), false).unwrap_err();
    fs::set_permissions(t.path(), fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(flags.get(), libc::RENAME_NOREPLACE);
}

#[test]
fn a_hard_link_that_a_share_refuses_or_keeps_loses_no_file() {
    use libc::{EACCES, EDQUOT, EIO, ENOENT, ENOSPC, EOPNOTSUPP, EPERM, EROFS};
    for (errno, refuses) in [
        (EPERM, true),
        (EACCES, true),
        (EROFS, true),
        (EOPNOTSUPP, true),
        (ENOSPC, true),
        (EDQUOT, true),
        (ENOENT, false),
        (EIO, false),
    ] {
        let e = io::Error::from_raw_os_error(errno);
        assert_eq!(super::at::refuses_links(&e), refuses, "{e}");
    }

    let t = tempfile::tempdir().unwrap();
    on_share(t.path(), Share::Numbered);
    let file = t.file("a.txt", "old");
    let read = super::copy::Ident::of(&fs::metadata(&file).unwrap());
    let _viewer = fs::File::open(&file).unwrap();
    // Another computer moves it to a backup, and the share still tells it for the name.
    fs::hard_link(&file, t.path().join("backup")).unwrap();
    fs::remove_file(&file).unwrap();
    let dir = fs::File::open(t.path()).unwrap();
    let still = |name, read: &super::copy::Ident| {
        let is_it = |now: &fs::Metadata| {
            super::at::Is::unchanged(read.matches(&super::copy::Ident::of(now)))
        };
        super::at::still_there(dir.as_fd(), name, true, is_it).unwrap().is_some()
    };
    assert!(!still(c"a.txt", &read), "no file to link to");
    NO_LINK.set(true);
    let takes_none = still(c"a.txt", &read);
    NO_LINK.set(false);
    assert!(takes_none);

    // A link that does not go again at once is the job's to remove, and the file goes.
    let read = super::copy::Ident::of(&fs::metadata(t.file("b.txt", "old")).unwrap());
    collect_left();
    LOST.set(true);
    let still = still(c"b.txt", &read);
    LOST.set(false);
    assert!(still);
    assert_eq!(names_in(t.path()).len(), 3, "the link is still there");
    assert!(settle_left(&AtomicBool::new(false)).is_empty());
    assert_eq!(names_in(t.path()), ["b.txt", "backup"]);
}

/// `src` holding `a.txt`, `sub/c.txt` and a link `ln` to `outside/kept.txt`, copied to `copy`.
fn copied_tree(t: &Path) -> (PathBuf, super::copy::Made) {
    let src = t.join("src");
    fs::create_dir_all(src.join("sub")).unwrap();
    t.file("outside/kept.txt", "outside");
    src.file("a.txt", "a");
    src.file("sub/c.txt", "c");
    std::os::unix::fs::symlink(t.join("outside/kept.txt"), src.join("ln")).unwrap();
    let made = build_dir(&src, Top::Follow, &t.join("copy"), &AtomicBool::new(false)).unwrap();
    (src, made)
}

fn named(left: &LeftOut) -> Vec<(String, Why)> {
    (left.named.iter()).map(|l| (l.path.to_string_lossy().into_owned(), l.why.clone())).collect()
}

#[test]
fn erasing_what_was_made_removes_the_whole_copied_tree_and_a_link_as_a_link() {
    let t = tempfile::tempdir().unwrap();
    let (src, made) = copied_tree(t.path());
    assert_eq!(erase_made(&src, &made).unwrap(), LeftOut::default());
    assert!(fs::symlink_metadata(&src).is_err());
    assert_eq!(fs::read_link(t.path().join("copy/ln")).unwrap(), t.path().join("outside/kept.txt"));
    assert!(t.path().join("outside/kept.txt").exists(), "its target stays");
}

#[test]
fn erasing_what_was_made_keeps_an_entry_added_after_the_copy_and_its_folders() {
    let t = tempfile::tempdir().unwrap();
    let (src, made) = copied_tree(t.path());
    src.file("sub/late.txt", "late");
    let id = crate::undo::file_id(&src).unwrap();
    let out = erase_made(&src, &made).unwrap();
    assert!(out.named.is_empty(), "an entry the copy never listed is not its to name");
    assert_eq!(out.stayed, Stayed::Part(id));
    let mut left: Vec<_> = walkdir(&src);
    left.sort();
    assert_eq!(left, ["sub", "sub/late.txt"]);
}

#[test]
fn erasing_what_was_made_takes_an_entry_deleted_since_the_copy_as_removed() {
    let t = tempfile::tempdir().unwrap();
    let (src, made) = copied_tree(t.path());
    fs::remove_file(src.join("sub/c.txt")).unwrap();
    assert_eq!(erase_made(&src, &made).unwrap(), LeftOut::default());
    assert!(fs::symlink_metadata(&src).is_err());
}

#[test]
fn erasing_what_was_made_of_a_folder_gone_since_leaves_nothing() {
    let t = tempfile::tempdir().unwrap();
    let (src, made) = copied_tree(t.path());
    remove_built(&src, None).unwrap();
    assert_eq!(erase_made(&src, &made).unwrap(), LeftOut::default());
}

#[test]
fn removing_a_built_tree_takes_one_past_path_max_through_closed_folders() {
    use std::os::fd::{AsFd, AsRawFd, OwnedFd};
    let t = tempfile::tempdir().unwrap();
    let top = t.folder("top");
    let name = std::ffi::CString::new("a".repeat(200)).unwrap();
    let mut dir = OwnedFd::from(fs::File::open(&top).unwrap());
    for _ in 0..25 {
        // SAFETY: `name` is NUL-terminated and `dir` is an open folder.
        let made = unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), 0o700) };
        assert_eq!(made, 0);
        let next = at::open_dir(dir.as_fd(), &name, false).unwrap();
        // SAFETY: `dir` is an open folder.
        assert_eq!(unsafe { libc::fchmod(dir.as_raw_fd(), 0o500) }, 0);
        dir = next;
    }
    // SAFETY: the name is NUL-terminated and `dir` is an open folder.
    let file = unsafe {
        libc::openat(dir.as_raw_fd(), c"f".as_ptr(), libc::O_CREAT | libc::O_WRONLY, 0o600)
    };
    assert!(file >= 0);
    // SAFETY: `file` is ours and open, and `dir` is an open folder.
    unsafe {
        libc::close(file);
        assert_eq!(libc::fchmod(dir.as_raw_fd(), 0), 0);
    }
    super::erase::remove_built(&top, None).unwrap();
    assert!(fs::symlink_metadata(&top).is_err());
}

#[test]
fn erasing_what_was_made_goes_on_past_a_folder_it_cannot_write_and_names_it() {
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("src");
    src.file("locked/in.txt", "in");
    src.file("z.txt", "z");
    let made =
        build_dir(&src, Top::Follow, &t.path().join("copy"), &AtomicBool::new(false)).unwrap();
    fs::set_permissions(src.join("locked"), fs::Permissions::from_mode(0o555)).unwrap();
    let out = erase_made(&src, &made);
    fs::set_permissions(src.join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
    let out = out.unwrap();
    assert!(!src.join("z.txt").exists());
    assert_eq!(walkdir(&src), ["locked/in.txt", "locked"]);
    let [(path, Why::Stuck(_))] = &named(&out)[..] else {
        panic!("one stuck entry: {out:?}");
    };
    assert_eq!(path, "locked/in.txt");
    assert!(matches!(out.stayed, Stayed::Part(_)));
}

#[test]
fn erasing_what_was_made_that_stops_part_way_keeps_what_it_named_and_names_the_folder_stuck() {
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("src");
    src.file("sub/x", "x");
    src.file("sub/y", "y");
    let made =
        build_dir(&src, Top::Follow, &t.path().join("copy"), &AtomicBool::new(false)).unwrap();
    fs::remove_file(src.join("sub/x")).unwrap();
    fs::create_dir(src.join("sub/x")).unwrap();
    let id = crate::undo::file_id(&src).unwrap();
    // The walk enters `sub`, names `sub/x` as changed, then stops before `sub/y`.
    super::erase::REOPENS_BEFORE_FAIL.set(Some(1));
    let out = erase_made(&src, &made);
    super::erase::REOPENS_BEFORE_FAIL.set(None);
    let out = out.unwrap();
    assert_eq!(
        named(&out),
        [
            (String::new(), Why::Stuck(reprisekit::tr!("erase-folder-replaced"))),
            ("sub/x".to_string(), Why::Changed),
        ]
    );
    assert_eq!(out.stayed, Stayed::Part(id));
    let mut left = walkdir(&src);
    left.sort();
    assert_eq!(left, ["sub", "sub/x", "sub/y"]);
}

#[test]
fn erasing_what_was_made_never_enters_a_folder_swapped_for_a_link() {
    let t = tempfile::tempdir().unwrap();
    let (src, made) = copied_tree(t.path());
    let elsewhere = t.path().join("elsewhere");
    fs::rename(src.join("sub"), &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, src.join("sub")).unwrap();
    erase_made(&src, &made).unwrap();
    assert!(elsewhere.join("c.txt").exists());
    assert!(fs::symlink_metadata(src.join("sub")).unwrap().is_symlink());
    assert!(!src.join("a.txt").exists());
}

#[test]
fn erasing_what_was_made_leaves_a_top_folder_that_was_swapped_and_names_it_changed() {
    for (theirs, what) in [("", "a file"), ("a.txt", "another folder")] {
        let t = tempfile::tempdir().unwrap();
        let (src, made) = copied_tree(t.path());
        fs::rename(&src, t.path().join("away")).unwrap();
        let theirs = if theirs.is_empty() { src.clone() } else { src.join(theirs) };
        fs::create_dir_all(theirs.parent().unwrap()).unwrap();
        fs::write(&theirs, "new").unwrap();
        assert_eq!(erase_made(&src, &made).unwrap(), LeftOut::whole(Why::Changed), "{what}");
        assert_eq!(fs::read_to_string(&theirs).unwrap(), "new", "{what}");
    }
}

#[test]
fn erasing_what_was_made_names_a_subfolder_swapped_for_another_and_a_file_swapped_for_a_folder() {
    let t = tempfile::tempdir().unwrap();
    let (src, made) = copied_tree(t.path());
    fs::rename(src.join("sub"), t.path().join("away")).unwrap();
    fs::create_dir(src.join("sub")).unwrap();
    fs::remove_file(src.join("a.txt")).unwrap();
    fs::create_dir(src.join("a.txt")).unwrap();
    let out = erase_made(&src, &made).unwrap();
    let mut got = named(&out);
    got.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(got, [("a.txt".to_string(), Why::Changed), ("sub".to_string(), Why::Changed)]);
    assert!(src.join("a.txt").is_dir() && src.join("sub").is_dir());
}

#[test]
fn erasing_what_was_made_leaves_a_fifo_a_socket_and_a_half_item_with_their_folder() {
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("src");
    fs::create_dir_all(src.join("sub")).unwrap();
    src.file("a.txt", "a");
    mkfifo(&src.join("sub/pipe"));
    let _socket = std::os::unix::net::UnixListener::bind(src.join("sub/sock")).unwrap();
    let half = format!("sub/{}", own_part().display());
    src.file(&half, "half");
    FS_TYPE.set(Some(libc::MSDOS_SUPER_MAGIC as u64));
    let made =
        build_dir(&src, Top::Follow, &t.path().join("copy"), &AtomicBool::new(false)).unwrap();
    assert!(erase_made(&src, &made).unwrap().named.is_empty());
    FS_TYPE.set(None);
    assert_eq!(
        named(&made.into_left()),
        [
            (half.clone(), Why::Failed(cut_off_stays().to_string())),
            ("sub/pipe".to_string(), Why::Special),
            ("sub/sock".to_string(), Why::Special)
        ]
    );
    let mut left = walkdir(&src);
    left.sort();
    assert_eq!(left, ["sub", &half, "sub/pipe", "sub/sock"]);
    let mut copied = walkdir(&t.path().join("copy"));
    copied.sort();
    assert_eq!(copied, ["a.txt", "sub"]);
}

#[test]
fn erasing_what_was_made_keeps_a_file_that_changed_since_the_copy() {
    let resave = |src: &Path| {
        src.file("sub/c.txt~", "c, edited");
        fs::rename(src.join("sub/c.txt~"), src.join("sub/c.txt")).unwrap();
    };
    let append = |src: &Path| {
        let mut log = fs::OpenOptions::new().append(true).open(src.join("a.txt")).unwrap();
        log.write_all(b", more").unwrap();
    };
    for (what, change, changed, text, left) in [
        ("resaved", &resave as &dyn Fn(&Path), "sub/c.txt", "c, edited", &["sub/c.txt", "sub"][..]),
        ("appended to", &append, "a.txt", "a, more", &["a.txt"]),
    ] {
        let t = tempfile::tempdir().unwrap();
        let (src, made) = copied_tree(t.path());
        change(&src);
        let out = erase_made(&src, &made).unwrap();
        assert_eq!(named(&out), [(changed.to_string(), Why::Changed)], "{what}");
        assert_eq!(walkdir(&src), left, "{what}");
        assert_eq!(fs::read_to_string(src.join(changed)).unwrap(), text, "{what}");
    }
}

fn walkdir(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().into_owned();
        if e.file_type().unwrap().is_dir() {
            out.extend(walkdir(&e.path()).into_iter().map(|p| format!("{name}/{p}")));
        }
        out.push(name);
    }
    out
}

#[test]
fn phones_and_smb_shares_give_no_modes_and_an_sftp_server_does() {
    let t = tempfile::tempdir().unwrap();
    let gvfs = t.path().canonicalize().unwrap().join("gvfs");
    for share in ["mtp:host=Phone", "afc:host=0123", "smb-share:server=nas", "sftp:host=nas"] {
        fs::create_dir_all(gvfs.join(share).join("DCIM")).unwrap();
    }
    let link = t.path().join("Phone");
    std::os::unix::fs::symlink(gvfs.join("mtp:host=Phone"), &link).unwrap();
    let on = |p: &Path| super::fileio::modeless_in(p, |_| Some(gvfs.clone()));

    assert!(on(&link.join("DCIM")), "through the link");
    assert!(on(&gvfs.join("afc:host=0123/DCIM")));
    assert!(on(&gvfs.join("smb-share:server=nas/DCIM")));
    assert!(!on(&gvfs.join("sftp:host=nas/DCIM")));
    assert!(!on(t.path()));
}

#[test]
fn a_copy_off_a_camera_takes_new_modes_under_the_umask_and_no_zero_dates() {
    use std::time::{Duration, UNIX_EPOCH};
    let t = tempfile::tempdir().unwrap();
    let (src, home) = (t.path().join("camera"), t.path().join("home"));
    fs::create_dir_all(src.join("DCIM/100CAM")).unwrap();
    fs::create_dir(&home).unwrap();
    let shot = src.file("DCIM/100CAM/a.jpg", "picture");
    let taken = UNIX_EPOCH + Duration::from_secs(1_721_070_300);
    let set = |p: &Path, mode: u32, t: std::time::SystemTime| {
        fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
        fs::File::open(p).unwrap().set_modified(t).unwrap();
    };
    set(&shot, 0o600, taken);
    set(&src.join("DCIM/100CAM"), 0o700, UNIX_EPOCH);
    set(&src.join("DCIM"), 0o700, UNIX_EPOCH);
    let sc = |_: &str| None;

    let gadget = super::fileio::OnAGadget::new();
    let put = put_in(&src.join("DCIM"), "DCIM", false, &home, DropOp::Copy, &[], &sc);
    drop(gadget);

    assert_eq!(put.unwrap(), "DCIM");
    let umask = umask();
    let meta = |p: &str| fs::metadata(home.join(p)).unwrap();
    for folder in ["DCIM", "DCIM/100CAM"] {
        assert_eq!(meta(folder).permissions().mode() & 0o7777, 0o777 & !umask, "{folder}");
        assert_ne!(meta(folder).modified().unwrap(), UNIX_EPOCH, "{folder} is not dated 0");
    }
    let file = meta("DCIM/100CAM/a.jpg");
    assert_eq!(file.permissions().mode() & 0o7777, 0o666 & !umask);
    assert_eq!(file.modified().unwrap(), taken);
}

#[test]
fn the_umask_is_read_from_proc_status() {
    let umask_in = super::fileio::umask_in;
    assert_eq!(umask_in("Name:\tx\nUmask:\t0022\nState:\tR\n"), Some(0o022));
    assert_eq!(umask_in("Umask:\t0077\n"), Some(0o077));
    assert_eq!(umask_in("Name:\tx\n"), None);
    assert!(umask_in(&fs::read_to_string("/proc/self/status").unwrap()).is_some());
}

#[test]
fn a_copy_onto_a_file_system_without_modes_lands_whole_and_other_mode_failures_fail() {
    let t = tempfile::tempdir().unwrap();
    let (src, phone) = (t.path().join("src"), t.path().join("phone"));
    fs::create_dir_all(src.join("Album")).unwrap();
    fs::create_dir(&phone).unwrap();
    src.file("card.jpg", "picture");
    src.file("Album/a.jpg", "a");
    src.file("notes.txt", "n");
    let sc = |_: &str| None;
    let put = |name: &str| put_in(&src.join(name), name, false, &phone, DropOp::Copy, &[], &sc);

    super::fileio::MODE_FAILS.set(Some(libc::EOPNOTSUPP));
    let file = put("card.jpg");
    let folder = put("Album");
    super::fileio::MODE_FAILS.set(Some(libc::EPERM));
    let refused = put("notes.txt");
    super::fileio::MODE_FAILS.set(None);

    assert_eq!(file.unwrap(), "card.jpg");
    assert_eq!(fs::read_to_string(phone.join("card.jpg")).unwrap(), "picture");
    assert_eq!(folder.unwrap(), "Album");
    assert_eq!(fs::read_to_string(phone.join("Album/a.jpg")).unwrap(), "a");
    assert!(refused.is_err(), "a mode change refused for another reason fails the copy");
    let mut names: Vec<_> = fs::read_dir(&phone).unwrap().map(|e| e.unwrap().file_name()).collect();
    names.sort();
    assert_eq!(names, ["Album", "card.jpg"]);
}

#[test]
fn a_folders_gvfs_root_is_found_by_its_mount_id() {
    let t = tempfile::tempdir().unwrap();
    let id = super::fileio::path_mount_id(t.path()).expect("statx gives the folder's mount id");
    // The line's device is one no file carries, as on a btrfs subvolume.
    let info = format!("{id} 1 0:9999 / /run/user/1000/gvfs rw - fuse.gvfsd-fuse gvfsd-fuse rw\n");
    let root = crate::places::gvfs_root(info.as_bytes(), id);
    assert_eq!(root, Some(PathBuf::from("/run/user/1000/gvfs")));
}

#[test]
fn erasing_a_hundred_items_reads_the_mount_table_at_most_once() {
    let t = tempfile::tempdir().unwrap();
    let mut items: Vec<_> = (0..99).map(|i| t.path().join(format!("f{i}"))).collect();
    for f in &items {
        fs::write(f, "x").unwrap();
    }
    let dir = t.folder("folder");
    dir.file("inner", "x");
    items.push(dir);
    let before = super::mounts::TABLE_READS.get();
    for item in &items {
        super::erase(item).unwrap();
    }
    let reads = super::mounts::TABLE_READS.get() - before;
    assert!(reads <= 1, "100 erased items read the mount table {reads} times, at most once");
}

#[test]
fn a_copy_out_of_the_document_portal_follows_no_link() {
    use std::os::unix::fs::symlink;
    let t = tempfile::tempdir().unwrap();
    let outside = t.path().join("outside");
    fs::create_dir_all(outside.join("sub")).unwrap();
    outside.file("key", "secret");
    outside.file("sub/k", "secret");
    let root = t.path().join("doc");
    let dir = root.join("abc/dir");
    fs::create_dir_all(dir.join("tree")).unwrap();
    symlink(&outside, dir.join("link")).unwrap();
    symlink(&outside, dir.join("tree/out")).unwrap();
    dir.file("mine.txt", "mine");
    dir.file("tree/f", "f");
    symlink(&outside, t.path().join("via")).unwrap();
    let dest = t.folder("dest");
    crate::dropdata::DOCUMENT_ROOT.set(Some(root));
    let sc = |_: &str| None;
    let copy = |src: PathBuf| {
        let name = src.file_name().unwrap().to_string_lossy().into_owned();
        put_in(&src, &name, false, &dest, DropOp::Copy, &[], &sc)
    };
    assert!(copy(dir.join("link/key")).is_err(), "a file through a link");
    assert!(copy(dir.join("link/sub")).is_err(), "a folder through a link");
    assert!(!dest.join("key").exists() && !dest.join("sub").exists());
    fs::create_dir(dest.join("sub")).unwrap();
    let (through, into) = (dir.join("link/sub"), dest.join("sub"));
    let replace = yes_all(&through, &into);
    let merged =
        put_in_with(&through, "sub", false, &dest, DropOp::Copy, &[], &sc, replace.as_ref());
    assert!(merged.is_err(), "a folder through a link merges nothing");
    assert!(!into.join("k").exists());
    fs::remove_dir(&into).unwrap();
    copy(dir.join("mine.txt")).unwrap();
    assert_eq!(fs::read_to_string(dest.join("mine.txt")).unwrap(), "mine");
    assert!(copy(dir.join("tree")).is_err(), "a folder holding a link");
    assert!(!dest.join("tree").exists());
    fs::remove_file(dir.join("tree/out")).unwrap();
    copy(dir.join("tree")).unwrap();
    assert_eq!(fs::read_to_string(dest.join("tree/f")).unwrap(), "f");
    copy(t.path().join("via/key")).unwrap();
    assert_eq!(
        fs::read_to_string(dest.join("key")).unwrap(),
        "secret",
        "outside the document portal a link on the way is followed"
    );
}

#[test]
fn a_part_swapped_for_a_link_gets_no_entries() {
    let t = tempfile::tempdir().unwrap();
    let downloads = t.path().join("Downloads");
    let src = downloads.join("Pack");
    fs::create_dir_all(src.join("b")).unwrap();
    src.file("a.bin", "first");
    src.file("b/inner.conf", "inner");
    src.file("c.desktop", "last");
    let outside = t.folder("outside");
    let target = outside.clone();
    super::copy::BEFORE_ENTRY.set(Some(Box::new(move |to: &Path| {
        if to.file_name() == Some("b".as_ref()) {
            let part = to.parent().unwrap();
            fs::rename(part, part.with_extension("gone")).unwrap();
            std::os::unix::fs::symlink(&target, part).unwrap();
        }
    })));
    let put = put_in(&src, "Pack", false, &downloads, DropOp::Copy, &[], &|_| None);
    super::copy::BEFORE_ENTRY.take();
    assert!(put.is_err(), "the copy fails, got {put:?}");
    assert!(
        names_in(&outside).is_empty(),
        "the folder the link names gets nothing, got {:?}",
        names_in(&outside)
    );
}

#[test]
fn a_part_swapped_for_a_link_before_it_lands_is_not_renamed_in() {
    let t = tempfile::tempdir().unwrap();
    let src = t.file("notes.txt", "notes");
    let (dest, outside) = (t.path().join("dest"), t.path().join("outside"));
    fs::create_dir(&dest).unwrap();
    fs::create_dir(&outside).unwrap();
    let to = dest.join("notes.txt");
    let landed = land_part(
        &to,
        |part| super::copy::copy_new(&src, super::copy::Top::Follow, part),
        |part| {
            fs::rename(part, part.with_extension("gone"))?;
            std::os::unix::fs::symlink(&outside, part)
        },
        &AtomicBool::new(false),
    );
    assert!(landed.is_err(), "the put fails, got {landed:?}");
    assert!(names_in(&outside).is_empty());
    assert!(fs::symlink_metadata(&to).is_err());
}

#[test]
fn a_part_folder_owned_by_a_third_account_where_any_account_may_rename_fails_the_copy() {
    let me = super::fileio::euid();
    let (owner, other) = (me + 1, me + 2);
    let stat = |mode, uid| {
        // SAFETY: an all-zero `stat` is a valid value of a plain C struct.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        (st.st_mode, st.st_uid) = (libc::S_IFDIR | mode, uid);
        st
    };
    let kept = |parent_mode, made_uid| {
        super::copy::own_made(&stat(parent_mode, owner), &stat(0o700, made_uid)).is_ok()
    };
    assert!(!kept(0o777, other));
    assert!(!kept(0o770, other));
    assert!(kept(0o777, me));
    assert!(kept(0o777, owner), "the shared folder's owner's folder is kept");
    assert!(kept(0o1777, other), "a folder in a sticky 01777 folder is kept");
    assert!(kept(0o755, other));
}

#[test]
fn a_copy_lands_in_a_folder_its_owner_can_write_but_not_list() {
    let t = tempfile::tempdir().unwrap();
    let src = t.folder("Pack");
    src.file("a.txt", "a");
    t.file("notes.txt", "notes");
    let drop_box = t.folder("drop");
    let mode = |m| fs::set_permissions(&drop_box, fs::Permissions::from_mode(m)).unwrap();
    mode(0o300);
    let folder = put_in(&src, "Pack", false, &drop_box, DropOp::Copy, &[], &|_| None);
    let file = put_in(
        &t.path().join("notes.txt"),
        "notes.txt",
        false,
        &drop_box,
        DropOp::Copy,
        &[],
        &|_| None,
    );
    mode(0o700);
    assert_eq!(folder.unwrap(), "Pack");
    assert_eq!(file.unwrap(), "notes.txt");
    assert_eq!(fs::read_to_string(drop_box.join("Pack/a.txt")).unwrap(), "a");
    assert_eq!(fs::read_to_string(drop_box.join("notes.txt")).unwrap(), "notes");
}

#[test]
fn a_source_folder_swapped_for_a_link_is_not_copied() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    home.file("keys/secret", "SECRET");
    let src = t.path().join("shared/src");
    fs::create_dir_all(src.join("a/keys")).unwrap();
    src.file("a/!first", "first");
    let dest = t.folder("dest");
    let (a, away, target) = (src.join("a"), t.path().join("shared/away"), home.clone());
    super::copy::BEFORE_ENTRY.set(Some(Box::new(move |to: &Path| {
        if to.file_name() == Some("keys".as_ref()) && !away.exists() {
            fs::rename(&a, &away).unwrap();
            std::os::unix::fs::symlink(&target, &a).unwrap();
        }
    })));
    let put = put_in(&src, "src", false, &dest, DropOp::Copy, &[], &|_| None);
    super::copy::BEFORE_ENTRY.take();
    assert!(t.path().join("shared/away").exists(), "the swap ran");
    let copy = dest.join("src");
    assert!(!copy.join("a/keys/secret").exists(), "the copy holds no secret (put_in: {put:?})");
    assert_eq!(names_in(&dest), ["src"]);
}

#[test]
fn a_private_folder_copy_stays_private_while_it_runs() {
    let t = tempfile::tempdir().unwrap();
    let src = t.folder("Private");
    src.file("a.txt", "a");
    src.file("b.txt", "b");
    fs::set_permissions(&src, fs::Permissions::from_mode(0o700)).unwrap();
    let dest = t.folder("dest");
    let checked = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = checked.clone();
    super::copy::BEFORE_ENTRY.set(Some(Box::new(move |to: &Path| {
        let part = fs::metadata(to.parent().unwrap()).unwrap();
        assert_eq!(part.permissions().mode() & 0o077, 0);
        seen.set(seen.get() + 1);
    })));
    let put = put_in(&src, "Private", false, &dest, DropOp::Copy, &[], &|_| None);
    super::copy::BEFORE_ENTRY.take();
    assert_eq!(put.unwrap(), "Private");
    assert_eq!(checked.get(), 2);
    let mode = fs::metadata(dest.join("Private")).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700, "the copy takes the folder's own mode");
}

#[test]
fn a_file_copied_where_modes_cannot_be_set_has_no_group_or_other_bits() {
    let t = tempfile::tempdir().unwrap();
    let (src, phone) = (t.path().join("notes.txt"), t.path().join("phone"));
    fs::write(&src, "notes").unwrap();
    fs::set_permissions(&src, fs::Permissions::from_mode(0o644)).unwrap();
    fs::create_dir(&phone).unwrap();
    super::fileio::MODE_FAILS.set(Some(libc::EOPNOTSUPP));
    let put = put_in(&src, "notes.txt", false, &phone, DropOp::Copy, &[], &|_| None);
    super::fileio::MODE_FAILS.set(None);
    assert_eq!(put.unwrap(), "notes.txt");
    let mode = fs::metadata(phone.join("notes.txt")).unwrap().permissions().mode();
    assert_eq!(mode & 0o077, 0);
}

/// Copies or merges folder `shared` (one file, `note.txt`) into `out`, swapping `note.txt` for a
/// link to a private file just before the copy opens it. Returns what the copy's `note.txt` holds.
fn copy_with_note_swapped(merge: bool) -> Option<Vec<u8>> {
    let t = tempfile::tempdir().unwrap();
    let secret = t.file("secret", "private key");
    let src = t.folder("shared");
    let note = src.file("note.txt", "note");
    let out = t.folder("out");
    let replace = merge.then(|| {
        fs::create_dir(out.join("shared")).unwrap();
        yes(Seen::of(&out.join("shared"))).unwrap()
    });
    super::copy::BEFORE_READ.set(Some(Box::new(move |from: &Path| {
        // A merge reads through its held folder, by another path to the same file.
        let named = from.file_name() == note.file_name();
        if named && !fs::symlink_metadata(&note).unwrap().is_symlink() {
            fs::remove_file(&note).unwrap();
            std::os::unix::fs::symlink(&secret, &note).unwrap();
        }
    })));
    let swapped = src.join("note.txt");
    let _ =
        put_in_with(&src, "shared", false, &out, DropOp::Copy, &[], &|_| None, replace.as_ref());
    super::copy::BEFORE_READ.take();
    assert!(fs::symlink_metadata(swapped).unwrap().is_symlink(), "the swap ran");
    let copy = out.join("shared/note.txt");
    fs::symlink_metadata(&copy).is_ok_and(|m| m.is_file()).then(|| fs::read(&copy).unwrap())
}

#[test]
fn a_folder_copy_or_merge_never_reads_through_a_link_swapped_in_for_a_file() {
    for merge in [false, true] {
        let copied = copy_with_note_swapped(merge);
        assert_ne!(copied.as_deref(), Some(&b"private key"[..]), "merge: {merge}");
    }
}

/// Moves or copies `src` (folder `R`) over `dest/R`, running `swap` once with the path of each entry
/// the merge is about to put into a folder.
fn merge_swapping(src: &Path, dest: &Path, op: DropOp, swap: impl FnMut(&Path) + 'static) {
    super::copy::BEFORE_ENTRY.set(Some(Box::new(swap)));
    let replace = yes_all(src, &dest.join("R"));
    let _ = put_in_with(src, "R", false, dest, op, &[], &|_| None, replace.as_ref());
    super::copy::BEFORE_ENTRY.take();
}

#[test]
fn a_merge_by_move_takes_nothing_through_a_source_folder_swapped_for_a_link() {
    let t = tempfile::tempdir().unwrap();
    let (src, dest) = (t.path().join("src/R"), t.path().join("dest"));
    fs::create_dir_all(src.join("sub")).unwrap();
    fs::create_dir_all(dest.join("R/sub")).unwrap();
    src.file("sub/a.txt", "a");
    src.file("sub/b.txt", "b");
    let elsewhere = t.folder("elsewhere");
    elsewhere.file("a.txt", "theirs a");
    elsewhere.file("b.txt", "theirs b");
    let (sub, away, target) = (src.join("sub"), t.path().join("away"), elsewhere.clone());
    merge_swapping(&src, &dest, DropOp::Move, move |to| {
        if to.file_name() == Some("a.txt".as_ref())
            && !fs::symlink_metadata(&sub).unwrap().is_symlink()
        {
            fs::rename(&sub, &away).unwrap();
            std::os::unix::fs::symlink(&target, &sub).unwrap();
        }
    });
    assert!(t.path().join("away").exists(), "the swap ran");
    for (name, text) in [("a.txt", "theirs a"), ("b.txt", "theirs b")] {
        assert_eq!(fs::read_to_string(elsewhere.join(name)).unwrap(), text);
        let landed = fs::read_to_string(dest.join("R/sub").join(name)).unwrap_or_default();
        assert!(
            !landed.starts_with("theirs"),
            "{name} in the destination is not the link target's"
        );
    }
}

#[test]
fn a_merge_puts_nothing_through_a_destination_folder_swapped_for_a_link() {
    for op in [DropOp::Copy, DropOp::Move] {
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src/R"), t.path().join("dest"));
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::create_dir_all(dest.join("R/sub")).unwrap();
        src.file("sub/a.txt", "a");
        src.file("sub/same.txt", "new");
        dest.file("R/sub/same.txt", "old");
        let elsewhere = t.folder("elsewhere");
        let (sub, away, target) = (dest.join("R/sub"), t.path().join("away"), elsewhere.clone());
        merge_swapping(&src, &dest, op, move |to| {
            if to.file_name() == Some("a.txt".as_ref())
                && !fs::symlink_metadata(&sub).unwrap().is_symlink()
            {
                fs::rename(&sub, &away).unwrap();
                std::os::unix::fs::symlink(&target, &sub).unwrap();
            }
        });
        let made: Vec<_> =
            fs::read_dir(&elsewhere).unwrap().flatten().map(|e| e.file_name()).collect();
        assert!(made.is_empty(), "{op:?}: nothing is made in the link's target, found {made:?}");
        let away = t.path().join("away");
        assert_eq!(fs::read_to_string(away.join("a.txt")).unwrap(), "a", "{op:?}");
        assert_eq!(fs::read_to_string(away.join("same.txt")).unwrap(), "new", "{op:?}");
    }
}

#[test]
fn a_merge_names_a_failed_entry_of_a_folder_it_copies_whole_by_its_own_path() {
    let t = tempfile::tempdir().unwrap();
    let (src, dest) = (t.path().join("src/R"), t.path().join("dest"));
    fs::create_dir_all(src.join("new")).unwrap();
    fs::create_dir_all(dest.join("R")).unwrap();
    let locked = src.file("new/locked.txt", "x");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let ask: crate::progress::EntryAsk = Box::new({
        let asked = asked.clone();
        move |from, _| {
            asked.borrow_mut().push(from.to_path_buf());
            (crate::progress::Decision::Skip, Why::Skipped)
        }
    });

    let replace = yes_all(&src, &dest.join("R"));
    let put = crate::progress::asking_entries(Some(ask), || {
        put_in_with(&src, "R", false, &dest, DropOp::Copy, &[], &|_| None, replace.as_ref())
    });
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o644)).unwrap();

    assert!(put.is_ok(), "{put:?}");
    assert_eq!(*asked.borrow(), [locked]);
}

#[test]
fn same_file_follows_symbolic_and_hard_links_under_other_names() {
    let t = tempfile::tempdir().unwrap();
    let own = t.file("editor.desktop", "x");
    let elsewhere = t.folder("elsewhere");
    let soft = elsewhere.join("soft.desktop");
    std::os::unix::fs::symlink(&own, &soft).unwrap();
    let hard = elsewhere.join("hard.desktop");
    fs::hard_link(&own, &hard).unwrap();
    let copy = elsewhere.join("editor.desktop");
    fs::copy(&own, &copy).unwrap();

    assert!(same_file(&soft, &own), "a symbolic link under another name");
    assert!(same_file(&hard, &own), "a hard link under another name");
    assert!(!same_file(&copy, &own), "a copy of the same name is another file");
    assert!(!same_file(&elsewhere.join("gone"), &own), "a missing file");
}

const LONG_AGO: std::time::Duration = std::time::Duration::from_secs(1_000_000_000);

/// Copies a folder `Project` of `a.txt`, `big.bin` (3 MiB) and `c.txt` into a drive that is lost once
/// a third of `big.bin` is written. `answer` answers each question, given how many came before and
/// the unfinished file. Returns the drive's folder and what the copy left out.
fn cut_copy(
    answer: impl Fn(usize, &Path) -> crate::progress::Decision + 'static,
) -> (tempfile::TempDir, io::Result<LeftOut>) {
    cut_copy_in("", answer)
}

/// [`cut_copy`] with the three files in the folder `sub` of `Project`, whose date is [`LONG_AGO`].
fn cut_copy_in(
    sub: &'static str,
    answer: impl Fn(usize, &Path) -> crate::progress::Decision + 'static,
) -> (tempfile::TempDir, io::Result<LeftOut>) {
    let t = tempfile::tempdir().unwrap();
    let (src, drive) = (t.path().join("Project"), t.path().join("drive"));
    let files = src.join(sub);
    fs::create_dir_all(&files).unwrap();
    fs::create_dir(&drive).unwrap();
    files.file("a.txt", "a");
    files.file("big.bin", vec![7; 3 << 20]);
    files.file("c.txt", "c");
    let dir = fs::File::open(&files).unwrap();
    dir.set_modified(std::time::UNIX_EPOCH + LONG_AGO).unwrap();
    let mut cut = false;
    super::copy::BEFORE_READ.set(Some(Box::new(move |p: &Path| {
        if p.ends_with("big.bin") && !std::mem::replace(&mut cut, true) {
            LOST.set(true);
        }
    })));
    let (asked, on) = (std::cell::Cell::new(0), drive.clone());
    let ask: crate::progress::EntryAsk = Box::new(move |_, _| {
        let part = fs::read_dir(&on).unwrap().next().unwrap().unwrap().path();
        let nth = asked.replace(asked.get() + 1);
        (answer(nth, &part.join(sub).join("big.bin")), Why::Skipped)
    });
    let copied = asking_entries(Some(ask), || {
        metered(&std::sync::Arc::<Meter>::default(), || {
            copy_dir_until(&src, Top::Follow, &drive.join("Project"), &AtomicBool::new(false))
        })
    });
    super::copy::BEFORE_READ.take();
    LOST.set(false);
    (t, copied)
}

fn left_named(left: &LeftOut) -> Vec<(&str, &Why)> {
    (left.named.iter()).map(|l| (l.path.to_str().unwrap(), &l.why)).collect()
}

#[test]
fn a_skip_once_the_drive_is_back_removes_the_unfinished_file() {
    let (t, copied) = cut_copy(|_, big| {
        assert!(big.exists(), "the drive kept it");
        LOST.set(false);
        Decision::Skip
    });
    assert_eq!(left_named(&copied.unwrap()), [("big.bin", &Why::Skipped)]);
    let landed = texts(&t.path().join("drive/Project"));
    assert_eq!(landed, [("a.txt".into(), "a".into()), ("c.txt".into(), "c".into())].into());
}

#[test]
fn a_folder_put_on_a_drive_that_went_fails_whole_without_a_question_for_its_entry() {
    let b = Binned::new();
    b.write("src/Project/a.txt", "a");
    fs::create_dir_all(b.p("dest")).unwrap();
    let on = b.p("dest");
    super::copy::BEFORE_READ.set(Some(Box::new(move |_: &Path| {
        crate::places::PULLED.set(Some(on.clone()));
        LOST.set(true);
    })));
    let ask: crate::progress::EntryAsk = Box::new(|entry, _| panic!("asks about {entry:?}"));
    let put = asking_entries(Some(ask), || {
        metered(&std::sync::Arc::<Meter>::default(), || {
            let target = Target::of(&b.p("dest"));
            b.put_into(&target, "Project", DropOp::Copy, None, &AtomicBool::new(false))
        })
    });
    super::copy::BEFORE_READ.take();
    crate::places::PULLED.take();
    LOST.set(false);
    assert!(put.is_err());
}

#[test]
fn a_retry_writes_the_unfinished_file_again_once_the_drive_is_back() {
    let (t, copied) = cut_copy(|nth, _| {
        LOST.set(nth == 0);
        Decision::Retry
    });
    assert!(copied.unwrap().is_empty());
    let big = t.path().join("drive/Project/big.bin");
    assert_eq!(fs::read(big).unwrap(), vec![7; 3 << 20]);
}

#[test]
fn a_drive_back_after_the_skip_loses_the_unfinished_file_before_the_folder_lands() {
    let (t, copied) = cut_copy(|_, _| {
        super::copy::BEFORE_ENTRY.set(Some(Box::new(|p: &Path| {
            if p.ends_with("c.txt") {
                LOST.set(false);
            }
        })));
        Decision::Skip
    });
    super::copy::BEFORE_ENTRY.take();
    assert_eq!(left_named(&copied.unwrap()), [("big.bin", &Why::Skipped)]);
    assert!(!t.path().join("drive/Project/big.bin").exists());
}

#[test]
fn an_unfinished_file_in_a_subfolder_goes_before_the_folder_takes_its_date() {
    let (t, copied) = cut_copy_in("sub", |_, _| {
        super::copy::BEFORE_ENTRY.set(Some(Box::new(|p: &Path| {
            if p.ends_with("c.txt") {
                LOST.set(false);
            }
        })));
        Decision::Skip
    });
    super::copy::BEFORE_ENTRY.take();
    assert_eq!(left_named(&copied.unwrap()), [("sub/big.bin", &Why::Skipped)]);
    let sub = t.path().join("drive/Project/sub");
    assert!(!sub.join("big.bin").exists());
    let modified = fs::metadata(sub).unwrap().modified().unwrap();
    assert_eq!(modified, std::time::UNIX_EPOCH + LONG_AGO);
}

#[test]
fn a_cancel_with_unfinished_files_left_takes_the_copy_back() {
    let t = tempfile::tempdir().unwrap();
    let (src, to) = (t.path().join("src"), t.path().join("to"));
    fs::create_dir(&src).unwrap();
    for name in ["a", "z"] {
        fs::write(src.join(name), "x").unwrap();
    }
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let cancel = stop.clone();
    let ask: crate::progress::EntryAsk = Box::new(move |from, _| {
        if from.ends_with("z") {
            LOST.set(false);
            cancel.store(true, Ordering::Relaxed);
        }
        (Decision::Skip, Why::Skipped)
    });
    LOST.set(true);
    let made = asking_entries(Some(ask), || {
        metered(&std::sync::Arc::<Meter>::default(), || {
            super::copy::build_dir(&src, Top::Follow, to.as_path(), &stop)
        })
    });
    LOST.set(false);
    assert_eq!(made.unwrap_err().kind(), io::ErrorKind::Interrupted);
    assert!(!to.exists());
}

#[test]
fn an_unfinished_file_that_cannot_be_removed_is_named() {
    let (_t, copied) = cut_copy(|_, _| crate::progress::Decision::Skip);
    let copied = copied.unwrap();
    let [("big.bin", why @ Why::Unfinished(_)), ("c.txt", _)] = left_named(&copied)[..] else {
        panic!("{copied:?}");
    };
    assert_eq!(
        why.line("Project/big.bin"),
        "Project/big.bin (an unfinished copy is left there: The drive cannot be read or written)"
    );
}

#[test]
fn skipping_the_rest_of_a_copy_to_a_lost_drive_keeps_few_descriptors_and_no_file_once_it_is_back() {
    let t = tempfile::tempdir().unwrap();
    let (src, drive) = (t.path().join("Project"), t.path().join("drive"));
    fs::create_dir_all(src.join("sub")).unwrap();
    fs::create_dir(&drive).unwrap();
    for n in 0..100 {
        src.file(format!("{n}"), "a");
        src.file(format!("sub/{n}"), "b");
    }
    let open = std::rc::Rc::new(std::cell::Cell::new(0));
    let (seen, on) = (open.clone(), drive.clone());
    let asked = std::cell::Cell::new(0);
    let ask: crate::progress::EntryAsk = Box::new(move |_, _| {
        seen.set(seen.get().max(super::cut::open_below(&on)));
        asked.set(asked.get() + 1);
        LOST.set(asked.get() < 200);
        (Decision::Skip, Why::Skipped)
    });
    let to = drive.join("Project");
    LOST.set(true);
    let copied = asking_entries(Some(ask), || {
        metered(&std::sync::Arc::<Meter>::default(), || {
            copy_dir_until(&src, Top::Follow, &to, &AtomicBool::new(false))
        })
    });
    assert!(!LOST.replace(false), "200 files failed");
    copied.unwrap();
    let most = open.get();
    assert!(most < 150, "{most} descriptors for 200 files");
    let landed: Vec<_> = (fs::read_dir(&to).unwrap()).map(|e| e.unwrap().file_name()).collect();
    assert_eq!(landed, ["sub"]);
    assert_eq!(fs::read_dir(to.join("sub")).unwrap().count(), 0);
}

#[test]
fn a_file_that_took_the_unfinished_ones_name_stays() {
    let (t, copied) = cut_copy(|nth, big| {
        if nth == 0 {
            LOST.set(false);
            let aside = big.ancestors().nth(3).unwrap().join("aside");
            fs::rename(big, aside).unwrap();
            fs::write(big, "theirs").unwrap();
            return Decision::Retry;
        }
        Decision::Skip
    });
    assert!(matches!(left_named(&copied.unwrap())[..], [("big.bin", Why::Unfinished(_))]));
    let big = t.path().join("drive/Project/big.bin");
    assert_eq!(fs::read_to_string(big).unwrap(), "theirs");
}

#[test]
fn a_put_that_ends_with_its_drive_gone_names_the_part_and_one_back_in_time_removes_it() {
    let t = tempfile::tempdir().unwrap();
    let (src, drive) = (t.path().join("big.bin"), t.path().join("drive"));
    fs::create_dir(&drive).unwrap();
    fs::write(&src, vec![7; 3 << 20]).unwrap();
    let sc = |_: &str| None;
    let put = || {
        metered(&std::sync::Arc::<Meter>::default(), || {
            put_in(&src, "big.bin", false, &drive, DropOp::Copy, &[], &sc)
        })
    };
    let names =
        || -> Vec<PathBuf> { (fs::read_dir(&drive).unwrap()).map(|e| e.unwrap().path()).collect() };
    collect_left();
    LOST.set(true);
    put().unwrap_err();
    let part = names();
    assert_eq!(part.len(), 1);
    LOST.set(false);
    assert!(settle_left(&AtomicBool::new(false)).is_empty());
    assert!(names().is_empty());

    collect_left();
    LOST.set(true);
    put().unwrap_err();
    assert_eq!(settle_left(&AtomicBool::new(false)), names());
    LOST.set(false);

    collect_left();
    LOST.set(true);
    put().unwrap_err();
    LOST.set(false);
    put().unwrap();
    assert!(settle_left(&AtomicBool::new(false)).is_empty());
    assert_eq!(fs::read(drive.join("big.bin")).unwrap().len(), 3 << 20);
}

#[test]
fn a_folder_copy_whose_drive_was_pulled_fails_whole_and_not_at_an_entry() {
    let t = tempfile::tempdir().unwrap();
    let (src, drive) = (t.folder("Project"), t.folder("drive"));
    fs::create_dir(src.join("sub")).unwrap();
    src.file("sub/big.bin", vec![7; 3 << 20]);
    for pulled in [&src, &drive] {
        let asked = std::rc::Rc::new(std::cell::Cell::new(false));
        let ask: crate::progress::EntryAsk = Box::new({
            let asked = asked.clone();
            move |_, _| {
                asked.set(true);
                (crate::progress::Decision::Abort, Why::Skipped)
            }
        });
        crate::places::PULLED.set(Some(pulled.clone()));
        LOST.set(true);
        let copied = asking_entries(Some(ask), || {
            metered(&std::sync::Arc::<Meter>::default(), || {
                copy_dir_until(&src, Top::Follow, &drive.join("Copy"), &AtomicBool::new(false))
            })
        });
        LOST.set(false);
        crate::places::PULLED.set(None);
        assert!(copied.is_err() && !asked.get(), "{}", pulled.display());
    }
}

struct Binned {
    t: tempfile::TempDir,
    bins: crate::trash::Bins,
}

impl Binned {
    fn new() -> Binned {
        Binned::new_in(&std::env::temp_dir())
    }

    fn new_in(dir: &Path) -> Binned {
        let t = tempfile::tempdir_in(dir).unwrap();
        let bins = crate::trash::Bins::new(t.path().join("Trash"), Vec::new());
        for d in ["src", "dest"] {
            fs::create_dir(t.path().join(d)).unwrap();
        }
        Binned { t, bins }
    }

    fn p(&self, n: &str) -> PathBuf {
        self.t.path().join(n)
    }

    fn write(&self, n: &str, text: &str) {
        fs::create_dir_all(self.p(n).parent().unwrap()).unwrap();
        fs::write(self.p(n), text).unwrap();
    }

    fn read(&self, n: &str) -> String {
        fs::read_to_string(self.p(n)).unwrap_or_default()
    }

    /// Puts `src/NAME` into `dest` over all that clashes there.
    fn put(&self, name: &str, op: DropOp, stop: &AtomicBool) -> Result<Landing, Unlanded> {
        self.put_over(name, op, &self.all_yes(name, op), stop)
    }

    fn put_over(
        &self,
        name: &str,
        op: DropOp,
        over: &Replacing,
        stop: &AtomicBool,
    ) -> Result<Landing, Unlanded> {
        self.put_into(&Target::of(&self.p("dest")), name, op, Some(over), stop)
    }

    fn put_into(
        &self,
        target: &Target,
        name: &str,
        op: DropOp,
        over: Option<&Replacing>,
        stop: &AtomicBool,
    ) -> Result<Landing, Unlanded> {
        super::put_in_until(
            &self.p("src").join(name),
            name,
            false,
            None,
            &target.open()?,
            op,
            &[],
            &|_| None,
            over,
            Some(&self.bins),
            None,
            stop,
        )
    }

    fn all_yes(&self, name: &str, op: DropOp) -> Replacing {
        let (src, at) = (self.p("src").join(name), self.p("dest").join(name));
        Replacing {
            seen: Seen::of(&at).unwrap(),
            files: super::merge_clashes(&src, &at, op == DropOp::Move).into_iter().collect(),
            ..Replacing::default()
        }
    }

    /// A Yes to the question about `src/NAME` put into `dest` over a file.
    fn yes(&self, name: &str, op: DropOp) -> Replacing {
        use crate::replace::{Asker, Clashes, Step, Verdict, clash_at};
        use reprisekit::controls::replacebox::Answer;
        let (src, dest) = (self.p("src").join(name), self.p("dest"));
        let found = vec![clash_at(&src, &dest, op, false)];
        let bins = || Some(self.bins.clone());
        let c = Clashes::read_in(bins, found, [(src.as_path(), op)], |_| dest.clone());
        match Asker::new(c.found).losing(c.gone).answer(Answer::Yes) {
            Step::Done(verdicts) => match &verdicts[..] {
                [Verdict::Replace(over)] => over.clone(),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
    }

    /// The history of `landing`, a put of `src/NAME` by `op`.
    fn history(&self, name: &str, op: DropOp, landing: Landing) -> crate::undo::UndoStack {
        use crate::undo::{Undoable, item_id, landed};
        let (merge, mut steps) = (landing.over.merge, landing.over.steps);
        let at = self.p("dest").join(&landing.name);
        if !merge {
            steps.push(Undoable::landed(
                (&self.p("src").join(name), op == DropOp::Move),
                at.clone(),
                false,
                item_id(&at),
                landed(&at),
                landing.left.stayed,
                None,
            ));
        }
        let mut u = crate::undo::UndoStack::default();
        u.push_all(steps);
        u
    }

    /// Every file under `src` and `dest` with its text, and every folder with its mode.
    fn tree(&self) -> Vec<(PathBuf, String)> {
        let (mut out, mut dirs) = (Vec::new(), vec![self.p("src"), self.p("dest")]);
        while let Some(dir) = dirs.pop() {
            let mode = fs::metadata(&dir).unwrap().permissions().mode();
            for e in fs::read_dir(&dir).unwrap() {
                let path = e.unwrap().path();
                match path.is_dir() {
                    true => dirs.push(path),
                    false => out.push((path.clone(), fs::read_to_string(&path).unwrap())),
                }
            }
            out.push((dir, format!("{mode:o}")));
        }
        out.sort();
        out
    }

    fn binned(&self) -> Vec<String> {
        let mut out: Vec<_> = (fs::read_dir(self.p("Trash/files")).into_iter().flatten())
            .map(|e| crate::trash::trashed(&e.unwrap().path()).unwrap().original)
            .map(|p| p.strip_prefix(self.t.path()).unwrap().display().to_string())
            .collect();
        out.sort();
        out
    }
}

#[test]
fn a_replaced_file_goes_to_the_bin_with_its_place_and_undo_and_redo_swap_them() {
    for op in [DropOp::Copy, DropOp::Move] {
        let b = Binned::new();
        b.write("src/a.txt", "new");
        b.write("dest/a.txt", "old");
        let before = b.tree();
        let landing = b.put("a.txt", op, &AtomicBool::new(false)).unwrap();
        assert!(landing.replaced && !landing.over.gone, "{op:?}");
        assert_eq!(b.read("dest/a.txt"), "new");
        assert_eq!(b.binned(), ["dest/a.txt"], "{op:?}");
        let after = b.tree();
        let mut u = b.history("a.txt", op, landing);
        for _ in 0..2 {
            u.undo_in(Some(&b.bins), false).unwrap().unwrap();
            assert_eq!(b.tree(), before, "{op:?}");
            u.redo_in(Some(&b.bins)).unwrap().unwrap();
            assert_eq!(b.tree(), after, "{op:?}");
        }
    }
}

#[test]
fn a_drive_of_no_known_type_swaps_nothing_and_a_move_to_a_fuse_drive_copies() {
    let (near, far) = crate::testfs::two_drives();
    let (new, old) = (near.file("a.txt", "new"), far.file("a.txt", "old"));
    let swap = |over: &Path| super::exchange(&new, over).unwrap_err().raw_os_error();
    assert_eq!(swap(&near.path().join("gone/a.txt")), Some(libc::EINVAL));
    let (from, there) = (fs::metadata(&new).unwrap(), fs::metadata(&old).unwrap());
    FS_TYPE.set(Some(crate::props::FUSE as u64));
    let (expect, stop) = ((there.dev(), there.ino()), AtomicBool::new(false));
    let moved = replace_file(&new, &old, &from, None, true, expect, &stop);
    FS_TYPE.set(None);
    assert!(moved.is_ok_and(|(_, left)| left.is_empty()) && !new.exists());
    assert_eq!(fs::read_to_string(old).unwrap(), "new");
}

#[test]
fn a_move_that_takes_no_second_name_never_swaps_its_source_with_the_file_there() {
    for gone in [false, true] {
        let b = Binned::new();
        b.write("src/a.txt", "new");
        b.write("dest/a.txt", "old");
        let over = b.yes("a.txt", DropOp::Move);
        let over = if gone { over.for_good() } else { over };
        let src = b.p("src/a.txt");
        let is_new = move || assert_eq!(fs::read_to_string(src).unwrap(), "new");
        let looks = dead::during("exchange", &b.p("dest/a.txt"), is_new);
        NO_LINK.set(true);
        let landing = b.put_over("a.txt", DropOp::Move, &over, &AtomicBool::new(false));
        NO_LINK.set(false);
        looks.join().unwrap();
        assert_eq!(landing.unwrap().over.gone, gone);
        assert_eq!((b.read("src/a.txt"), b.read("dest/a.txt")), ("".into(), "new".into()));
        assert_eq!(b.binned().len(), usize::from(!gone));
    }
}

#[test]
fn a_move_over_a_file_takes_what_is_written_to_its_source_and_leaves_another_file_there() {
    for over_it in [false, true] {
        let b = Binned::new();
        b.write("src/a.txt", "new");
        b.write("dest/a.txt", "old");
        let src = b.p("src/a.txt");
        let write = move || {
            let to = if over_it { src.with_file_name("tmp") } else { src.clone() };
            fs::write(&to, "later").unwrap();
            fs::rename(to, src).unwrap();
        };
        let wrote = dead::during("exchange", &b.p("dest/a.txt"), write);
        let left = b.put("a.txt", DropOp::Move, &AtomicBool::new(false)).unwrap().left;
        wrote.join().unwrap();
        let (now, stays) = match over_it {
            false => (("", "later"), None),
            true => (("later", "new"), Some(&Why::Changed)),
        };
        assert_eq!((&*b.read("src/a.txt"), &*b.read("dest/a.txt")), now);
        assert_eq!(left.named.first().map(|l| &l.why), stays);
    }
}

#[test]
fn a_move_out_of_a_read_only_folder_changes_nothing_or_tells_of_the_name_that_stays() {
    let b = Binned::new();
    b.write("src/a.txt", "new");
    b.write("dest/a.txt", "old");
    let src = b.p("src");
    let lock = move || fs::set_permissions(&src, fs::Permissions::from_mode(0o555)).unwrap();
    lock();
    let before = b.tree();
    let refused = b.put("a.txt", DropOp::Move, &AtomicBool::new(false)).unwrap_err().error;
    assert_eq!(refused.to_string(), "Access is denied");
    assert_eq!(b.tree(), before);

    fs::set_permissions(b.p("src"), fs::Permissions::from_mode(0o755)).unwrap();
    let locked = dead::during("exchange", &b.p("dest/a.txt"), lock);
    let left = b.put("a.txt", DropOp::Move, &AtomicBool::new(false)).unwrap().left;
    locked.join().unwrap();
    fs::set_permissions(b.p("src"), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        left.text("a.txt", true),
        "a.txt was moved, but it also stays where it was. Both are the same file, so a change to \
         one shows in the other."
    );
    assert_eq!((b.read("src/a.txt"), b.read("dest/a.txt")), ("new".into(), "new".into()));
}

#[test]
fn a_drive_that_gives_each_link_a_number_of_its_own_takes_the_old_file_into_its_bin() {
    for op in [DropOp::Copy, DropOp::Move] {
        let b = Binned::new();
        b.write("src/a.txt", "new");
        b.write("dest/a.txt", "old");
        let at = b.p("dest/a.txt");
        // A copy with the same times takes the place of the link.
        let renumber = {
            let at = at.clone();
            move || {
                let mut parts = fs::read_dir(at.parent().unwrap()).unwrap().flatten();
                let is_link =
                    |e: &fs::DirEntry| e.path() != at && fs::read(e.path()).unwrap() == b"old";
                let link = parts.find(is_link).unwrap().path();
                let copy = at.with_file_name("copy");
                fs::copy(&at, &copy).unwrap();
                let times = fs::metadata(&at).unwrap().modified().unwrap();
                fs::File::open(&copy).unwrap().set_modified(times).unwrap();
                fs::rename(copy, link).unwrap();
            }
        };
        let drive = dead::during("ask", &at, renumber);
        NO_EXCHANGE.set(true);
        let landing = b.put("a.txt", op, &AtomicBool::new(false));
        NO_EXCHANGE.set(false);
        drive.join().unwrap();
        assert!(landing.is_ok_and(|landing| landing.replaced), "{op:?}");
        assert_eq!(b.read("dest/a.txt"), "new", "{op:?}");
        assert_eq!(b.binned(), ["dest/a.txt"], "{op:?}");
        assert_eq!(b.read("Trash/files/a.txt"), "old", "{op:?}");
    }
}

#[test]
fn an_old_file_that_is_nowhere_after_the_swap_is_told_as_gone_and_not_as_kept() {
    for op in [DropOp::Copy, DropOp::Move] {
        let b = Binned::new();
        b.write("src/a.txt", "new");
        b.write("dest/a.txt", "old");
        let dirs = [b.p("src"), b.p("dest")];
        let lose = move || {
            let mut files = dirs.iter().flat_map(|dir| fs::read_dir(dir).unwrap().flatten());
            let old = files.find(|e| fs::read(e.path()).unwrap() == b"old").unwrap();
            fs::remove_file(old.path()).unwrap();
        };
        let other = dead::during("exchange", &b.p("dest/a.txt"), lose);
        let over = b.put("a.txt", op, &AtomicBool::new(false)).unwrap().over;
        other.join().unwrap();
        assert_eq!((b.read("dest/a.txt").as_str(), over.gone), ("new", true), "{op:?}");
        assert_eq!(over.kept, [], "{op:?}");
    }
}

#[test]
fn a_move_over_a_file_on_fat_that_cannot_flush_the_new_name_keeps_the_original() {
    for (fs, far, goes) in [
        (0x4d44, true, false),
        (0x4d44, false, false),
        (0x2011_bab0, false, false),
        (0xef53, true, true),
        (0xef53, false, true),
    ] {
        let b = Binned::new();
        b.write("src/a.txt", "new");
        b.write("dest/a.txt", "old");
        let before = b.tree();
        // Gone for good: no flush of a file in the bin comes before that of the new name.
        let over = b.yes("a.txt", DropOp::Move).for_good();
        crate::trash::CROSS_MOUNTS.set(far);
        NO_EXCHANGE.set(fs == 0x2011_bab0);
        let put = || b.put_over("a.txt", DropOp::Move, &over, &AtomicBool::new(false));
        let landing = crate::testfs::unflushable(fs, put);
        NO_EXCHANGE.set(false);
        crate::trash::CROSS_MOUNTS.set(false);
        assert_eq!((landing.is_ok(), b.tree() == before), (goes, !goes), "{fs:x} far: {far}");
        let now = (b.read("src/a.txt"), b.read("dest/a.txt"));
        assert!(!goes || now == ("".into(), "new".into()), "{fs:x} far: {far}");
    }
}

#[test]
fn a_move_to_another_drive_that_could_not_write_the_copy_changes_nothing() {
    use crate::progress::{FLUSH_FAULT, FlushFault};
    for (told, fault) in [("by the flush", FlushFault::Denied), ("at the end", FlushFault::AtClose)]
    {
        let b = Binned::new();
        b.write("src/a.txt", "new");
        b.write("dest/a.txt", "old");
        let before = b.tree();
        crate::trash::CROSS_MOUNTS.set(true);
        FLUSH_FAULT.set(Some(fault));
        let put = b.put("a.txt", DropOp::Move, &AtomicBool::new(false));
        FLUSH_FAULT.set(None);
        crate::trash::CROSS_MOUNTS.set(false);
        assert!(put.is_err(), "{told}");
        assert_eq!(b.tree(), before, "{told}");
    }
}

#[test]
fn a_put_on_a_drive_that_hides_what_it_could_not_write_changes_nothing() {
    use crate::progress::{Cause, Hidden};
    let room = 5 << 30;
    for (hidden, left, want) in [
        (Hidden::Error, 0, Some(Cause::Full)),
        (Hidden::Error, 40 << 10, Some(Cause::Full)),
        (Hidden::Error, room, Some(Cause::Gone)),
        (Hidden::Cut, 0, Some(Cause::Full)),
        (Hidden::Cut, 40 << 10, Some(Cause::Full)),
        (Hidden::Cut, room, Some(Cause::Full)),
        (Hidden::Middle, 40 << 10, Some(Cause::Full)),
        (Hidden::Open, 40 << 10, Some(Cause::Item)),
        (Hidden::Open, room, None),
        (Hidden::Nothing, 0, None),
        (Hidden::Nothing, 40 << 10, None),
        (Hidden::Nothing, room, None),
    ] {
        for (name, op) in [("a.txt", DropOp::Copy), ("a.txt", DropOp::Move), ("R", DropOp::Move)] {
            let b = Binned::new();
            b.write("src/a.txt", "new");
            b.write("dest/a.txt", "old");
            b.write("src/R/in/b.txt", "new");
            b.write("dest/R/there.txt", "there");
            let before = b.tree();
            crate::trash::CROSS_MOUNTS.set(true);
            let put =
                crate::testfs::hiding(hidden, left, || b.put(name, op, &AtomicBool::new(false)));
            crate::trash::CROSS_MOUNTS.set(false);
            let cause = put.err().map(|u| Cause::of(&u.error.into_io()));
            let row = format!("{name} {op:?}, {hidden:?}, {left} left");
            assert_eq!(cause, want, "{row}");
            assert_eq!(b.tree() == before, want.is_some(), "{row}");
        }
    }
}

#[test]
fn a_put_over_a_file_flushes_the_old_one_in_the_bin_and_then_the_new_one_where_it_landed() {
    let replaced = &[
        "Trash/files",
        "Trash/info",
        "Trash/info/a.txt.trashinfo",
        "Trash/info",
        "Trash/files/a.txt",
        "Trash/files",
        "Trash",
        "",
        "dest",
        "dest/a.txt",
        "dest",
        "",
    ][..];
    let within = &[replaced, &["src"]].concat()[..];
    let beside = &["dest/a (2).txt", "dest", ""][..];
    for (fs, op, far, saved, order) in [
        (0x2011_bab0, DropOp::Move, true, false, replaced),
        (0x4d44, DropOp::Move, true, true, beside),
        (0x4d44, DropOp::Move, false, false, within),
        (0x2011_bab0, DropOp::Move, false, false, within),
        (0x7366_746e, DropOp::Move, false, false, within),
        (0xef53, DropOp::Move, false, false, &[]),
        (0x7366_746e, DropOp::Copy, false, false, replaced),
    ] {
        let b = Binned::new();
        b.write("src/a.txt", "new");
        b.write("dest/a.txt", "old");
        if saved {
            let at = b.p("dest/a.txt");
            super::put::IN_FLUSH.set(Some(Box::new(move || {
                fs::write(at, "saved").unwrap();
                // The copy gets its name by a rename on its own drive.
                crate::trash::CROSS_MOUNTS.set(false);
            })));
        }
        crate::trash::CROSS_MOUNTS.set(far);
        let synced = crate::testfs::synced(fs, b.t.path(), || {
            assert!(b.put("a.txt", op, &AtomicBool::new(false)).is_ok());
        });
        crate::trash::CROSS_MOUNTS.set(false);
        assert_eq!(synced, order, "{op:?} far: {far} saved: {saved}");
    }
}

#[test]
fn an_old_file_that_an_unplugged_stick_keeps_is_flushed_under_its_new_name() {
    if !reprisebus::testsession::alone_with_mounts() {
        return;
    }
    let (t, stick) = (tempfile::tempdir().unwrap(), crate::testfs::stick());
    let new = t.file("a.txt", "new");
    let over =
        Replacing { seen: Seen::of(&stick.file("a.txt", "old")).unwrap(), ..Replacing::default() };
    let mut synced = crate::testfs::synced(0x4d44, &stick, || {
        super::mounts::uses(&stick);
        crate::testfs::replug();
        let over = over.for_good();
        put_in_with(&new, "a.txt", false, &stick, DropOp::Copy, &[], &|_| None, Some(&over))
            .unwrap();
    });
    assert_eq!(fs::read_to_string(stick.join("a (2).txt")).unwrap(), "old");
    synced[0] = synced[0].ends_with(".part").to_string();
    assert_eq!(synced, ["true", "", "a (2).txt", "", "a.txt", ""]);
}

#[test]
fn a_move_over_a_file_that_goes_for_good_has_the_new_name_on_the_disk_before_the_old_file_goes() {
    let landed = &["dest/a.txt", "dest", "", "src"][..];
    for (fs, swaps, order) in [
        // The old file waits under another name, or it hides the new one.
        (0x4d44, true, &[&["dest/PART", "dest", ""], landed].concat()[..]),
        (0x2011_bab0, false, &[&["dest/PART", "dest", ""], landed].concat()),
        (0x7366_746e, false, landed),
        (0xef53, true, &[]),
    ] {
        let b = Binned::new();
        b.write("src/a.txt", "new");
        b.write("dest/a.txt", "old");
        let over = b.yes("a.txt", DropOp::Move).for_good();
        NO_EXCHANGE.set(!swaps);
        let mut synced = crate::testfs::synced(fs, b.t.path(), || {
            let put = b.put_over("a.txt", DropOp::Move, &over, &AtomicBool::new(false));
            assert!(put.is_ok_and(|landing| landing.over.gone), "{fs:x}");
        });
        NO_EXCHANGE.set(false);
        for path in synced.iter_mut().filter(|path| path.ends_with(".part")) {
            *path = "dest/PART".into();
        }
        assert_eq!(synced, order, "{fs:x}");
        assert_eq!(b.tree().len(), 3, "{fs:x}: src, dest and the new file");
        assert_eq!(b.read("dest/a.txt"), "new", "{fs:x}");
    }
}

#[test]
fn a_move_to_another_drive_bins_what_it_replaces_after_its_copy() {
    let b = Binned::new();
    b.write("src/a.txt", "new");
    b.write("dest/a.txt", "old");
    let before = b.tree();
    crate::trash::CROSS_MOUNTS.set(true);
    let landing = b.put("a.txt", DropOp::Move, &AtomicBool::new(false));
    crate::trash::CROSS_MOUNTS.set(false);
    let landing = landing.unwrap();
    assert_eq!((b.read("src/a.txt"), b.read("dest/a.txt")), ("".into(), "new".into()));
    assert_eq!(b.binned(), ["dest/a.txt"]);
    let mut u = b.history("a.txt", DropOp::Move, landing);
    u.undo_in(Some(&b.bins), false).unwrap().unwrap();
    assert_eq!(b.tree(), before);
}

#[test]
fn undo_of_a_merge_puts_both_folders_back_as_they_were() {
    for op in [DropOp::Copy, DropOp::Move] {
        let b = Binned::new();
        b.write("src/R/.hidden", "a.txt\nin\n");
        b.write("src/R/a.txt", "new a");
        b.write("src/R/in/b.txt", "new b");
        b.write("src/R/in/only.txt", "only");
        b.write("src/R/whole/w.txt", "whole");
        b.write("dest/R/a.txt", "old a");
        b.write("dest/R/in/b.txt", "old b");
        b.write("dest/R/kept.txt", "kept");
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o750);
        fs::set_permissions(b.p("src/R/in"), mode).unwrap();
        let before = b.tree();
        let landing = b.put("R", op, &AtomicBool::new(false)).unwrap();
        assert_eq!(b.p("src/R").exists(), op == DropOp::Copy);
        assert_eq!(
            (b.read("dest/R/a.txt"), b.read("dest/R/in/b.txt")),
            ("new a".into(), "new b".into())
        );
        assert_eq!(b.binned(), ["dest/R/a.txt", "dest/R/in/b.txt"], "{op:?}");
        let mut u = b.history("R", op, landing);
        u.undo_in(Some(&b.bins), false).unwrap().unwrap();
        assert_eq!(b.tree(), before, "{op:?}");
        assert_eq!(u.redo_head().is_some(), op == DropOp::Copy, "{op:?}");
    }
}

#[test]
fn a_merge_waits_for_the_disk_only_where_the_old_file_goes_for_good() {
    for (gone, flushes) in [(false, 0), (true, 3)] {
        let b = Binned::new();
        for name in ["a.txt", "b.txt", "in/c.txt"] {
            b.write(&format!("src/R/{name}"), "new");
            b.write(&format!("dest/R/{name}"), "old");
        }
        let files = merge_clashes(&b.p("src/R"), &b.p("dest/R"), false);
        let over = Replacing {
            seen: Seen::of(&b.p("dest/R")).unwrap(),
            gone: (files.iter().filter(|_| gone)).map(|(at, _)| at.clone()).collect(),
            files: files.into_iter().collect(),
            ..Replacing::default()
        };
        super::put::FLUSHES.set(0);
        let put = b.put_over("R", DropOp::Copy, &over, &AtomicBool::new(false));
        assert!(put.is_ok(), "{:?}", put.err().map(|e| e.error));
        assert_eq!(super::put::FLUSHES.get(), flushes, "gone: {gone}");
        assert_eq!(b.binned().len(), if gone { 0 } else { 3 });
        assert_eq!(b.read("dest/R/in/c.txt"), "new");
    }
}

#[test]
fn a_merge_within_a_drive_flushes_each_entry_before_the_next_and_so_does_its_undo() {
    let up = |dir: &str| -> Vec<String> {
        Path::new(dir).ancestors().map(|at| at.display().to_string()).collect()
    };
    // Each folder that is empty by then goes, and the one it was in is flushed.
    let put = [
        up("dest/R/a.txt"),
        vec!["src/R".into()],
        up("dest/R/in/b.txt"),
        ["src/R/in", "src/R", "src"].map(Into::into).into(),
    ];
    let undone = [
        up("src/R"),
        up("src/R/in"),
        up("src/R/in/b.txt"),
        vec!["dest/R/in".into()],
        up("src/R/a.txt"),
        vec!["dest/R".into()],
    ];
    for (fs, waits) in [(0x4d44, true), (0x2011_bab0, true), (0x7366_746e, true), (0xef53, false)] {
        let b = Binned::new();
        b.write("src/R/a.txt", "new");
        b.write("src/R/in/b.txt", "new");
        b.write("dest/R/in/there.txt", "there");
        let mut landing = None;
        let synced = crate::testfs::synced(fs, b.t.path(), || {
            landing = b.put("R", DropOp::Move, &AtomicBool::new(false)).ok();
        });
        assert_eq!(synced, if waits { put.concat() } else { vec![] }, "{fs:x}");
        let mut u = b.history("R", DropOp::Move, landing.unwrap());
        let synced = crate::testfs::synced(fs, b.t.path(), || {
            u.undo_in(Some(&b.bins), false).unwrap().unwrap();
        });
        assert_eq!(synced, if waits { undone.concat() } else { vec![] }, "Undo {fs:x}");
    }
}

/// Runs with swaps, with hard links only, with neither, on a FUSE drive whose program takes a swap
/// for a rename, and on one like that of ntfs-3g ([`crate::testfs::by_name`]).
fn each_way(run: impl Fn(&str)) {
    for way in ["swap", "link", "bare"] {
        NO_EXCHANGE.set(way == "link");
        NO_LINK.set(way == "bare");
        FS_TYPE.set((way == "bare").then_some(crate::props::FUSE as u64));
        run(way);
    }
    NO_LINK.set(false);
    crate::testfs::by_name(libc::ENOENT, || run("by name"));
}

#[test]
fn a_name_always_holds_the_old_file_or_the_new_one() {
    // The end comes with the new file at the name and the old one not in the bin yet.
    let looks: fn(&Path, &Path) -> std::io::Result<()> = |at, now| {
        let read = |p: &Path| fs::read_to_string(p).unwrap();
        assert!(read(at).starts_with("new"), "{}", at.display());
        assert!(read(now).starts_with("old"), "{}", now.display());
        Ok(())
    };
    let refuses: fn(&Path, &Path) -> std::io::Result<()> = |_, _| Err(std::io::Error::other("no"));
    let ends: fn(&Path, &Path) -> std::io::Result<()> =
        |_, _| std::panic::resume_unwind(Box::new("the end"));
    each_way(|way| {
        for (op, name) in [
            (DropOp::Copy, "a.txt"),
            (DropOp::Move, "a.txt"),
            (DropOp::Copy, "R"),
            (DropOp::Move, "R"),
        ] {
            let file = if name == "R" { "R/in/a.txt" } else { name };
            let b = Binned::new();
            b.write(&format!("src/{file}"), "new");
            b.write(&format!("dest/{file}"), "old");
            let before = b.tree();
            let go = AtomicBool::new(false);
            let put = |hook| {
                super::AFTER_SWAP.set(Some(hook));
                let put = std::panic::AssertUnwindSafe(|| b.put(name, op, &go));
                let put = std::panic::catch_unwind(put);
                super::AFTER_SWAP.set(None);
                put
            };
            if way != "bare" {
                let refused = put(refuses).unwrap().unwrap_err();
                assert!(!refused.over.gone && refused.over.steps.is_empty(), "{way} {op:?}");
                assert_eq!(b.tree(), before, "{way} {op:?} {name}: both are back");
                assert_eq!(b.binned(), [""; 0], "{way} {op:?} {name}");

                let _bin = crate::trash::TempBin::at(b.t.path());
                assert!(put(ends).is_err(), "{way} {op:?} {name}");
                assert_eq!(b.read(&format!("dest/{file}")), "new", "{way} {op:?}");
                assert_eq!(b.read(&format!("src/{file}")), "new", "{way} {op:?}");
                // A later copy sweeps the folder.
                b.write("src/later.txt", "later");
                super::put_in(
                    &b.p("src/later.txt"),
                    "later.txt",
                    false,
                    b.p(&format!("dest/{file}")).parent().unwrap(),
                    DropOp::Copy,
                    &[],
                    &|_| None,
                )
                .unwrap();
                assert_eq!(b.binned(), [format!("dest/{file}")], "{way} {op:?} {name}");
                continue;
            }
            put(looks).unwrap().unwrap();
            assert_eq!(b.read(&format!("dest/{file}")), "new", "{way} {op:?}");
            assert_eq!(b.binned(), [format!("dest/{file}")], "{way} {op:?} {name}");
        }
    });
    each_way(|way| {
        for op in [DropOp::Copy, DropOp::Move] {
            let b = Binned::new();
            b.write("src/R/a.txt", "new a");
            b.write("src/R/b.txt", "new b");
            b.write("dest/R/a.txt", "old a");
            b.write("dest/R/b.txt", "old b");
            let before = b.tree();
            super::AFTER_SWAP.set(Some(looks));
            let landing = b.put("R", op, &AtomicBool::new(false));
            super::AFTER_SWAP.set(None);
            let mut u = b.history("R", op, landing.unwrap());
            assert_eq!(b.binned(), ["dest/R/a.txt", "dest/R/b.txt"], "{way} {op:?}");
            u.undo_in(Some(&b.bins), false).unwrap().unwrap();
            assert_eq!(b.tree(), before, "{way} {op:?}");
        }
    });
}

#[test]
fn a_second_undo_after_one_that_did_not_get_through_brings_the_old_file_back() {
    // The old file is on a drive with its own bin, in a folder reached through a link.
    let mut b = Binned::new();
    fs::remove_dir(b.p("dest")).unwrap();
    fs::create_dir_all(b.p("drive/real")).unwrap();
    std::os::unix::fs::symlink(b.p("drive/real"), b.p("dest")).unwrap();
    let mounts = vec![b.t.path().to_path_buf(), b.p("drive")];
    b.bins = crate::trash::Bins::new(b.p("Trash"), mounts);
    b.write("src/a.txt", "new");
    b.write("dest/a.txt", "old");
    let landing = b.put("a.txt", DropOp::Move, &AtomicBool::new(false)).unwrap();
    let mut u = b.history("a.txt", DropOp::Move, landing);
    b.write("src/a.txt", "in the way");
    u.undo_in(Some(&b.bins), false).unwrap().unwrap();
    assert_eq!(b.read("dest/a.txt"), "new");
    fs::remove_file(b.p("src/a.txt")).unwrap();
    u.undo_in(Some(&b.bins), false).unwrap().unwrap();
    assert_eq!((b.read("src/a.txt"), b.read("dest/a.txt")), ("new".into(), "old".into()));
}

#[test]
fn a_put_into_a_link_to_another_drive_asks_about_and_uses_the_bin_there() {
    // A stick has a bin at its top; a btrfs subvolume in the home folder is no mount and has none.
    for (stick, op) in
        [(true, DropOp::Copy), (true, DropOp::Move), (false, DropOp::Copy), (false, DropOp::Move)]
    {
        let (t, far) = crate::testfs::two_drives();
        let tops = [t.path(), far.path()].map(Path::to_path_buf);
        let mounts = if stick { tops.into() } else { Vec::new() };
        let bins = crate::trash::Bins::new(t.path().join("Trash"), mounts);
        let b = Binned { t, bins };
        std::os::unix::fs::symlink(far.path(), b.p("dest")).unwrap();
        b.write("src/a.txt", "new");
        b.write("dest/a.txt", "old");
        let before = b.tree();
        assert_eq!(b.bins.recyclable(&b.p("dest/a.txt")), stick, "a Delete");
        let over = b.yes("a.txt", op);
        assert_eq!(over.gone.is_empty(), stick, "{op:?}: what the box says");
        let landing = b.put_over("a.txt", op, &over, &AtomicBool::new(false)).unwrap();
        assert_eq!(b.read("dest/a.txt"), "new", "{op:?}");
        assert_eq!(landing.over.gone, !stick, "{op:?}");
        assert_eq!(b.binned(), [""; 0], "{op:?}: nothing crosses drives");
        if stick {
            let mut u = b.history("a.txt", op, landing);
            u.undo_in(Some(&b.bins), false).unwrap().unwrap();
            let mut after = b.tree();
            after.retain(|(path, _)| !path.to_string_lossy().contains(".Trash-"));
            assert_eq!(after, before, "{op:?}");
        }
    }
}

#[test]
fn a_put_moves_nothing_once_the_link_to_its_folder_was_changed_after_the_question() {
    for op in [DropOp::Copy, DropOp::Move] {
        let b = Binned::new();
        fs::remove_dir(b.p("dest")).unwrap();
        b.write("src/a.txt", "new");
        b.write("asked/a.txt", "old");
        b.write("full/a.txt", "other");
        fs::create_dir(b.p("empty")).unwrap();
        let lead = |to: &str| {
            let _ = fs::remove_file(b.p("dest"));
            std::os::unix::fs::symlink(b.p(to), b.p("dest")).unwrap();
        };
        lead("asked");
        let (over, target) = (b.yes("a.txt", op), Target::of(&b.p("dest")));
        let go = AtomicBool::new(false);
        for other in ["full", "empty"] {
            lead(other);
            let before = b.tree();
            let put = b.put_into(&target, "a.txt", op, Some(&over), &go).unwrap_err();
            assert_eq!(put.error.to_string(), reprisekit::tr!("put-link-changed"));
            assert_eq!(b.tree(), before, "{op:?} {other}");
            assert_eq!(b.read("asked/a.txt"), "old", "{op:?} {other}");
        }
        lead("asked");
        b.put_into(&target, "a.txt", op, Some(&over), &go).unwrap();
        assert_eq!(b.read("asked/a.txt"), "new", "{op:?}: a Retry");
        assert_eq!(b.binned(), ["dest/a.txt"], "{op:?}");

        // Renamed and made anew: the new folder is the one that the path names.
        b.write("src/a.txt", "newer");
        fs::rename(b.p("asked"), b.p("was")).unwrap();
        fs::create_dir(b.p("asked")).unwrap();
        b.put_into(&target, "a.txt", op, Some(&over), &go).unwrap();
        assert_eq!((b.read("asked/a.txt"), b.read("was/a.txt")), ("newer".into(), "new".into()));
    }
}

#[test]
fn a_link_put_in_the_place_of_a_folder_gets_nothing_of_a_put_into_it() {
    let go = AtomicBool::new(false);
    for op in [DropOp::Copy, DropOp::Move] {
        for (name, answer) in [("a.txt", ""), ("a.txt", "both"), ("a.txt", "yes"), ("R", "yes")] {
            for then in ["asked", "looked", "opened"] {
                let case = format!("{op:?} {name} {answer} {then}");
                let b = Binned::new();
                b.write("src/a.txt", "new");
                b.write("src/R/in.txt", "new");
                b.write("src/R/free.txt", "new");
                b.write("away/R/in.txt", "mine");
                if !answer.is_empty() {
                    b.write("dest/a.txt", "old");
                    b.write("dest/R/in.txt", "old");
                }
                let over = (answer == "yes").then(|| b.all_yes(name, op));
                let target = Target::of(&b.p("dest"));
                let (dest, away, aside) = (b.p("dest"), b.p("away"), b.p("aside"));
                let swap = move || {
                    fs::rename(&dest, &aside).unwrap();
                    std::os::unix::fs::symlink(&away, &dest).unwrap();
                };
                let swapped =
                    (then != "asked").then(|| dead::during(then, &b.p("dest"), swap.clone()));
                if swapped.is_none() {
                    swap();
                }
                let put = b.put_into(&target, name, op, over.as_ref(), &go);
                if let Some(on) = swapped {
                    on.join().unwrap();
                }
                let found = |dir: &str| fs::read_dir(b.p(dir)).unwrap().count();
                assert_eq!((found("away"), found("away/R")), (1, 1), "{case}");
                assert_eq!(b.read("away/R/in.txt"), "mine", "{case}");
                assert_eq!(put.is_ok(), then == "opened", "{case}");
                if put.is_err() {
                    assert_eq!(b.read("src/a.txt") + &b.read("src/R/in.txt"), "newnew", "{case}");
                    continue;
                }
                let at = match (name, answer) {
                    ("R", _) => "aside/R/in.txt",
                    (_, "both") => "aside/a (2).txt",
                    _ => "aside/a.txt",
                };
                assert_eq!(b.read(at), "new", "{case}");
                let binned = (answer == "yes").then_some(if name == "R" { "in.txt" } else { name });
                let names =
                    b.binned().into_iter().map(|at| at.rsplit('/').next().unwrap().to_owned());
                assert!(names.eq(binned), "{case}: {:?}", b.binned());
            }
        }
    }
}

#[test]
fn what_goes_to_the_bin_for_a_replace_or_its_undo_records_the_name_its_folder_lists() {
    // A hard link stands in for the other case in which a drive that ignores it finds a file.
    let unlisted = |name: Option<&str>| crate::trash::UNLISTED.set(name.map(Into::into));
    let go = AtomicBool::new(false);
    let b = Binned::new();
    b.write("src/A.TXT", "new");
    b.write("dest/a.txt", "old");
    fs::hard_link(b.p("dest/a.txt"), b.p("dest/A.TXT")).unwrap();
    unlisted(Some("A.TXT"));
    let landing = b.put("A.TXT", DropOp::Copy, &go).unwrap();
    unlisted(None);
    assert_eq!(b.binned(), ["dest/a.txt"]);
    fs::remove_file(b.p("dest/a.txt")).unwrap();
    let mut u = b.history("A.TXT", DropOp::Copy, landing);
    u.undo_in(Some(&b.bins), false).unwrap().unwrap();
    assert_eq!(b.read("dest/a.txt"), "old");
    assert!(!b.p("dest/A.TXT").exists());

    let b = Binned::new();
    b.write("src/A.TXT", "new");
    b.write("dest/A.TXT", "old");
    let landing = b.put("A.TXT", DropOp::Copy, &go).unwrap();
    fs::hard_link(b.p("dest/A.TXT"), b.p("dest/a.txt")).unwrap();
    let mut u = b.history("A.TXT", DropOp::Copy, landing);
    unlisted(Some("A.TXT"));
    u.undo_in(Some(&b.bins), false).unwrap().unwrap();
    unlisted(None);
    // The old one waits in the bin, as the link still holds its name.
    assert_eq!(b.binned(), ["dest/A.TXT", "dest/a.txt"]);
}

#[test]
fn undo_gives_a_replaced_file_its_own_name_back_where_case_does_not_count() {
    // On a tmpfs that ignores case, where the kernel has one.
    if !reprisebus::testsession::alone_with_mounts() {
        return;
    }
    let mount = tempfile::tempdir().unwrap();
    let top = mount.path().join("top");
    let run = |program: &str, args: &[&str], path: &Path| {
        let done = std::process::Command::new(program).args(args).arg(path).status();
        done.is_ok_and(|s| s.success())
    };
    if !run("mount", &["-t", "tmpfs", "-o", "casefold", "tmpfs"], mount.path())
        || fs::create_dir(&top).is_err()
        || !run("chattr", &["+F"], &top)
    {
        eprintln!("skipped: no tmpfs here that ignores case");
        return;
    }
    each_way(|way| {
        for op in [DropOp::Copy, DropOp::Move] {
            for (name, new, old) in [("A.TXT", "A.TXT", "a.txt"), ("R", "R/in/A.TXT", "R/in/a.txt")]
            {
                let b = Binned::new_in(&top);
                b.write(&format!("src/{new}"), "new");
                b.write(&format!("dest/{old}"), "old");
                let before = b.tree();
                let landing = b.put(name, op, &AtomicBool::new(false)).unwrap();
                assert_eq!(b.read(&format!("dest/{old}")), "new", "{way} {op:?}");
                let mut u = b.history(name, op, landing);
                for turn in ["Undo", "Undo after a Redo"] {
                    u.undo_in(Some(&b.bins), false).unwrap().unwrap();
                    assert_eq!(b.tree(), before, "{way} {op:?} {name}: {turn}");
                    let Some(redone) = u.redo_in(Some(&b.bins)) else {
                        assert_eq!((name, op), ("R", DropOp::Move), "{way}: made folders again");
                        break;
                    };
                    redone.unwrap();
                    assert_eq!(b.read(&format!("dest/{old}")), "new", "{way} {op:?} {name}");
                }
            }
        }
    });
}

#[test]
fn a_put_that_ends_between_the_bin_and_its_name_loses_neither_file() {
    // Where a file system has neither swaps nor hard links.
    NO_EXCHANGE.set(true);
    NO_LINK.set(true);
    let cancel: fn(&Path, &AtomicBool) =
        |_, stop| stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let taken: fn(&Path, &AtomicBool) = |at, _| fs::write(at, "third").unwrap();
    for (op, gone) in [
        (DropOp::Copy, false),
        (DropOp::Move, false),
        // On exFAT, under a part name in place of the bin.
        (DropOp::Copy, true),
        (DropOp::Move, true),
    ] {
        let b = Binned::new();
        b.write("src/a.txt", "new");
        b.write("dest/a.txt", "old");
        let before = b.tree();
        let put = || {
            let over = b.yes("a.txt", op);
            let over = if gone { over.for_good() } else { over };
            b.put_over("a.txt", op, &over, &AtomicBool::new(false))
        };
        super::put::FS_TYPE.set(gone.then_some(0x2011_bab0));
        super::AFTER_BINNING.set(Some(cancel));
        let ended = put().unwrap_err();
        assert!(!ended.over.did() && ended.over.back.is_some() != gone, "{op:?}");
        assert_eq!(b.tree(), before, "{op:?}: a cancel, and no part left");
        assert_eq!(b.binned(), [""; 0], "{op:?}");

        super::AFTER_BINNING.set(Some(taken));
        let landing = put();
        super::AFTER_BINNING.set(None);
        for how in ["over it", "into it"].into_iter().filter(|_| gone) {
            let b = Binned::new();
            b.write("src/a.txt", "new");
            b.write("dest/a.txt", "old");
            // As if the save came right before the old file left its name.
            let own = super::own_part().into_string().unwrap();
            let second = own.replace(".part", " (2).part");
            let part = b.p("dest").join(if op == DropOp::Move { own } else { second });
            let saved = dead::during("rename", &part.clone(), move || {
                let to = if how == "over it" { part.with_file_name("tmp") } else { part.clone() };
                fs::write(&to, "saved").unwrap();
                fs::rename(to, part).unwrap();
            });
            let over = b.yes("a.txt", op).for_good();
            let landing = b.put_over("a.txt", op, &over, &AtomicBool::new(false)).unwrap();
            saved.join().unwrap();
            assert_eq!(names_in(&b.p("dest")), ["a (2).txt", "a.txt"], "{op:?} {how}");
            assert_eq!((&*b.read("dest/a.txt"), landing.over.gone), ("saved", false));
        }
        super::put::FS_TYPE.set(None);
        let landing = landing.unwrap();
        assert_eq!(landing.name, "a (2).txt", "{op:?}");
        assert_eq!(b.read("dest/a.txt"), "third", "{op:?}");
        assert_eq!(b.read("dest/a (2).txt"), "new", "{op:?}");
        assert_eq!(fs::read_dir(b.p("dest")).unwrap().count(), 2, "{op:?}: no part left");
        assert_eq!(b.binned(), if gone { &[][..] } else { &["dest/a.txt"] }, "{op:?}");
        assert_eq!((landing.over.steps.len(), landing.over.gone), (usize::from(!gone), gone));
    }
    NO_EXCHANGE.set(false);
    NO_LINK.set(false);
}

#[test]
fn a_file_the_bin_refuses_is_replaced_only_when_its_question_said_so() {
    each_way(|way| {
        for op in [DropOp::Copy, DropOp::Move] {
            let mut b = Binned::new();
            b.write("src/a.txt", "new");
            b.write("dest/a.txt", "old");
            b.bins.policy.global.remove_immediately = true;
            let before = b.tree();
            let put = b.put("a.txt", op, &AtomicBool::new(false)).unwrap_err();
            assert!(!put.over.did(), "{way} {op:?}");
            assert_eq!(
                put.error.to_string(),
                "the existing file could not go to the Recycle Bin and is still there: its drive \
                 removes files immediately when deleted",
                "{way} {op:?}"
            );
            assert_eq!(b.tree(), before, "{way} {op:?}");
        }
    });
}

#[test]
fn an_undo_that_cannot_move_the_new_file_back_keeps_the_old_ones_step_too() {
    let b = Binned::new();
    b.write("src/a.txt", "new");
    b.write("dest/a.txt", "old");
    b.write("src/b.txt", "b");
    let before = b.tree();
    let landing = b.put("a.txt", DropOp::Move, &AtomicBool::new(false)).unwrap();
    let mut u = b.history("a.txt", DropOp::Move, landing);
    fs::rename(b.p("src"), b.p("away")).unwrap();
    u.undo_in(Some(&b.bins), false).unwrap().unwrap();
    assert_eq!(b.read("dest/a.txt"), "new");
    assert_eq!(b.binned(), ["dest/a.txt"]);
    fs::rename(b.p("away"), b.p("src")).unwrap();
    u.undo_in(Some(&b.bins), false).unwrap().unwrap();
    assert_eq!(b.tree(), before);
    assert_eq!(u.label(), None);
}

/// `src/D` and `dest/D` in `b`, each holding the same 20 files, half of them in a folder inside.
fn alike_folders(b: &Binned) {
    for i in 0..10 {
        for at in ["src/D", "src/D/in", "dest/D", "dest/D/in"] {
            b.write(&format!("{at}/{i}"), at);
        }
    }
}

#[test]
fn a_folder_merge_steps_at_each_entry_it_reads() {
    // The preflight and the merge read each of the 21 entries once.
    for op in [DropOp::Copy, DropOp::Move] {
        let b = Binned::new();
        alike_folders(&b);
        let over = Replacing { seen: Seen::of(&b.p("dest/D")).unwrap(), ..Replacing::default() };
        crate::testfs::slow::set(&b.p("src/D"), std::time::Duration::ZERO);
        let m = std::sync::Arc::new(crate::progress::Meter::default());
        let put =
            crate::progress::metered(&m, || b.put_over("D", op, &over, &AtomicBool::new(false)));
        let stirs = crate::testfs::slow::clear(&b.p("src/D"));
        assert!(put.is_ok(), "{op:?}: {:?}", put.err().map(|e| e.error));
        assert!(stirs.len() >= 42, "{op:?}: {}", stirs.len());
        assert!(crate::testfs::slow::each_stirred(&stirs), "{op:?}: {stirs:?}");
    }
}

#[test]
fn a_cancel_while_a_merge_is_checked_moves_nothing() {
    let b = Binned::new();
    alike_folders(&b);
    b.write("src/D/new.txt", "new");
    let before = b.tree();
    let over = Replacing { seen: Seen::of(&b.p("dest/D")).unwrap(), ..Replacing::default() };
    crate::testfs::slow::set(&b.p("src/D"), std::time::Duration::from_millis(50));
    let m = std::sync::Arc::new(crate::progress::Meter::default());
    let put = std::thread::scope(|s| {
        s.spawn(|| {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while m.stirring().0 == 0 && std::time::Instant::now() < until {
                std::thread::yield_now();
            }
            m.cancel();
        });
        crate::progress::metered(&m, || b.put_over("D", DropOp::Move, &over, &m.cancel))
    });
    let read = crate::testfs::slow::clear(&b.p("src/D")).len();
    let Err(e) = put else {
        panic!("the put is stopped");
    };
    assert!(
        matches!(&e.error, PutError::Io(e) if e.kind() == io::ErrorKind::Interrupted),
        "{:?}",
        e.error
    );
    assert!(!e.merged && read < 22, "{read} entries read");
    assert_eq!(b.tree(), before);
}

#[test]
fn a_copy_out_of_a_folder_staged_beside_it_moves_the_bytes() {
    let t = tempfile::tempdir().unwrap();
    let dest = t.path().join("dest");
    fs::create_dir_all(dest.join("docs")).unwrap();
    for taken in ["taken.txt", "docs/taken.txt"] {
        fs::write(dest.join(taken), "old").unwrap();
    }
    let (_fd, made) = super::make_stage(&super::Target::of(&dest)).unwrap();
    let stage = super::Dest::shown(&made);
    let names = ["a.txt", "taken.txt", "pics/deep/a.png", "docs/a.txt", "docs/taken.txt"];
    let inode = |path: &Path| fs::metadata(path).unwrap().ino();
    let staged = names.map(|name| {
        let at = stage.join(name);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(&at, "new").unwrap();
        inode(&at)
    });

    let part = dest.join("part");
    let given_up = super::parts::Part::making(part.clone()).unwrap();
    super::copy_new(&stage.join("a.txt"), super::Top::Follow, &given_up).unwrap();
    assert!(part.exists());
    given_up.give_up();
    assert!(!part.exists());
    assert_eq!(inode(&stage.join("a.txt")), staged[0], "back for another try");

    for name in ["a.txt", "taken.txt", "pics", "docs"] {
        let (src, at) = (stage.join(name), dest.join(name));
        let over = Seen::of(&at).map(|seen| Replacing {
            seen,
            files: (super::merge_clashes(&src, &at, false).into_iter()).collect(),
            ..Default::default()
        });
        let none = |_: &str| None;
        put_in_with(&src, name, false, &dest, DropOp::Copy, &[], &none, over.as_ref()).unwrap();
    }
    for (name, was) in names.into_iter().zip(staged) {
        assert_eq!(fs::read_to_string(dest.join(name)).unwrap(), "new", "{name}");
        assert_eq!(inode(&dest.join(name)), was, "{name}");
    }
    made.give_up();
    let mut left: Vec<_> =
        (fs::read_dir(&dest).unwrap().flatten()).map(|e| e.file_name()).collect();
    left.sort();
    assert_eq!(left, ["a.txt", "docs", "pics", "taken.txt"]);
}

#[test]
fn a_moved_source_written_since_goes_only_with_the_number_of_its_second_name() {
    for own in [true, false] {
        let t = tempfile::tempdir().unwrap();
        let src = t.file("a.txt", "new");
        let from = fs::symlink_metadata(&src).unwrap();
        fs::write(&src, "saved since").unwrap();
        let number = if own { crate::undo::file_id(&src).unwrap() } else { (0, 0) };
        let left = super::put::remove_moved(&src, Some(Ident::of(&from)), Some(number));
        assert_eq!((left.is_empty(), src.exists()), (own, !own));
    }
}

#[test]
fn a_source_that_a_program_writes_on_still_gets_a_second_name() {
    let t = tempfile::tempdir().unwrap();
    let (src, dest) = (t.file("src/a.txt", "new"), t.file("dest/a.txt", "old"));
    let from = fs::symlink_metadata(&src).unwrap();
    fs::write(&src, "new, and more").unwrap();
    super::put::second_name(&src, &from, &dest).expect("a second name").give_up();
}

#[test]
fn exfat_replaces_a_file_for_good_that_got_a_new_number_since_the_question() {
    for op in [DropOp::Copy, DropOp::Move] {
        let b = Binned::new();
        b.write("src/a.txt", "new");
        b.write("dest/a.txt", "old");
        let seen = Seen::of(&b.p("dest/a.txt")).unwrap().renumbered();
        let over = Replacing { seen, ..Replacing::default() }.for_good();
        FS_TYPE.set(Some(0x2011_bab0));
        NO_EXCHANGE.set(true);
        NO_LINK.set(true);
        let put = b.put_over("a.txt", op, &over, &AtomicBool::new(false));
        NO_LINK.set(false);
        NO_EXCHANGE.set(false);
        FS_TYPE.set(None);
        assert!(put.is_ok(), "{op:?}");
        assert_eq!(b.read("dest/a.txt"), "new", "{op:?}");
    }
}

#[test]
fn each_broken_version_of_a_file_is_kept_once() {
    let t = tempfile::tempdir().unwrap();
    t.folder("a.toml.bad-3");
    for (text, copy) in
        [("x", "a.toml.bad"), ("x", "a.toml.bad"), ("y", "a.toml.bad-2"), ("z", "a.toml.bad-4")]
    {
        let path = t.file("a.toml", text);
        assert_eq!(keep_bad(&path).unwrap(), t.path().join(copy));
    }
    assert_eq!(fs::read_to_string(t.path().join("a.toml.bad")).unwrap(), "x");
    let long = t.file("a".repeat(252), "x");
    assert!(keep_bad(&long).is_err(), "no copy's name is taken");
}
