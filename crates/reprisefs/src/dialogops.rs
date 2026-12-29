//! What an Open or Save As dialog does to the folder it shows besides listing it. Each call blocks
//! for as long as the file system does, so a host runs it off its loop.

use crate::apps::MimeDb;
use crate::netshare::{Address, shown_path};
use crate::{bincap, hidden, names, places, trash};
use reprisekit::tr;
use std::collections::{BTreeSet, HashMap};
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

/// Numbered past `taken` and past a name on disk it missed (a file the filter hides).
pub fn new_folder(dir: &Path, base: &str, taken: &[String]) -> io::Result<String> {
    let mut taken = taken.to_vec();
    loop {
        let name = names::unique_name(base, &taken);
        match std::fs::create_dir(dir.join(&name)) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && taken.len() < 10_000 => {
                taken.push(name);
            }
            made => return made.map(|()| name),
        }
    }
}

/// How [`rename`] ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Renamed {
    To(String),
    /// Not renamed yet: the question to ask first, as the name changes the file's type
    /// ([`names::Ending::Changes`]).
    Asks(String),
}

/// A name on disk that `taken`, the names listed, misses is refused too, never overwritten. `sure`
/// once the person said yes to [`Renamed::Asks`]. Err is worded for the user.
pub fn rename(
    from: &Path,
    old: &str,
    typed: &str,
    taken: &[String],
    globs: &MimeDb,
    sure: bool,
) -> Result<Renamed, String> {
    let (typed, loses) = match names::ending(old, typed, globs) {
        _ if from.is_dir() => (typed.to_string(), None),
        names::Ending::Stays => (typed.to_string(), None),
        names::Ending::PutOn(name) => (name, None),
        names::Ending::Changes(ending) => (typed.to_string(), Some(ending)),
    };
    match (names::verdict(old, &typed, taken), loses) {
        (names::Verdict::Cancel, _) => Ok(Renamed::To(old.to_string())),
        (names::Verdict::Refuse(why), _) => Err(why),
        (names::Verdict::Rename(name), Some(ending)) if !sure => {
            Ok(Renamed::Asks(names::new_ending_text(&name, &ending)))
        }
        (names::Verdict::Rename(name), _) => {
            let done = hidden::rename(from, &from.with_file_name(&name));
            done.map(|()| Renamed::To(name)).map_err(|e| names::failed_text(old, &e))
        }
    }
}

/// [`delete_mode`], or Err for the first of `paths` that no Delete takes, so nothing is asked about
/// it: a mounted drive's root or a btrfs subvolume.
pub fn deletable(
    paths: &[PathBuf],
    shift: bool,
) -> Result<bincap::DeleteMode, (PathBuf, io::Error)> {
    let (bins, mut cut_off) = (trash::Bins::system(), BTreeSet::new());
    let looked = (paths.iter().take_while(|_| crate::progress::go_on()))
        .map(|p| {
            crate::ops::refuse_mount_point(p).map_err(|e| (p.clone(), e))?;
            Ok(look_at(bins.as_ref(), p, &mut cut_off))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(mode_of(bins.as_ref(), &looked, cut_off, shift))
}

/// Stats each item and its mount and lists the folders on a drive without a journal, so a host runs
/// it off its loop.
pub fn delete_mode(paths: &[PathBuf], shift: bool) -> bincap::DeleteMode {
    mode_in(trash::Bins::system().as_ref(), paths, shift)
}

fn mode_in(bins: Option<&trash::Bins>, paths: &[PathBuf], shift: bool) -> bincap::DeleteMode {
    let mut cut_off = BTreeSet::new();
    let looked: Vec<_> = paths.iter().map(|p| look_at(bins, p, &mut cut_off)).collect();
    mode_of(bins, &looked, cut_off, shift)
}

type Looked = (bincap::Fate, Option<crate::ops::Marked>);

/// `cut_off` takes in the drive of a `path` that is one of [`crate::ops::drives_cut_off`].
fn look_at(bins: Option<&trash::Bins>, path: &Path, cut_off: &mut BTreeSet<String>) -> Looked {
    cut_off.append(&mut crate::ops::drives_cut_off(&[path.to_path_buf()]));
    let fate = bins.map_or(bincap::Fate::NoBin, |b| b.fate(path));
    (fate, crate::ops::Marked::at(path))
}

/// `items` and `cut_off` are from [`look_at`].
fn mode_of(
    bins: Option<&trash::Bins>,
    items: &[Looked],
    cut_off: BTreeSet<String>,
    shift: bool,
) -> bincap::DeleteMode {
    let confirm = bins.map_or(bincap::Policy::default().confirm, |b| b.policy.confirm);
    let mut mode = bincap::delete_mode(confirm, items, shift);
    mode.unread = bins.and_then(|b| b.untold(items));
    mode.cut_off = cut_off;
    mode.ask |= !mode.cut_off.is_empty();
    mode
}

/// Measures what `plans` sends to a bin against that bin's cap. It walks folders, so a host runs it
/// off its loop.
pub fn measure(paths: Vec<PathBuf>, plans: Vec<bincap::Plan>) -> bincap::TooBig {
    measure_in(trash::Bins::system().as_ref(), paths, plans)
}

pub fn measure_in(
    bins: Option<&trash::Bins>,
    paths: Vec<PathBuf>,
    mut plans: Vec<bincap::Plan>,
) -> bincap::TooBig {
    for (path, plan) in paths.iter().zip(&mut plans) {
        if let bincap::Plan::Trash(known) = plan {
            *known = bins.and_then(|b| b.measure(path));
        }
    }
    bincap::TooBig::new(paths, plans)
}

/// Stops at the first failure, which it returns.
pub fn delete(plan: Vec<(PathBuf, bincap::Plan)>) -> Result<(), (PathBuf, io::Error)> {
    let mut trashing = trash::Trashing::begin();
    for (path, how) in plan {
        if let Err(e) = crate::ops::delete(&path, how, &mut trashing) {
            return Err((path, e));
        }
    }
    Ok(())
}

pub fn delete_failed_text(path: &Path, e: &io::Error) -> String {
    delete_failed(&bincap::label(path), &reprisekit::ioerr::why(e))
}

pub fn delete_failed(name: &str, why: &str) -> String {
    tr!("delete-failed", name = name, why = crate::ops::unstopped(why))
}

/// Where `name`, typed into File name, points from `base`, the folder shown: `~` is `home`, and a
/// listed name or a search result's path goes through `aliases` ([`alias`]). Lexical, so `..`
/// climbs. Err, with the text to show, for a relative name with no folder shown, or one My Recent
/// Documents does not list.
pub fn typed_path(
    base: Option<&Path>,
    name: &str,
    home: Option<&Path>,
    aliases: &HashMap<String, OsString>,
) -> Result<PathBuf, String> {
    let raw = match (name, home) {
        ("~", Some(h)) => h.to_path_buf(),
        (n, Some(h)) if n.starts_with("~/") => h.join(&n[2..]),
        (n, _) if n.starts_with('/') => aliases.get(n).map_or_else(|| n.into(), PathBuf::from),
        (n, _) => return named_path(base, n, aliases),
    };
    Ok(crate::ops::lexical(&raw))
}

/// [`typed_path`] of a relative name nobody typed: a `~` in it is the name's own.
pub fn named_path(
    base: Option<&Path>,
    name: &str,
    aliases: &HashMap<String, OsString>,
) -> Result<PathBuf, String> {
    let base = base.ok_or_else(|| tr!("folder-gone"))?;
    let raw = match aliases.get(name) {
        Some(raw) => base.join(raw),
        None if places::is_recent(base) => {
            return Err(tr!("not-in-recent", name = name, place = places::recent_label()));
        }
        None => base.join(name),
    };
    Ok(crate::ops::lexical(&raw))
}

/// What [`typed_path`] reads the name of an entry at `path`, listed in `dir`, as: the full path
/// of one that lives elsewhere (Recent Items), the raw name of one whose name is not
/// UTF-8 or reads as a server's address (`\\nas\x`); none for any other, typed as shown.
pub fn alias(dir: &Path, path: &Path) -> Option<OsString> {
    if path.parent() != Some(dir) {
        return Some(path.as_os_str().to_os_string());
    }
    let raw = path.file_name()?;
    let plain = raw.to_str().is_some_and(|name| Address::parse(name).is_none());
    (!plain).then(|| raw.to_os_string())
}

pub fn no_folder_text(dir: &Path) -> String {
    tr!("folder-missing", path = shown_path(dir))
}

pub fn not_connected_text(address: &Address) -> String {
    tr!("server-not-connected", address = address.uri())
}

/// None when each of `path`'s names fits in 255 bytes.
pub fn too_long_text(path: &Path) -> Option<String> {
    use std::os::unix::ffi::OsStrExt;
    let long = (path.components()).any(|c| c.as_os_str().as_bytes().len() > names::NAME_MAX);
    long.then(|| tr!("file-name-too-long"))
}

pub fn not_found_text(path: &Path) -> String {
    tr!("file-not-found", path = shown_path(path))
}

pub fn unreadable_text(path: &Path, e: &io::Error) -> String {
    tr!("folder-unreadable", path = shown_path(path), why = reprisekit::ioerr::why(e).as_str())
}

pub fn no_new_folder_text(e: &io::Error) -> String {
    tr!("new-folder-failed", why = reprisekit::ioerr::why(e))
}

/// Why a folder dialog does not take `path`; `there` when something is at it.
pub fn not_a_folder_text(path: &Path, there: bool) -> String {
    match there {
        true => tr!("not-a-folder", path = shown_path(path)),
        false => not_found_text(path),
    }
}

/// The question before a save over the file at `path`.
pub fn taken_text(path: &Path) -> String {
    reprisekit::kit_tr!("already-exists", path = shown_path(path))
}

pub fn not_responding_text(path: &Path) -> String {
    tr!("path-not-responding", path = shown_path(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testsession::TestDir as _;
    use std::os::unix::ffi::OsStrExt;

    #[test]
    fn an_error_box_says_why_without_the_errno() {
        let e = io::Error::from_raw_os_error(libc::EACCES);
        let path = Path::new("/srv/pics");
        for text in [delete_failed_text(path, &e), unreadable_text(path, &e)] {
            assert!(text.contains("Access is denied"), "{text}");
            assert!(!text.contains("os error"), "{text}");
        }
    }

    #[test]
    fn a_typed_name_resolves_from_home_the_root_an_alias_or_the_folder() {
        let (home, base) = (Path::new("/home/u"), Path::new("/home/u/Documents"));
        let raw = std::ffi::OsStr::from_bytes(b"caf\xe9.txt").to_os_string();
        let found = Path::new("/srv").join(&raw);
        let aliases = HashMap::from([
            ("caf\u{FFFD}.txt".to_string(), raw.clone()),
            ("/srv/caf\u{FFFD}.txt".to_string(), found.clone().into()),
        ]);
        let f = |n: &str| typed_path(Some(base), n, Some(home), &aliases);
        assert_eq!(f("~"), Ok("/home/u".into()));
        assert_eq!(f("~/bin/tool"), Ok("/home/u/bin/tool".into()));
        assert_eq!(f("/usr/bin/"), Ok("/usr/bin".into()));
        assert_eq!(f("a.txt"), Ok("/home/u/Documents/a.txt".into()));
        assert_eq!(f("../Music"), Ok("/home/u/Music".into()));
        assert_eq!(f("caf\u{FFFD}.txt"), Ok(base.join(&raw)));
        assert_eq!(f("/srv/caf\u{FFFD}.txt"), Ok(found));
        assert_eq!(typed_path(None, "~/x", Some(home), &aliases), Ok("/home/u/x".into()));
        assert_eq!(typed_path(None, "x", Some(home), &aliases), Err(tr!("folder-gone")));
    }

    #[test]
    fn my_recent_documents_resolves_only_the_names_it_lists() {
        let recent = Path::new(places::RECENT);
        let aliases = HashMap::from([("a.txt".to_string(), "/srv/a.txt".into())]);
        let f = |n: &str| typed_path(Some(recent), n, None, &aliases);
        assert_eq!(f("a.txt"), Ok("/srv/a.txt".into()));
        assert_eq!(f("/srv/b.txt"), Ok("/srv/b.txt".into()));
        assert_eq!(
            f("b.txt"),
            Err("b.txt is not in Recent Items. Type the full path to save or open it elsewhere."
                .into())
        );
    }

    #[test]
    fn an_alias_is_a_link_target_or_a_raw_name() {
        let dir = Path::new("/d");
        assert_eq!(alias(dir, Path::new("/d/a.txt")), None);
        assert_eq!(alias(dir, Path::new("/srv/a.txt")), Some("/srv/a.txt".into()));
        let raw = std::ffi::OsStr::from_bytes(b"caf\xe9");
        assert_eq!(alias(dir, &dir.join(raw)), Some(raw.to_os_string()));
        let address = String::from(r"\\nas\x.txt");
        assert_eq!(alias(dir, &dir.join(&address)), Some(address.into()));
    }

    #[test]
    fn a_new_folder_takes_the_first_name_free_on_disk() {
        let t = tempfile::tempdir().unwrap();
        t.file("New Folder", "");
        let name = new_folder(t.path(), "New Folder", &[]).unwrap();
        assert_eq!(name, "New Folder (2)");
        assert!(t.path().join("New Folder (2)").is_dir());
    }

    #[test]
    fn a_rename_onto_a_name_on_disk_is_refused_and_overwrites_nothing() {
        let t = tempfile::tempdir().unwrap();
        t.file("a.txt", "a");
        t.file("b.txt", "b");
        let from = t.path().join("a.txt");
        let globs = MimeDb::parse(["50:text/plain:*.txt\n"]);
        let rename = |typed: &str| rename(&from, "a.txt", typed, &[], &globs, false);
        assert!(rename("b.txt").is_err());
        assert_eq!(std::fs::read(t.path().join("b.txt")).unwrap(), b"b");
        assert!(rename("/x").is_err());
        assert_eq!(rename(" c "), Ok(Renamed::To("c.txt".into())));
        assert!(t.path().join("c.txt").is_file());
    }

    #[test]
    fn shift_delete_erases_after_asking_and_delete_erases_what_has_no_bin() {
        let t = tempfile::tempdir().unwrap();
        let home = t.folder("home");
        let home = home.canonicalize().unwrap();
        home.file("a.txt", "");
        let bins = trash::Bins::new(home.join(".trash"), vec![home.clone()]);
        let item = vec![home.join("a.txt")];
        let steps = crate::progress::Steps::default();
        steps.over(|| deletable(&item, true)).unwrap();
        assert_eq!(steps.taken(), 1, "one look at each item, which is a step");
        crate::ops::FS_ASKED.set(0);
        assert!(crate::ops::drives_cut_off(&item).is_empty());
        assert_eq!(crate::ops::FS_ASKED.get(), 0, "a server is asked nothing about a plain file");
        let shift = mode_in(Some(&bins), &item, true);
        assert!(shift.erases_all() && shift.ask, "{shift:?}");
        let plain = mode_in(Some(&bins), &item, false);
        assert!(!plain.erases(), "{plain:?}");
        let none = mode_in(None, &item, false);
        assert!(none.erases_all() && none.ask, "{none:?}");
        assert_eq!(none.no_bin, bincap::BinLack::All);
    }

    #[test]
    fn a_delete_under_settings_that_cannot_be_read_asks_and_says_why_once() {
        let t = tempfile::tempdir().unwrap();
        let _bin = trash::TempBin::at(t.path());
        let config = t.path().join("config.toml");
        let item = t.file("a.txt", "");
        let mode = |path: &Path| delete_mode(&[path.to_path_buf()], false);
        let harsh = "[recycle_bin]\nconfirm = false\nremove_immediately = true\n";
        std::fs::write(&config, harsh).unwrap();
        assert!(mode(&item).erases());
        std::fs::write(&config, "[recycle_bin]\nremove_immediately = tru\n").unwrap();

        let in_bin = mode(&t.path().join("Trash/files/b.txt"));
        assert_eq!(in_bin.unread, None, "erased whatever the settings say");
        let first = mode(&item);
        assert!(first.ask && !first.erases(), "{first:?}");
        let text = first.lead("Sure?".into());
        assert!(text.contains("line 2 is not valid"), "{text}");
        assert!(text.ends_with(" Sure?"), "{text}");
        let again = mode(&item);
        assert!(again.ask && !again.erases(), "{again:?}");
        assert_eq!(again.lead("Sure?".into()), "Sure?");
    }

    #[test]
    fn a_half_item_on_a_fat_drive_is_erased_only_after_a_question_that_warned() {
        let part = crate::ops::own_part().into_string().unwrap();
        let binned = part.replace(".part", ".2.part");
        let zip = ".box.zip.0123456789abcdef.compress";
        for name in [&*part, &*binned, zip, ".box.extracting", ".a.png.0123456789abcdef.tmp"] {
            let t = tempfile::tempdir().unwrap();
            let mut bins = trash::Bins::new(t.path().join("Trash"), vec![t.path().into()]);
            bins.policy.confirm = false;
            let old = |item: &str| {
                t.file(format!("{item}/deep/{name}"), "half");
                let put = trash::trash_in(&bins.home, &t.path().join(item)).unwrap();
                let old = "[Trash Info]\nPath=/x\nDeletionDate=2020-01-01T00:00:00\n";
                std::fs::write(&put.info, old).unwrap();
                trash::trashed(&put.files).unwrap()
            };
            let (first, held, plain) = (old("first"), old("held"), old("plain"));
            std::fs::remove_dir_all(plain.files.join("deep")).unwrap();
            let half = t.file(format!("docs/deep/{name}"), "half");
            let docs = t.path().join("docs");
            crate::ops::FS_TYPE.set(Some(libc::MSDOS_SUPER_MAGIC as u64));

            assert!(crate::ops::erase(&docs).is_err());
            trash::CROSS_MOUNTS.set(true);
            for (from, to) in [(&half, "alone"), (&docs, "all")] {
                trash::move_to_free(from, &t.path().join(to)).unwrap_err();
                assert!(half.exists(), "{name} moved to {to}");
            }
            trash::CROSS_MOUNTS.set(false);
            let (new, seen) = (t.file("new", ""), crate::replace::Seen::of(&half).unwrap());
            let stop = std::sync::atomic::AtomicBool::new(false);
            let put = crate::ops::put_restored(&new, (&half, &half), seen, &stop);
            assert!(put.landed.is_err() && std::fs::read_to_string(&half).unwrap() == "half");
            trash::erase_held(&held);
            let bin = crate::bindir::BinDir::open(&bins.home).unwrap();
            let seen = bincap::stamp(&bins.home);
            bincap::make_room((&bins.home, &bin), seen, 0, "".as_ref(), |room| room.take());
            assert_eq!(crate::binage::purge_in(&bins.home, 1, 1_800_000_000), 1);
            let binned = [&first, &held].map(|put| put.files.join("deep").join(name));
            assert!(!plain.files.exists() && binned.iter().all(|half| half.exists()), "{name}");

            for path in [&half, &docs, &first.files] {
                let mode = mode_in(Some(&bins), std::slice::from_ref(path), false);
                assert!(mode.ask && mode.risks(), "{mode:?}");
                assert!(mode.lead("Sure?".into()).ends_with("with a disk program. Sure?"));
            }
            bins.policy.global.max_percent = 1;
            let cap = bins.policy.global.cap(bincap::drive_size(&bins.home));
            std::fs::File::create(docs.join("big")).unwrap().set_len(cap + 1).unwrap();
            let asker =
                measure_in(Some(&bins), vec![docs.clone()], vec![bincap::Plan::Trash(None)]);
            assert!(matches!(asker.step(), bincap::TooBigStep::Ask(..)));
            assert!(asker.text(&docs).contains("with a disk program. 'docs' is too big"));
            trash::erase_with_record(&docs, crate::ops::Marked::at(&docs), None).unwrap();
            let counted = bins.counted();
            assert!(counted.lead("Sure?".into(), true).ends_with("with a disk program. Sure?"));
            assert_eq!(counted.erase().unwrap(), 2);
            crate::ops::FS_TYPE.set(None);
            assert!(!docs.exists());
        }
    }

    #[test]
    fn an_erase_removes_a_folder_with_its_contents_and_only_a_link_itself() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("Reports");
        dir.file("2026/q1.txt", "q1");
        let kept = t.folder("kept");
        kept.file("b.txt", "b");
        let link = t.path().join("link");
        std::os::unix::fs::symlink(&kept, &link).unwrap();
        let erase = |p: &Path| (p.to_path_buf(), bincap::Plan::Erase(crate::ops::Marked::at(p)));
        assert!(delete(vec![erase(&dir), erase(&link)]).is_ok());
        assert!(!dir.exists());
        assert!(std::fs::symlink_metadata(&link).is_err());
        assert!(kept.join("b.txt").is_file());
    }

    #[test]
    fn an_erase_takes_the_item_its_question_was_about_and_no_other_of_its_name() {
        type Meanwhile = fn(&Path);
        let cases: [(&str, Meanwhile, bool); 5] = [
            ("nothing happened", |_| (), true),
            ("it is still written to", |p| std::fs::write(p, "longer").unwrap(), true),
            (
                "a save over it",
                |p| std::fs::rename(p.parent().unwrap().file("new", "newer"), p).unwrap(),
                false,
            ),
            (
                "a folder of its name",
                |p| {
                    std::fs::remove_file(p).unwrap();
                    p.file("inside", "newer");
                },
                false,
            ),
            ("nothing was there before", |p| std::fs::write(p, "newer").unwrap(), false),
        ];
        for (case, meanwhile, goes) in cases {
            for shift in [true, false] {
                let t = tempfile::tempdir().unwrap();
                let home = t.path().canonicalize().unwrap();
                let path = home.join("draft.txt");
                if case != "nothing was there before" {
                    home.file("draft.txt", "old");
                } else if !shift {
                    continue;
                }
                let mut bins = trash::Bins::new(home.join(".trash"), vec![home.clone()]);
                bins.policy.global.max_percent = 0;
                let mode = mode_in(Some(&bins), std::slice::from_ref(&path), shift);
                assert_eq!(mode.erases(), shift);
                let mut asker = measure_in(Some(&bins), vec![path.clone()], mode.plans);
                assert_eq!(matches!(asker.step(), bincap::TooBigStep::Ask(..)), !shift, "{case}");
                asker.answer(bincap::Answer::Yes);
                let bincap::TooBigStep::Done(plan) = asker.step() else { panic!("{case}") };
                meanwhile(&path);
                let done = delete(plan);
                assert_eq!((done.is_ok(), path.exists()), (goes, !goes), "{case}, {shift}");
            }
        }
    }

    #[test]
    fn a_failed_erase_stops_the_rest_and_says_which_item() {
        let t = tempfile::tempdir().unwrap();
        let gone = t.path().join("gone.txt");
        let after = t.file("after.txt", "");
        let erase = |p: &Path| (p.to_path_buf(), bincap::Plan::Erase(crate::ops::Marked::at(p)));
        let plan = vec![erase(&gone), erase(&after)];
        let (path, e) = delete(plan).unwrap_err();
        assert_eq!(path, gone);
        assert!(after.is_file());
        assert!(delete_failed_text(&path, &e).starts_with("Cannot delete 'gone.txt': "));
    }
}
