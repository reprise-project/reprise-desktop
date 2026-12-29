//! Compressing items into a zip with `bsdtar`. The zip is written under a temp name beside it and
//! renamed once whole, so a cancelled or failed run leaves no half zip, unless its drive was
//! unplugged, and the next run removes the one that a killed run left ([`clear_left`]).

use crate::archive::{Scratch, Store, excluding};
use crate::extract::{self, ArchiveEvent, ArchiveJob, Failure};
use crate::ops::{self, LeftOut, Why};
use crate::progress::{Cause, Decision, Meter, Phase, Totals};
use crate::undo::Label;
use crate::zipwrite::leaving_out;
use reprisekit::controls::msgbox::Message;
use reprisekit::tr;
use std::collections::{HashSet, VecDeque};
use std::ffi::{OsStr, OsString};
use std::fs::Metadata;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// The end of the temp name a zip is written under. No other job's, as [`clear_left`] deletes by it.
pub(crate) const TEMP_SUFFIX: &str = "compress";
/// How long nothing wrote to a temp file that [`clear_left`] deletes.
const LEFT_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

/// The box naming what a compression left out, as its title and text.
pub fn left_out(left: &LeftOut) -> (String, Message) {
    let text =
        left.listed("", |_, count, items| tr!("left-out-compress", count = count, items = items));
    (tr!("left-out-compress-title"), text)
}

/// The caption of a compress error box.
pub fn failure_title() -> String {
    tr!("compress-failed-title")
}

/// Items of one folder going into the zip `zip`, numbered past a name taken by the time it lands.
#[derive(Clone, Debug)]
pub struct Compress {
    pub paths: Vec<PathBuf>,
    pub zip: PathBuf,
}

/// The zip's name for `paths`, items of one folder: one item's name (a file's less its
/// extension), or for several the folder's or share's name.
pub fn zip_name(paths: &[PathBuf], one_folder: bool) -> OsString {
    let share = paths.first().and_then(|p| crate::netshare::name_at(p.parent()?));
    let share = share.map(|name| name.replace('/', "-"));
    let base = match (paths, &share) {
        ([p], _) if one_folder => p.file_name(),
        ([p], _) => p.file_stem(),
        (_, Some(name)) => Some(OsStr::new(name)),
        _ => paths.first().and_then(|p| p.parent()?.file_name()),
    };
    let mut name = base.filter(|n| !n.is_empty()).unwrap_or(OsStr::new("Archive")).to_os_string();
    name.push(".zip");
    name
}

/// Compress to's and Send To's job for `paths`: the [`zip_name`] beside them, numbered past a
/// name `taken` refuses. None for an empty selection, the root, or items of several folders,
/// which one zip beside them cannot hold by their names.
pub fn target(
    paths: &[PathBuf],
    one_folder: bool,
    taken: impl Fn(&OsStr) -> bool,
) -> Option<Compress> {
    let dir = paths.first()?.parent()?;
    if paths.iter().any(|p| p.parent() != Some(dir)) {
        return None;
    }
    let name = crate::names::first_free(&zip_name(paths, one_folder), taken);
    Some(Compress { zip: dir.join(name), paths: paths.to_vec() })
}

/// Whether `paths` is one folder as a listing reads it ([`Item::is_folder`]): a symlink to a
/// folder is none, and the zip holds the link.
///
/// [`Item::is_folder`]: crate::listing::Item::is_folder
pub fn one_folder(paths: &[PathBuf]) -> bool {
    matches!(paths, [p] if std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()))
}

/// bsdtar writing `paths`, items of one folder, as a zip into `to`, one `a name` line on stderr
/// per entry. The format is named because `to` is a temp name without the `.zip` suffix. The `-s`
/// takes off the `./` [`ops::members`] puts before a name; `S` leaves link targets as they are.
pub fn compress_argv(paths: &[PathBuf], to: &Path) -> Vec<OsString> {
    let (dir, names) = ops::members(paths);
    let mut argv: Vec<OsString> =
        ["bsdtar", "-c", "-v", "--format", "zip", "-s", ",^\\./,,S", "-f"]
            .map(OsString::from)
            .into();
    argv.extend([to.into(), "-C".into(), dir.into(), "--".into()]);
    argv.extend(names);
    argv
}

impl ArchiveJob {
    /// Counts the entries and bytes under `c`'s items, then zips them on a thread: one
    /// [`ArchiveEvent::Landed`] with the zip, or [`ArchiveEvent::Failed`]. An item that can't be read
    /// asks first ([`ArchiveEvent::Unread`]): Skip leaves it out ([`ArchiveEvent::Left`]) and Cancel
    /// ends the job. A FIFO, socket or device, which a zip can't hold, is left out unasked. A
    /// cancelled job, and one that left everything out, sends neither.
    pub fn compress(c: Compress, wake: impl Fn() + Send + 'static) -> ArchiveJob {
        let meter = Arc::new(Meter::default());
        meter.ask_on_failure();
        ArchiveJob::on_thread("reprisefs-compress", meter, wake, move |m, send| {
            run(&c, m, None, send)
        })
    }
}

/// The job's body; `path` replaces the `PATH` bsdtar is looked up in.
fn run(c: &Compress, m: &Meter, path: Option<&OsStr>, send: &dyn Fn(ArchiveEvent) -> bool) {
    let folder = c.zip.parent().unwrap_or(Path::new("/"));
    let mut flushes = extract::Flushes::default();
    flushes.before(folder);
    let place = ops::Target::of(folder);
    let ev = match zip(c, m, path, send) {
        Ok((into, left)) => {
            if !tell_left(left, into.is_some(), send) {
                return;
            }
            into.map(|into| {
                let landed = crate::undo::landed(&into);
                let undo = extract::ForUndo::made(into.clone(), landed, place, Label::Compress);
                ArchiveEvent::Landed { index: 0, put: Vec::new(), undo, into }
            })
        }
        Err(Failure::Cancelled) => {
            m.cancel();
            None
        }
        Err(_) if m.cancelled() => None,
        Err(e) => {
            let name = ops::on_a_line(&c.zip.file_name().unwrap_or_default().to_string_lossy());
            let why = match e {
                Failure::Tool(why)
                | Failure::Climbs(why)
                | Failure::Refused(why)
                | Failure::Full(why)
                | Failure::Kept(why) => why,
                e @ (Failure::Locked | Failure::WrongKey | Failure::Cancelled) => e.why(),
            };
            let why = extract::unless_pulled(why, [folder]);
            Some(ArchiveEvent::Failed {
                index: 0,
                text: tr!("compress-not-made", name = name, why = ops::unstopped(&why)),
                why: None,
            })
        }
    };
    if let Some(ArchiveEvent::Landed { into, .. }) = &ev {
        flushes.landed(folder, std::slice::from_ref(into));
    }
    if let Some(ev) = ev
        && !send(ev)
    {
        return;
    }
    flushes.end(m, send);
    send(ArchiveEvent::Finished);
}

/// Nothing when no item `went_in` and the only one was skipped, as the person knows. False once the
/// host dropped the job.
pub(crate) fn tell_left(left: LeftOut, went_in: bool, send: &dyn Fn(ArchiveEvent) -> bool) -> bool {
    let known = !went_in && left.named.len() == 1 && left.named[0].why == Why::Skipped;
    left.is_empty() || known || send(ArchiveEvent::Left { index: 0, left })
}

/// What [`survey`] found at and under the items.
#[derive(Default)]
struct Found {
    /// The entries bsdtar writes and their files' bytes.
    total: Totals,
    /// The first entry whose name holds a `\`: zip readers take it as a folder separator.
    slashed: Option<PathBuf>,
    /// The files that don't open and the folders that don't list, not counted, each with why.
    shut: VecDeque<(PathBuf, Shut)>,
    /// The FIFOs, sockets and devices, not counted.
    special: Vec<PathBuf>,
}

/// Why bsdtar can't read an item.
struct Shut {
    why: io::Error,
    /// The entry of the folder that can't be statted, unless the item itself can't be read.
    inside: Option<OsString>,
}

impl From<io::Error> for Shut {
    fn from(why: io::Error) -> Shut {
        Shut { why, inside: None }
    }
}

/// What bsdtar is to take in and what it can't, looked at first: it can't leave an item out on its
/// way.
#[derive(Default)]
pub(crate) struct Surveyed {
    /// The entries it writes and their files' bytes.
    pub total: Totals,
    /// The entries left out, all of which `left` counts.
    pub skipped: HashSet<PathBuf>,
    pub left: LeftOut,
}

impl Surveyed {
    /// `entry` is an item's path in the zip, None for one that stays out whether it reads or not.
    /// [`Failure::Cancelled`] when the answer to an [`ArchiveEvent::Unread`] is Cancel.
    pub(crate) fn look(
        &mut self,
        paths: &[PathBuf],
        entry: impl Fn(&Path) -> Option<PathBuf>,
        m: &Meter,
        send: &dyn Fn(ArchiveEvent) -> bool,
    ) -> Result<(), Failure> {
        let no_slash = |found: &Found| match &found.slashed {
            Some(p) => {
                let entry = entry(p).unwrap_or_else(|| p.clone());
                let entry = entry.display().to_string();
                Err(Failure::Refused(tr!("zip-backslash", entry = entry)))
            }
            None => Ok(()),
        };
        let mut found = Found::default();
        for p in paths {
            survey(p, m, &mut found).ok_or(Failure::Cancelled)?;
        }
        no_slash(&found)?;
        while let Some((p, e)) = found.shut.pop_front() {
            let Some(entry) = entry(&p) else {
                continue;
            };
            match unread(&entry, &e, m, send) {
                Decision::Skip => {
                    self.left.add(entry.clone(), Why::Skipped);
                    self.skipped.insert(entry);
                }
                Decision::Retry => {
                    let later = std::mem::take(&mut found.shut);
                    survey(&p, m, &mut found).ok_or(Failure::Cancelled)?;
                    found.shut.extend(later);
                    no_slash(&found)?;
                }
                Decision::Pending | Decision::Abort => return Err(Failure::Cancelled),
            }
        }
        for entry in found.special.iter().filter_map(|p| entry(p)) {
            self.left.add(entry.clone(), Why::Special);
            self.skipped.insert(entry);
        }
        self.total = self.total + found.total;
        Ok(())
    }
}

/// The zip made, None when every item was left out, and the entries left out.
fn zip(
    c: &Compress,
    m: &Meter,
    path: Option<&OsStr>,
    send: &dyn Fn(ArchiveEvent) -> bool,
) -> Result<(Option<PathBuf>, LeftOut), Failure> {
    let io_err = |e: io::Error| Failure::Tool(reprisekit::ioerr::why(&e));
    let folder = c.zip.parent().unwrap_or(Path::new("/"));
    if let Err(e) = ops::check_write(folder) {
        return Err(io_err(crate::removal::refused_by(folder, e)));
    }
    m.set_current(c.zip.file_name().unwrap_or_default());
    let dir = ops::members(&c.paths).0;
    let in_dir = |p: &Path| p.strip_prefix(dir).unwrap_or(p).to_path_buf();
    let mut surveyed = Surveyed::default();
    surveyed.look(&c.paths, |p| Some(in_dir(p)), m, send)?;
    let Surveyed { total, skipped, left } = surveyed;
    // bsdtar stats what it is given before it leaves anything out.
    let zipped: Vec<PathBuf> =
        (c.paths.iter()).filter(|p| !skipped.contains(&in_dir(p))).cloned().collect();
    if zipped.is_empty() {
        return Ok((None, left));
    }
    m.add_totals(total);
    m.set_phase(Phase::Copying);
    clear_left(folder);
    let mount = ops::mounted(folder);
    ops::uses(folder);
    ops::builds_in(folder);
    let (file, tmp) = ops::create_temp_ending(&c.zip, None, TEMP_SUFFIX).map_err(io_err)?;
    let undo = |e: Failure| {
        ops::remove_made(&tmp, mount.as_deref());
        e
    };
    let mut argv = compress_argv(&zipped, &tmp);
    let work = match skipped.is_empty() {
        true => None,
        false => Some(Scratch::new(&Store::of(dir)).map_err(io_err).map_err(undo)?),
    };
    if let Some(work) = &work {
        let options =
            leaving_out(work, skipped.iter().map(|p| excluding(p.as_os_str().as_bytes())))
                .map_err(|why| undo(Failure::Tool(why)))?;
        argv.splice(1..1, options);
    }
    let mut child = extract::spawn(&argv, false, path).map_err(undo)?;
    let err = (child.stderr.take()).ok_or_else(extract::no_pipe).map_err(undo)?;
    let bar = extract::Written { from: 0, total, packed: false };
    let (read, first) = extract::writing(&mut child, err, m, bar);
    let ok = extract::finish(child, &read).map_err(undo)?;
    if !ok {
        let said = extract::said(&first, &tr!("compress-stopped"));
        let said = extract::unwritten(said, folder, total.bytes);
        return Err(undo(Failure::Tool(locate(said, &zipped))));
    }
    let named = crate::archive::unflag_bad_names(&file);
    // bsdtar opened the zip anew and closed it without asking what became of it.
    let whole = ops::written(&file).and_then(|()| match named {
        Err(_) if ops::is_full(&file) => Err(std::io::Error::from_raw_os_error(libc::ENOSPC)),
        named => named,
    });
    let whole = whole.and_then(|()| ops::close_written(file, &tmp, false));
    whole.map_err(|e| undo(io_err(e)))?;
    let made = ops::rename_numbered(&tmp, &c.zip).map_err(|e| undo(io_err(e)))?;
    Ok((Some(made), left))
}

/// Deletes for good the half zips that killed runs left in `folder`, but on a drive without a
/// journal. One that stays is no reason to stop this run.
fn clear_left(folder: &Path) {
    if ops::unjournalled(folder) {
        return;
    }
    let wants = |of: &str| of.ends_with(".zip");
    for left in ops::left_temps(folder, TEMP_SUFFIX, wants, LEFT_AFTER).filter(|l| l.is_there()) {
        let shown = left.path.display();
        match std::fs::remove_file(&left.path) {
            Ok(()) => log::info!("reprisefs: removed {shown}, left by a compress that was killed"),
            Err(e) => log::warn!("reprisefs: {shown}, left by a killed compress, stays: {e}"),
        }
    }
}

/// The answer about the item at `entry` that can't be read for `shut`: Skip once Skip All covers it,
/// else the host's.
fn unread(entry: &Path, shut: &Shut, m: &Meter, send: &dyn Fn(ArchiveEvent) -> bool) -> Decision {
    let cause = Cause::of(&shut.why);
    if m.skips(cause) {
        return Decision::Skip;
    }
    let name = ops::on_a_line(&entry.to_string_lossy());
    let why = reprisekit::ioerr::why(&shut.why);
    let (name, why) = (name.as_str(), ops::unstopped(&why));
    let text = match &shut.inside {
        None => tr!("compress-failed", name = name, why = why),
        Some(item) => {
            let item = ops::on_a_line(&item.to_string_lossy());
            tr!("compress-failed-inside", name = name, item = item, why = why)
        }
    };
    m.ask(cause);
    match send(ArchiveEvent::Unread { text }) {
        true => m.decision(),
        false => Decision::Abort,
    }
}

/// bsdtar's reason with the entry it quotes by its file name alone (`` Can't open `b.txt' ``)
/// quoted by its path under the zipped items' folder instead: the first entry of that name under
/// `paths`. Unchanged when none has the name.
fn locate(why: String, paths: &[PathBuf]) -> String {
    let Some((head, rest)) = why.split_once('`') else {
        return why;
    };
    let Some((name, tail)) = rest.split_once('\'').filter(|(name, _)| !name.is_empty()) else {
        return why;
    };
    let name = Path::new(name);
    let Some(found) = paths.iter().find_map(|p| named(p, name)) else {
        return why;
    };
    let dir = ops::members(paths).0;
    let shown = found.strip_prefix(dir).unwrap_or(&found);
    format!("{head}'{}'{tail}", shown.display())
}

/// The first entry at or under `path` whose path ends with `name`. Links are not followed.
fn named(path: &Path, name: &Path) -> Option<PathBuf> {
    if path.ends_with(name) {
        return Some(path.to_path_buf());
    }
    if !path.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    std::fs::read_dir(path).into_iter().flatten().flatten().find_map(|e| named(&e.path(), name))
}

/// Adds to `found` what bsdtar meets at `path` and, in a folder, under it. Links are not followed.
/// None once `m` is cancelled.
fn survey(path: &Path, m: &Meter, found: &mut Found) -> Option<()> {
    match path.symlink_metadata() {
        Ok(meta) => return survey_as(path, &meta, m, found),
        // bsdtar says that a picked item is gone.
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => found.shut.push_back((path.to_path_buf(), e.into())),
    }
    Some(())
}

/// [`survey`] of `path`, which has `meta`.
fn survey_as(path: &Path, meta: &Metadata, m: &Meter, found: &mut Found) -> Option<()> {
    if m.hold().is_err() {
        return None;
    }
    if !(meta.is_file() || meta.is_dir() || meta.is_symlink()) {
        found.special.push(path.to_path_buf());
        return Some(());
    }
    let look = || -> Result<_, Shut> {
        if meta.is_file() {
            ops::open_regular_nofollow(path)?;
        }
        match meta.is_dir() {
            true => entries(path, m),
            false => Ok(Vec::new()),
        }
    };
    let kids = match look() {
        Ok(kids) => kids,
        Err(shut) => {
            // One gone from its folder since leaves no trace.
            if shut.why.kind() != io::ErrorKind::NotFound {
                found.shut.push_back((path.to_path_buf(), shut));
            }
            return Some(());
        }
    };
    if found.slashed.is_none()
        && (path.file_name()).is_some_and(|n| n.as_encoded_bytes().contains(&b'\\'))
    {
        found.slashed = Some(path.to_path_buf());
    }
    found.total =
        found.total + Totals { bytes: if meta.is_file() { meta.len() } else { 0 }, items: 1 };
    for (kid, meta) in &kids {
        survey_as(kid, meta, m, found)?;
    }
    Some(())
}

/// What the folder `dir` holds, cut short once `m` is cancelled. bsdtar enters a folder and stats
/// all it lists before it leaves any of it out, so a folder that can't be entered, or one entry
/// that can't be statted (a mount whose server is gone), fails the whole folder.
fn entries(dir: &Path, m: &Meter) -> Result<Vec<(PathBuf, Metadata)>, Shut> {
    dir.join(".").symlink_metadata()?;
    let mut all = Vec::new();
    for entry in std::fs::read_dir(dir)?.take_while(|_| m.hold().is_ok()) {
        let entry = entry?;
        match entry.path().symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(why) => {
                let inside = Some(entry.file_name());
                return Err(Shut { why, inside });
            }
            Ok(meta) => all.push((entry.path(), meta)),
        }
    }
    Ok(all)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use reprisebus::testbus::until;
    use reprisebus::testsession::TestDir as _;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::sync::mpsc;
    use std::time::Duration;

    /// Zips `item` beside itself.
    pub(crate) fn compressed(item: &Path, m: &Meter, send: &dyn Fn(ArchiveEvent) -> bool) {
        let c = Compress { paths: vec![item.to_path_buf()], zip: item.with_extension("zip") };
        run(&c, m, None, send);
    }

    fn events(c: &Compress, m: &Meter, path: Option<&OsStr>) -> Vec<ArchiveEvent> {
        let (tx, rx) = mpsc::channel();
        run(c, m, path, &|ev| tx.send(ev).is_ok());
        rx.try_iter().collect()
    }

    fn names_in(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    /// A folder holding one executable `bsdtar` running `script`, and a `PATH` finding it first.
    fn fake_bsdtar(script: &str) -> (tempfile::TempDir, OsString) {
        let bin = tempfile::tempdir().unwrap();
        reprisebus::testbus::script(bin.path(), "bsdtar", script);
        let mut path = bin.path().as_os_str().to_owned();
        path.push(":");
        path.push(std::env::var_os("PATH").unwrap_or_default());
        (bin, path)
    }

    /// Sets `f` to the argument after `-f`.
    const TARGET: &str = r#"while [ $# -gt 0 ]; do [ "$1" = -f ] && f=$2; shift; done"#;

    #[test]
    fn the_zip_is_named_after_one_item_or_the_folder_of_several() {
        let one = |p: &str, dir| zip_name(&[PathBuf::from(p)], dir);
        assert_eq!(one("/home/u/report.txt", false), "report.zip");
        assert_eq!(one("/home/u/a.tar.gz", false), "a.tar.zip");
        assert_eq!(one("/home/u/v1.2", true), "v1.2.zip", "a folder keeps its dot");
        assert_eq!(one("/home/u/.bashrc", false), ".bashrc.zip");
        let several: Vec<PathBuf> = vec!["/home/u/Photos/a.jpg".into(), "/home/u/Photos/b".into()];
        assert_eq!(zip_name(&several, false), "Photos.zip");
        assert_eq!(
            zip_name(&["/a".into(), "/b".into()], false),
            "Archive.zip",
            "the root has no name"
        );
        let share = Path::new("/run/user/1000/gvfs/smb-share:server=nas,share=zipped");
        let on_share = [share.join("a.jpg"), share.join("b.jpg")];
        assert_eq!(zip_name(&on_share, false), "zipped on nas.zip");
        crate::netshare::note_names(&[crate::netshare::Share {
            name: "2025/26 on nas".into(),
            icon: String::new(),
            path: share.to_path_buf(),
            backend: "smb-share".into(),
            host: "nas".into(),
        }]);
        assert_eq!(zip_name(&on_share, false), "2025-26 on nas.zip");
    }

    #[test]
    fn the_target_is_numbered_past_a_taken_name_beside_the_items() {
        let taken = |names: &'static [&'static str]| move |c: &OsStr| names.iter().any(|n| c == *n);
        let several: Vec<PathBuf> = vec!["/d/P/b2.txt".into(), "/d/P/a1.txt".into()];
        let c = target(&several, false, taken(&["P.zip", "b2.zip"])).unwrap();
        assert_eq!(c.zip, Path::new("/d/P/P (2).zip"));
        assert_eq!(c.paths, several);
        let one = target(&["/d/P/b2.txt".into()], false, taken(&["b2.zip"])).unwrap();
        assert_eq!(one.zip, Path::new("/d/P/b2 (2).zip"));
        assert!(target(&[], false, taken(&[])).is_none());
        assert!(target(&["/".into()], true, taken(&[])).is_none());
        let apart: Vec<PathBuf> = vec!["/a/x".into(), "/b/y".into()];
        assert!(target(&apart, false, taken(&[])).is_none(), "items of two folders make no zip");
    }

    #[test]
    fn a_link_to_a_folder_is_no_folder_as_the_listing_reads_it() {
        let t = tempfile::tempdir().unwrap();
        let (dir, link) = (t.path().join("my.app"), t.path().join("link.app"));
        std::fs::create_dir(&dir).unwrap();
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        let db = crate::apps::MimeDb::empty();
        for p in [&dir, &link] {
            let listed = crate::listing::item_at(p, &db).is_folder();
            assert_eq!(one_folder(std::slice::from_ref(p)), listed, "{p:?}");
        }
        for (p, zip) in [(link, "link.zip"), (dir, "my.app.zip")] {
            let one = std::slice::from_ref(&p);
            assert_eq!(zip_name(one, one_folder(one)), zip);
        }
    }

    #[test]
    fn a_name_that_is_not_utf8_keeps_its_bytes() {
        let p = PathBuf::from(OsStr::from_bytes(b"/d/a\xffb.txt"));
        let c = target(&[p], false, |c| c == OsStr::from_bytes(b"a\xffb.zip")).unwrap();
        assert_eq!(c.zip, Path::new(OsStr::from_bytes(b"/d/a\xffb (2).zip")));
    }

    #[test]
    fn a_folder_and_a_file_land_in_one_zip_numbered_past_a_taken_name() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        d.file("Docs/sub/b.txt", "b");
        d.file("a.txt", "a");
        d.file("Docs.zip", "taken");
        let c = Compress { paths: vec![d.join("Docs"), d.join("a.txt")], zip: d.join("Docs.zip") };
        let m = Meter::default();
        let got = events(&c, &m, None);
        let zip = d.join("Docs (2).zip");
        assert!(
            matches!(&got[..], [ArchiveEvent::Landed { into, .. }, ArchiveEvent::Finished] if *into == zip),
            "{got:?}"
        );
        assert_eq!(names_in(d), ["Docs", "Docs (2).zip", "Docs.zip", "a.txt"]);
        let s = m.snapshot();
        assert_eq!((s.items, s.total_items), (4, 4), "Docs, sub, b.txt, a.txt");
        assert_eq!(s.total_bytes, 2, "the files' bytes");
        assert!(std::fs::read(&zip).unwrap().starts_with(b"PK"), "a zip, not a tar");
        let listed = std::process::Command::new("bsdtar").arg("-tf").arg(&zip).output().unwrap();
        assert_eq!(
            String::from_utf8_lossy(&listed.stdout),
            "Docs/\nDocs/sub/\nDocs/sub/b.txt\na.txt\n"
        );
    }

    #[test]
    fn an_item_named_at_a_sibling_zips_itself_and_not_the_archive_it_names() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        d.file("inner.txt", "inner");
        let st = std::process::Command::new("bsdtar")
            .arg("-cf")
            .arg(d.join("x"))
            .arg("-C")
            .arg(d)
            .arg("inner.txt")
            .status()
            .unwrap();
        assert!(st.success());
        d.file("@x", "at");
        let c = Compress { paths: vec![d.join("@x")], zip: d.join("@x.zip") };
        let got = events(&c, &Meter::default(), None);
        assert!(
            matches!(&got[..], [ArchiveEvent::Landed { .. }, ArchiveEvent::Finished]),
            "{got:?}"
        );
        let listed = crate::archive::list(&c.zip, &Meter::default()).unwrap();
        let listed: Vec<_> = (listed.iter()).map(|e| (e.path.clone(), e.size)).collect();
        assert_eq!(listed, [(PathBuf::from("@x"), 2)]);
    }

    #[test]
    fn a_file_whose_name_is_not_utf8_goes_into_a_zip_that_lists_it() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("d");
        let file = d.join(OsStr::from_bytes(b"caf\xe9.txt"));
        std::fs::create_dir(&d).unwrap();
        std::fs::write(&file, "a").unwrap();
        let c = Compress { paths: vec![d], zip: t.path().join("d.zip") };
        events(&c, &Meter::default(), None);
        let listed = crate::archive::list(&c.zip, &Meter::default()).unwrap();
        assert_eq!(listed[1].path, file.strip_prefix(t.path()).unwrap());
    }

    #[test]
    fn a_failing_bsdtar_leaves_no_zip_and_says_why() {
        let delayed = "echo 'bsdtar: Error exit delayed from previous errors.' >&2";
        for (said, why) in [
            (
                "printf \"bsdtar: Can't open \\140a.txt': Permission denied\\n\" >&2",
                "Can't open 'a.txt': Permission denied",
            ),
            ("printf 'a a.txtbsdtar: Write error\\n' >&2", "Write error"),
            ("", "bsdtar stopped."),
        ] {
            let t = tempfile::tempdir().unwrap();
            let d = t.path();
            d.file("a.txt", "a");
            let (_bin, path) =
                fake_bsdtar(&format!("{TARGET}\necho half > \"$f\"\n{said}\n{delayed}\nexit 1"));
            let c = Compress { paths: vec![d.join("a.txt")], zip: d.join("a.zip") };
            let got = events(&c, &Meter::default(), Some(&path));
            let want = format!("Cannot create 'a.zip': {}.", why.trim_end_matches('.'));
            assert!(
                matches!(&got[..], [ArchiveEvent::Failed { text, .. }, ArchiveEvent::Finished]
                    if *text == want),
                "{got:?}"
            );
            assert_eq!(names_in(d), ["a.txt"], "the temp file is removed");
        }
    }

    fn chmod(p: &Path, mode: u32) {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    /// `Docs` holding `a.txt`, `[b].txt`, `bb.txt`, `sub/a.txt` and `shut/in.txt`, of which `[b].txt`
    /// and `sub/a.txt` don't open and `shut` doesn't list, and `z.txt` beside it.
    fn part_shut() -> (tempfile::TempDir, Compress, [PathBuf; 3]) {
        let t = tempfile::tempdir().unwrap();
        let docs = t.path().join("Docs");
        for dir in ["sub", "shut"] {
            std::fs::create_dir_all(docs.join(dir)).unwrap();
        }
        for file in ["a.txt", "[b].txt", "bb.txt", "sub/a.txt", "shut/in.txt"] {
            std::fs::write(docs.join(file), file).unwrap();
        }
        t.file("z.txt", "z");
        let shut = ["[b].txt", "sub/a.txt", "shut"].map(|n| docs.join(n));
        shut.iter().for_each(|p| chmod(p, 0o000));
        let c =
            Compress { paths: vec![docs, t.path().join("z.txt")], zip: t.path().join("Docs.zip") };
        (t, c, shut)
    }

    /// The events of the job `c`, each question answered by `answer`, and the questions' texts.
    fn answered(
        c: &Compress,
        answer: impl Fn(&str, &Arc<Meter>),
    ) -> (Vec<ArchiveEvent>, Vec<String>) {
        let (tx, rx) = mpsc::channel();
        let mut job = ArchiveJob::compress(c.clone(), move || {
            let _ = tx.send(());
        });
        let (mut got, mut asked) = (Vec::new(), Vec::new());
        while !job.is_finished() {
            rx.recv_timeout(reprisebus::testbus::CEILING).expect("an event");
            for ev in job.poll() {
                match ev {
                    ArchiveEvent::Unread { text } => {
                        answer(&text, job.meter());
                        asked.push(text);
                    }
                    ev => got.push(ev),
                }
            }
        }
        asked.sort();
        (got, asked)
    }

    fn entries_of(zip: &Path) -> Vec<String> {
        let out = std::process::Command::new("bsdtar").arg("-tf").arg(zip).output().unwrap();
        let mut names: Vec<_> =
            (String::from_utf8(out.stdout).unwrap().lines()).map(String::from).collect();
        names.sort();
        names
    }

    #[test]
    fn what_cannot_be_read_is_asked_about_and_the_zip_holds_the_rest() {
        let (t, c, shut) = part_shut();
        let (got, asked) = answered(&c, |_, m| m.decide(Decision::Skip));
        shut.iter().for_each(|p| chmod(p, 0o755));
        assert_eq!(asked.len(), 3);
        for (text, name) in asked.iter().zip(["[b].txt", "shut", "sub/a.txt"]) {
            let start = format!("Cannot compress 'Docs/{name}': ");
            assert!(text.starts_with(&start) && !text.contains("bsdtar"), "{text}");
        }
        let [
            ArchiveEvent::Left { left, .. },
            ArchiveEvent::Landed { into, .. },
            ArchiveEvent::Finished,
        ] = &got[..]
        else {
            panic!("{got:?}");
        };
        let held = ["Docs/", "Docs/a.txt", "Docs/bb.txt", "Docs/sub/", "z.txt"];
        assert_eq!(entries_of(into), held);
        let (_, text) = left_out(left);
        for name in ["[b].txt", "shut", "sub/a.txt"] {
            assert!(text.contains(&format!("Docs/{name}")), "{}", &*text);
        }
        assert_eq!(names_in(t.path()), ["Docs", "Docs.zip", "z.txt"]);
    }

    #[test]
    fn skip_all_asks_once_and_retry_takes_in_what_opens_since() {
        let (_t, c, shut) = part_shut();
        let (got, asked) = answered(&c, |_, m| {
            crate::progress::Asked::new(m.clone()).skip_all();
        });
        assert_eq!(asked.len(), 1, "{asked:?}");
        assert!(matches!(&got[0], ArchiveEvent::Left { left, .. } if left.named.len() == 3));

        let (got, asked) = answered(&c, |_, m| {
            shut.iter().for_each(|p| chmod(p, 0o755));
            m.decide(Decision::Retry);
        });
        assert_eq!(asked.len(), 3, "each was found shut before the first question");
        let [ArchiveEvent::Landed { into, .. }, ArchiveEvent::Finished] = &got[..] else {
            panic!("{got:?}");
        };
        assert_eq!(entries_of(into).len(), 9);
    }

    #[test]
    fn cancel_at_a_question_or_nothing_left_to_zip_makes_no_zip() {
        let (t, mut c, shut) = part_shut();
        let (got, asked) = answered(&c, |_, m| m.decide(Decision::Abort));
        assert!(matches!(&got[..], [ArchiveEvent::Finished]), "{got:?}");
        assert_eq!(asked.len(), 1);

        c.paths = shut[..1].to_vec();
        let (got, _) = answered(&c, |_, m| m.decide(Decision::Skip));
        assert!(matches!(&got[..], [ArchiveEvent::Finished]), "{got:?}");
        shut.iter().for_each(|p| chmod(p, 0o755));
        assert_eq!(names_in(t.path()), ["Docs", "z.txt"]);
    }

    #[test]
    fn a_folder_that_lists_but_cannot_be_entered_is_asked_about_and_left_out_whole() {
        let t = tempfile::tempdir().unwrap();
        let docs = t.path().join("Docs");
        for dir in ["shut", "empty"] {
            std::fs::create_dir_all(docs.join(dir)).unwrap();
        }
        for file in ["a.txt", "shut/b.txt", "shut/c.txt"] {
            std::fs::write(docs.join(file), file).unwrap();
        }
        let shut = ["empty", "shut"].map(|n| docs.join(n));
        shut.iter().for_each(|p| chmod(p, 0o644));
        let mut c = Compress { paths: vec![docs.clone()], zip: t.path().join("Docs.zip") };
        let skip = |c: &Compress| answered(c, |_, m| m.decide(Decision::Skip));
        let (got, asked) = skip(&c);
        c.paths = vec![docs.join("a.txt"), shut[1].clone()];
        c.zip = docs.join("picked.zip");
        let picked = skip(&c);
        shut.iter().for_each(|p| chmod(p, 0o755));

        let named = |n: &str| format!("Cannot compress '{n}': Access is denied.");
        assert_eq!(asked, [named("Docs/empty"), named("Docs/shut")]);
        let into = |got: &[ArchiveEvent]| match got {
            [
                ArchiveEvent::Left { left, .. },
                ArchiveEvent::Landed { into, .. },
                ArchiveEvent::Finished,
            ] => (left.named.len(), entries_of(into)),
            _ => panic!("{got:?}"),
        };
        assert_eq!(into(&got), (2, vec!["Docs/".into(), "Docs/a.txt".into()]));
        assert_eq!(picked.1, [named("shut")]);
        assert_eq!(into(&picked.0), (1, vec!["a.txt".into()]));
    }

    #[test]
    fn a_folder_holding_a_dead_mount_is_left_out_whole_and_the_question_names_the_mount() {
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let docs = t.path().join("Docs");
        std::fs::create_dir_all(docs.join("sub/nas")).unwrap();
        docs.file("a.txt", "a");
        docs.file("sub/b.txt", "b");
        let mut mount = reprisebus::testsession::StoppedMount::over(&docs.join("sub/nas"));
        mount.die();
        let c = Compress { paths: vec![docs], zip: t.path().join("Docs.zip") };
        let (got, asked) = answered(&c, |_, m| m.decide(Decision::Skip));
        let want = "Cannot compress 'Docs/sub'. The whole folder has to be left out, as 'nas' in it cannot be read: The location is not responding.";
        assert_eq!(asked, [want]);
        let [ArchiveEvent::Left { .. }, ArchiveEvent::Landed { into, .. }, ArchiveEvent::Finished] =
            &got[..]
        else {
            panic!("{got:?}");
        };
        assert_eq!(entries_of(into), ["Docs/", "Docs/a.txt"]);
    }

    #[test]
    fn a_pipe_is_left_out_unasked_and_named_at_the_end() {
        let t = tempfile::tempdir().unwrap();
        let docs = t.folder("Docs");
        docs.file("a.txt", "a");
        reprisebus::testbus::mkfifo(&docs.join("pipe"));
        let zip = t.path().join("Docs.zip");
        for (paths, name, held) in [
            (vec![docs.clone()], "Docs/pipe", Some(["Docs/", "Docs/a.txt"])),
            (vec![docs.join("pipe")], "pipe", None),
        ] {
            let c = Compress { paths, zip: zip.clone() };
            let (got, asked) = answered(&c, |_, m| m.decide(Decision::Abort));
            assert!(asked.is_empty(), "{asked:?}");
            let ArchiveEvent::Left { left, .. } = &got[0] else {
                panic!("{got:?}");
            };
            assert_eq!(
                &*left_out(left).1,
                format!("This item was not compressed:\n\n{name} (it is not a file or a folder)")
            );
            let into = got.iter().find_map(|ev| match ev {
                ArchiveEvent::Landed { into, .. } => Some(entries_of(into)),
                _ => None,
            });
            assert_eq!(into, held.map(|h| h.map(String::from).to_vec()));
        }
    }

    #[test]
    fn a_link_to_a_folder_that_does_not_open_is_zipped_as_the_link() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        std::fs::create_dir_all(d.join("Docs")).unwrap();
        d.file("shut/f.txt", "shut");
        std::os::unix::fs::symlink("../shut", d.join("Docs/link")).unwrap();
        std::fs::set_permissions(d.join("shut"), std::fs::Permissions::from_mode(0o000)).unwrap();
        let c = Compress { paths: vec![d.join("Docs")], zip: d.join("Docs.zip") };
        let got = events(&c, &Meter::default(), None);
        std::fs::set_permissions(d.join("shut"), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            matches!(&got[..], [ArchiveEvent::Landed { .. }, ArchiveEvent::Finished]),
            "{got:?}"
        );
        let listed = std::process::Command::new("bsdtar")
            .args(["-tvf".as_ref(), d.join("Docs.zip").as_os_str()])
            .output()
            .unwrap();
        let listed = String::from_utf8_lossy(&listed.stdout);
        assert!(listed.contains("Docs/link -> ../shut"), "{listed}");
        assert!(!listed.contains("f.txt"), "{listed}");
    }

    #[test]
    fn a_quoted_name_under_none_of_the_items_is_left_as_bsdtar_said() {
        let t = tempfile::tempdir().unwrap();
        let a = t.file("a.txt", "a");
        let why = "Can't open `gone.txt': No such file or directory";
        assert_eq!(locate(why.into(), &[a]), why);
    }

    /// A temp file of a run into `zip` that nothing wrote to for `hours`.
    fn left_by_a_run(zip: &Path, hours: u64) -> (std::fs::File, PathBuf) {
        let (file, path) = ops::create_temp_ending(zip, None, TEMP_SUFFIX).unwrap();
        age(&path, hours);
        (file, path)
    }

    fn age(path: &Path, hours: u64) {
        let then = std::time::SystemTime::now() - Duration::from_secs(hours * 3600);
        std::fs::File::open(path).unwrap().set_modified(then).unwrap();
    }

    #[test]
    fn a_run_removes_the_half_zip_a_killed_run_left_a_day_ago_and_nothing_else() {
        let t = tempfile::tempdir().unwrap();
        let d = t.folder("docs");
        d.file("a.txt", "a");
        let zip = d.join("b.zip");
        let (_, gone) = left_by_a_run(&zip, 25);
        let (_, fresh) = left_by_a_run(&zip, 23);
        let (held, running) = left_by_a_run(&zip, 25);
        let _held = crate::flock::Locked::try_new(held, libc::LOCK_EX).unwrap();
        let (_, elsewhere) = left_by_a_run(&t.folder("other").join("b.zip"), 25);
        let (_, below) = left_by_a_run(&d.folder("sub").join("b.zip"), 25);
        let mut stay = vec![fresh, running, elsewhere, below];
        let tag = "0123456789abcdef";
        for name in [
            format!(".b.zip.{tag}.tmp"),
            format!(".b.zip.{tag}.zipwrite"),
            format!(".b.txt.{tag}.compress"),
            format!("b.zip.{tag}.compress"),
            format!(".b.zip.{}.compress", tag.to_uppercase()),
            format!(".b.zip.{}.compress", &tag[1..]),
            format!(".b.zip.{tag}.compress.bak"),
            ".b.zip.compress".to_string(),
        ] {
            stay.push(d.file(&name, "mine"));
            age(&d.join(&name), 25);
        }
        let target = t.file("target", "mine");
        age(&target, 25);
        let link = d.join(format!(".b.zip.{tag}.compress"));
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let folder = d.folder(".c.zip.0123456789abcdef.compress");
        age(&folder, 25);
        stay.extend([target, link, folder]);

        let c = Compress { paths: vec![d.join("a.txt")], zip: d.join("a.zip") };
        ops::EUID.set(Some(std::fs::metadata(&gone).unwrap().uid() + 1));
        events(&c, &Meter::default(), None);
        ops::EUID.set(None);
        assert!(gone.exists(), "another person's");
        ops::FS_TYPE.set(Some(libc::MSDOS_SUPER_MAGIC as u64));
        events(&c, &Meter::default(), None);
        ops::FS_TYPE.set(None);
        assert!(gone.exists(), "on a drive without a journal");

        let got = events(&c, &Meter::default(), None);
        assert!(matches!(&got[0], ArchiveEvent::Landed { .. }), "{got:?}");
        assert!(!gone.exists());
        for path in stay {
            assert!(path.symlink_metadata().is_ok(), "{} stays", path.display());
        }
    }

    #[test]
    fn a_half_zip_stays_and_is_named_once_its_drive_without_a_journal_was_unplugged() {
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        // A /dev with a drive that has a UUID.
        crate::testfs::sh(
            "mount -t tmpfs none /mnt; touch /mnt/null /mnt/with; \
             mount --bind /dev/null /mnt/null; mkdir -p /mnt/disk/by-uuid; \
             ln -s ../../with /mnt/disk/by-uuid/11AA-22BB; mount --move /mnt /dev",
        );
        let t = tempfile::tempdir().unwrap();
        let (fat, ntfs) = (Some(libc::MSDOS_SUPER_MAGIC as u64), Some(0x7366_746e));
        for (device, fs, replug, lands) in [
            ("none", fat, true, false),
            ("none", ntfs, true, false),
            ("/dev/with", fat, true, false),
            ("none", fat, false, false),
            ("none", None, true, false),
            ("none", fat, true, true),
            ("none", fat, false, true),
        ] {
            let row = format!("{device} {fs:?} {replug} {lands}");
            crate::testfs::forget_jobs();
            let stick = crate::testfs::stick_from(device);
            let c = Compress { paths: vec![t.file("a.txt", "a")], zip: stick.join("a.zip") };
            let (at, plug) = (stick.display(), crate::testfs::PLUG_IN);
            let then = match (lands, replug) {
                (true, _) => "printf 'PK\\005\\006%018d' 0 | tr 0 '\\000' > \"$f\"; exit 0".into(),
                (_, true) => format!("umount -l {at}; {plug}"),
                (_, false) => String::new(),
            };
            let script = "echo half > \"$f\"\necho \"$f\" > /run/half\n";
            let (_bin, path) = fake_bsdtar(&format!("{TARGET}\n{script}{then}\nexit 1"));
            ops::FS_TYPE.set(fs);
            let body = {
                let c = c.clone();
                move |m: &Meter, send: &dyn Fn(ArchiveEvent) -> bool| run(&c, m, Some(&path), send)
            };
            // The disk can still have the first name of a zip that landed before the pull.
            let half = || PathBuf::from(std::fs::read_to_string("/run/half").unwrap().trim_end());
            let wake = move || {
                if lands && c.zip.exists() && !half().exists() {
                    std::fs::write(half(), "half").unwrap();
                    if replug {
                        crate::testfs::replug();
                    }
                }
            };
            let mut job = ArchiveJob::on_thread("compress", Arc::default(), wake, body);
            ops::FS_TYPE.set(None);
            let mut got = Vec::new();
            until("the job ends", || {
                got.extend(job.poll());
                matches!(got.last(), Some(ArchiveEvent::Finished))
            });
            assert_eq!(matches!(got[0], ArchiveEvent::Failed { .. }), !lands, "{row}: {got:?}");
            let named = got.into_iter().find_map(|ev| match ev {
                ArchiveEvent::Unfinished { paths, ntfs } => Some((paths, ntfs)),
                _ => None,
            });
            let out = fs.is_some() && replug;
            assert_eq!(crate::testfs::job_notes().is_empty(), !out, "{row}");
            assert_eq!(half().exists(), out || lands, "{row}");
            let half = (out && !lands).then(|| (vec![half()], fs == ntfs));
            assert_eq!(named, half, "{row}");
            assert_eq!(crate::testfs::keeps_a_later_original(&stick, fs), out, "{row}");
        }
    }

    #[test]
    fn a_cancelled_run_stops_bsdtar_and_removes_the_temp_file() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().to_path_buf();
        d.file("big", "x");
        let (_bin, path) =
            fake_bsdtar(&format!("{TARGET}\necho half > \"$f\"\necho 'a big' >&2\nexec sleep 30"));
        let c = Compress { paths: vec![d.join("big")], zip: d.join("big.zip") };
        let m = Arc::new(Meter::default());
        let (tx, rx) = mpsc::channel();
        let m2 = m.clone();
        let worker = std::thread::spawn(move || {
            run(&c, &m2, Some(&path), &|ev| tx.send(ev).is_ok());
        });
        until("bsdtar starts", || m.snapshot().items != 0);
        assert_eq!(names_in(&d).len(), 2, "the temp file is being written");
        m.cancel();
        let ev = rx
            .recv_timeout(reprisebus::testbus::CEILING)
            .expect("the job ends without waiting for bsdtar");
        assert!(matches!(ev, ArchiveEvent::Finished), "{ev:?}");
        worker.join().unwrap();
        assert_eq!(names_in(&d), ["big"]);
    }

    #[test]
    fn the_bar_counts_what_bsdtar_has_read_and_fills_with_the_last_entry() {
        let rows = [(1u64, 4 << 20, 0u64, 4_190_211), (3, 9, 1, 9), (3, 9, 3, 27)];
        for (files, size, said, want) in rows {
            let t = tempfile::tempdir().unwrap();
            let d = t.path().to_path_buf();
            let paths: Vec<PathBuf> =
                (0..files).map(|n| d.file(n.to_string(), vec![7u8; size])).collect();
            let (_bin, path) = fake_bsdtar(&format!(
                "{TARGET}\ncat '{}' > \"$f\"\nfor n in $(seq {said}); do echo \"a $n\" >&2; done\n\
                 exec sleep 30",
                paths[0].display()
            ));
            let c = Compress { paths, zip: d.join("big.zip") };
            let m = Arc::new(Meter::default());
            let (tx, rx) = mpsc::channel();
            let m2 = m.clone();
            let worker = std::thread::spawn(move || {
                run(&c, &m2, Some(&path), &|ev| tx.send(ev).is_ok());
            });
            until("the bar gets there", || m.snapshot().bytes >= want);
            let s = m.snapshot();
            assert_eq!((s.bytes, s.items), (want, said), "{files} of {size} bytes");
            assert_eq!((s.total_bytes, s.total_items), (files * size as u64, files));
            m.cancel();
            let ev = rx.recv_timeout(reprisebus::testbus::CEILING).unwrap();
            assert!(matches!(ev, ArchiveEvent::Finished), "{ev:?}");
            worker.join().unwrap();
        }
    }

    #[test]
    fn a_name_like_an_option_or_an_archive_is_stored_as_its_name() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        d.file("-dir/a.txt", "a");
        d.file("-x.txt", "x");
        d.file("@y", "y");
        let c = Compress {
            paths: vec![d.join("-dir"), d.join("-x.txt"), d.join("@y")],
            zip: d.join("z.zip"),
        };
        let got = events(&c, &Meter::default(), None);
        assert!(
            matches!(&got[..], [ArchiveEvent::Landed { .. }, ArchiveEvent::Finished]),
            "{got:?}"
        );
        let listed = std::process::Command::new("bsdtar").arg("-tf").arg(&c.zip).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&listed.stdout), "-dir/\n-dir/a.txt\n-x.txt\n@y\n");
    }

    #[test]
    fn a_symlink_keeps_a_target_starting_with_dot_slash() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        std::os::unix::fs::symlink("./a.txt", d.join("-link")).unwrap();
        let c = Compress { paths: vec![d.join("-link")], zip: d.join("z.zip") };
        events(&c, &Meter::default(), None);
        let listed = std::process::Command::new("bsdtar").arg("-tvf").arg(&c.zip).output().unwrap();
        let listed = String::from_utf8_lossy(&listed.stdout);
        assert!(listed.trim_end().ends_with(" -link -> ./a.txt"), "{listed}");
    }

    #[test]
    fn a_name_holding_a_backslash_is_refused_before_bsdtar_runs() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        d.file("Docs/back\\slash.txt", "b");
        d.file("a.txt", "a");
        let c = Compress { paths: vec![d.join("Docs"), d.join("a.txt")], zip: d.join("Docs.zip") };
        let got = events(&c, &Meter::default(), None);
        assert!(
            matches!(&got[..], [ArchiveEvent::Failed { text, .. }, ArchiveEvent::Finished]
                if text == "Cannot create 'Docs.zip': Docs/back\\slash.txt has a \\ in its name, which a zip reads as a folder."),
            "{got:?}"
        );
        assert_eq!(names_in(d), ["Docs", "a.txt"]);
    }

    #[test]
    fn a_zip_entry_holding_a_backslash_lists_as_a_folder() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        d.file("back\\slash.txt", "b");
        let zip = d.join("z.zip");
        let st = std::process::Command::new("bsdtar")
            .args(["-c", "--format", "zip", "-f"])
            .arg(&zip)
            .arg("-C")
            .arg(d)
            .arg("back\\slash.txt")
            .status()
            .unwrap();
        assert!(st.success());
        let listed = crate::archive::list(&zip, &Meter::default()).unwrap();
        let listed: Vec<_> = (listed.iter()).map(|e| e.path.clone()).collect();
        assert!(listed.contains(&PathBuf::from("back/slash.txt")), "{listed:?}");
    }

    #[test]
    fn a_read_only_folder_fails_before_bsdtar_runs() {
        let t = tempfile::tempdir().unwrap();
        let d = t.folder("ro");
        d.file("a.txt", "a");
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o555)).unwrap();
        let c = Compress { paths: vec![d.join("a.txt")], zip: d.join("a.zip") };
        let got = events(&c, &Meter::default(), None);
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            matches!(&got[..], [ArchiveEvent::Failed { text, .. }, ArchiveEvent::Finished]
                if *text == format!("Cannot create 'a.zip': you do not have permission to add files to {}.", d.display())),
            "{got:?}"
        );
        assert_eq!(names_in(&d), ["a.txt"]);
    }
}
