//! What the programs do with a file copied out of a compressed folder. Its own binary, in a test
//! session of its own, so its cache and data folders start empty and go with the session.

use reprisebus::testsession::TestDir as _;
use reprisefs::{archive, archivecopy, recent};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

reprisebus::test_session!();

/// A folder the test session points `var` at.
fn session(var: &str) -> PathBuf {
    std::env::var_os(var).expect("set by the test session").into()
}

fn home() -> PathBuf {
    session("HOME")
}

/// A read-only copy named `name` in a fresh scratch folder, as Explorer leaves one.
fn copy(name: &str, bytes: &[u8]) -> PathBuf {
    copy_in(archive::Store::Cache, name, bytes)
}

fn copy_in(store: archive::Store, name: &str, bytes: &[u8]) -> PathBuf {
    let copy = archive::scratch(&store).expect("a scratch folder").file(name, bytes);
    std::fs::set_permissions(&copy, std::fs::Permissions::from_mode(0o400)).expect("chmod");
    copy
}

fn plain(name: &str, bytes: &[u8]) -> PathBuf {
    let dir = home().join("docs");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let path = dir.join(name);
    std::fs::write(&path, bytes).expect("write");
    path
}

#[test]
fn a_copy_out_of_a_compressed_folder_is_not_recorded() {
    let (copy, own) = (copy("notes.txt", b"inside"), plain("notes.txt", b"mine"));
    let xbel = home().join("recently-used.xbel");
    recent::record_at(&xbel, &[(&copy, None, None), (&own, None, None)]).expect("record");
    let got = recent::RecentFiles::at(Some(xbel)).current(10);
    assert_eq!(got, vec![own]);
}

#[test]
fn a_background_from_a_compressed_folder_is_kept_in_the_data_dir() {
    let kept_dir = session("XDG_DATA_HOME").join("reprise/backgrounds");
    let first = archivecopy::lasting_background(&copy("dunes.png", b"one")).expect("kept");
    assert_eq!(first, kept_dir.join("dunes.png"));
    let again = archivecopy::lasting_background(&copy("dunes.png", b"one")).expect("kept again");
    assert_eq!(again, first);
    let other = archivecopy::lasting_background(&copy("dunes.png", b"two")).expect("another");
    assert_eq!(other, kept_dir.join("dunes (2).png"));
    assert_eq!(std::fs::read(&first).expect("read"), b"one");
    assert_eq!(std::fs::read(&other).expect("read"), b"two");
    let mut names: Vec<_> = (std::fs::read_dir(&kept_dir).expect("list").flatten())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains("dunes"))
        .collect();
    names.sort();
    assert_eq!(names, ["dunes (2).png", "dunes.png"], "no temp file is left");
    let links = std::fs::metadata(&first).map(|m| std::os::unix::fs::MetadataExt::nlink(&m));
    assert_eq!(links.ok(), Some(1));
    let own = plain("dunes.png", b"mine");
    assert_eq!(archivecopy::lasting_background(&own).expect("own"), own);
    let around = session("XDG_CACHE_HOME").join("reprise/archives/../../docs/dunes.png");
    assert_eq!(archivecopy::lasting_background(&around).expect("own"), around);
}

#[test]
fn a_background_from_an_archive_on_an_encrypted_drive_is_refused_and_leaves_no_copy() {
    let locked = copy_in(archive::Store::Memory(None), "vault.png", b"secret");
    let refused = archivecopy::lasting_background(&locked).expect_err("refused");
    assert_eq!(
        refused.to_string(),
        "Copy the picture out of its compressed folder first, as that folder is on an encrypted \
         drive."
    );
    assert!(!session("XDG_DATA_HOME").join("reprise/backgrounds/vault.png").exists());
}

#[test]
fn a_kept_background_never_writes_through_a_link_in_its_place() {
    let kept_dir = session("XDG_DATA_HOME").join("reprise/backgrounds");
    std::fs::create_dir_all(&kept_dir).expect("mkdir");
    let own = plain("sun.png", b"mine");
    std::os::unix::fs::symlink(&own, kept_dir.join("sun.png")).expect("symlink");
    std::fs::hard_link(&own, kept_dir.join("sun (2).png")).expect("hard link");
    let kept = archivecopy::lasting_background(&copy("sun.png", b"mine")).expect("kept");
    assert_eq!(kept, kept_dir.join("sun (3).png"));
    let kept = archivecopy::lasting_background(&copy("sun.png", b"new")).expect("kept");
    assert_eq!(kept, kept_dir.join("sun (4).png"));
    assert_eq!(std::fs::read(&own).expect("read"), b"mine");
}
#[test]
fn a_copy_names_the_compressed_folder_it_came_from() {
    let copy = copy("report.txt", b"inside");
    let zip = Path::new("/home/user/Downloads/test.zip");
    archivecopy::set_origin(&copy, zip, Path::new("2026/report.txt"))
        .expect("mark the scratch folder");
    assert_eq!(archivecopy::origin(&copy).as_deref(), Some(zip));
    assert_eq!(
        archivecopy::origin_entry(&copy),
        Some((zip.to_path_buf(), "2026/report.txt".into()))
    );
    archivecopy::set_origin(&copy, zip, Path::new("other.txt")).expect("mark again");
    assert_eq!(archivecopy::origin(&copy).as_deref(), Some(zip));
    assert_eq!(archivecopy::origin_entry(&copy), None, "an entry of another name");
    let own = plain("report.txt", b"mine");
    assert_eq!(archivecopy::origin(&own), None);
    assert_eq!(archivecopy::origin_entry(&own), None);
}

#[test]
fn a_copy_out_of_a_copied_compressed_folder_names_both_that_one_and_the_outer() {
    let (middle, inner) = (copy("middle.zip", b"zip"), copy("a.txt", b"inside"));
    let zip = Path::new("/home/user/outer.zip");
    archivecopy::set_origin(&middle, zip, Path::new("docs/middle.zip"))
        .expect("mark the scratch folder");
    archivecopy::set_origin(&inner, &middle, Path::new("sub/a.txt")).expect("mark");
    assert_eq!(archivecopy::holder(&middle), Some((zip.to_path_buf(), "docs/middle.zip".into())));
    assert_eq!(archivecopy::holder(&inner), Some((middle, "sub/a.txt".into())));
    assert_eq!(archivecopy::origin(&inner).as_deref(), Some(zip));
    assert_eq!(archivecopy::dialog_folder(&inner).as_deref(), Some(Path::new("/home/user")));
    assert_eq!(
        archivecopy::origin_entry(&inner),
        None,
        "a save never writes into the outer zip under the inner path"
    );
}

#[test]
fn a_copy_out_of_a_password_protected_zip_is_locked_not_updatable() {
    let dir = home().join("zips");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(dir.join("notes.txt"), "inside").expect("write");
    let zip = |name: &str, lock: &[&str]| {
        let made = std::process::Command::new("bsdtar")
            .current_dir(&dir)
            .args(lock)
            .args(["--format", "zip", "-cf", name, "notes.txt"])
            .status()
            .expect("bsdtar");
        assert!(made.success());
        dir.join(name)
    };
    let open = zip("open.zip", &[]);
    let lock = ["--options", "zip:encryption=zipcrypt", "--passphrase", "pw"];
    let locked = zip("locked.zip", &lock);
    for (from, updatable) in [(&open, true), (&locked, false)] {
        let copy = copy("notes.txt", b"the copy");
        archivecopy::set_origin(&copy, from, Path::new("notes.txt"))
            .expect("mark the scratch folder");
        let want = match updatable {
            true => archivecopy::ZipOrigin::Updatable(archivecopy::ZipEntry {
                zip: from.clone(),
                inner: "notes.txt".into(),
                seen: Some(archivecopy::Sum::of(b"the copy")),
            }),
            false => archivecopy::ZipOrigin::Locked(from.clone()),
        };
        assert_eq!(archivecopy::zip_origin(&copy), Some(want), "{from:?}");
    }
}

/// Marks `copy`'s folder as come from `archive` without [`archivecopy::set_origin`]'s checks.
fn mark_raw(copy: &Path, archive: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let dir = std::ffi::CString::new(copy.parent().expect("a folder").as_os_str().as_bytes())
        .expect("no NUL");
    let value = archive.as_os_str().as_bytes();
    // SAFETY: `dir` and the name are NUL-terminated, and `value` is valid for its length.
    let set = unsafe {
        libc::setxattr(
            dir.as_ptr(),
            c"user.reprise.archive".as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
        )
    };
    assert_eq!(set, 0, "{}", std::io::Error::last_os_error());
}

#[test]
fn no_dialog_starts_in_a_scratch_folder() {
    let inner = copy("unknown.zip", b"PK");
    let notes = copy("notes.txt", b"inside");
    archivecopy::set_origin(&notes, &inner, Path::new("notes.txt")).expect("nothing to note");
    assert_eq!(archivecopy::origin(&notes), None);
    assert_eq!(archivecopy::dialog_folder(&notes), None);
    let marked = copy("marked.txt", b"inside");
    mark_raw(&marked, &inner);
    assert_eq!(archivecopy::dialog_folder(&marked), None);
}
