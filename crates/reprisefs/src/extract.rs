//! Extracting archives with `bsdtar` (zip, 7z, tar), never with `-P`, each into a fresh folder;
//! docs/security.md "Extracting archives" has the rules.

use crate::archive::{Key, Listings};
use crate::ops::at::proc_path;
use crate::ops::{DropOp, Held, LeftOut, Target, Why};
use crate::progress::{Asked, Cause, Decision, Meter, Phase, Totals};
use crate::replace::{Clashes, FileAt, Found, Seen, Verdict};
use crate::undo::{About, Label, Undoable};
use reprisebus::mutex::lock;
use reprisekit::controls::msgbox::Message;
use reprisekit::tr;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ffi::{OsStr, OsString};
use std::hash::{BuildHasher, RandomState};
use std::io::Read;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// A lone compressed file (`notes.txt.gz`) is none of them, but [`extractable`] all the same.
pub const MIMES: [&str; 7] = [
    "application/zip",
    "application/x-tar",
    "application/x-7z-compressed",
    "application/x-compressed-tar",
    "application/x-xz-compressed-tar",
    "application/x-zstd-compressed-tar",
    "application/x-bzip2-compressed-tar",
];

/// The box naming what Extract Here left out of the archive `name`, as its title and text.
pub fn left_out(name: &str, left: &LeftOut) -> (String, Message) {
    let text = left.listed(name, |name, count, items| {
        tr!("left-out-extract", name = name, count = count, items = items)
    });
    (tr!("left-out-extract-title"), text)
}

pub fn failure_title() -> String {
    tr!("extract-failed-title")
}

/// Longest first, with the program that unpacks a lone compressed file; none for bsdtar's.
const SUFFIXES: [(&str, Option<&str>); 14] = [
    (".tar.gz", None),
    (".tar.xz", None),
    (".tar.zst", None),
    (".tar.bz2", None),
    (".tgz", None),
    (".txz", None),
    (".tbz2", None),
    (".tar", None),
    (".zip", None),
    (".7z", None),
    (".gz", Some("gzip")),
    (".xz", Some("xz")),
    (".zst", Some("zstd")),
    (".bz2", Some("bzip2")),
];

const SLICE: Duration = Duration::from_millis(50);

/// How often an extraction's writes are counted.
const WRITES_EVERY: std::time::Duration = std::time::Duration::from_millis(100);

/// Bytes an extraction may write past its listing: its stderr not yet read, with room to spare.
const WRITE_SLACK: u64 = 1 << 20;

/// The share of a folder's free space one extraction may fill, in percent.
pub const FREE_SHARE_PERCENT: u64 = 90;

/// The most entries one archive extracts; fewer where the file system has fewer free inodes.
pub const MAX_ENTRIES: u64 = 1_000_000;

pub fn is_archive(mime: &str) -> bool {
    MIMES.contains(&mime)
}

pub fn extractable(name: &OsStr, mime: Option<&str>) -> bool {
    mime.is_some_and(is_archive) || unpacker(name).is_some()
}

fn suffix_of(name: &OsStr) -> Option<(&'static str, Option<&'static str>)> {
    let lower = name.as_bytes().to_ascii_lowercase();
    (SUFFIXES.iter().copied()).find(|(s, _)| lower.ends_with(s.as_bytes()) && lower.len() > s.len())
}

fn unpacker(name: &OsStr) -> Option<&'static str> {
    suffix_of(name)?.1
}

/// bsdtar, or for a lone compressed file the program that unpacks it.
pub fn can_extract<'a>(names: impl IntoIterator<Item = &'a OsStr>) -> bool {
    can_extract_with(names, |tool| crate::search::which(tool).is_some())
}

fn can_extract_with<'a>(
    names: impl IntoIterator<Item = &'a OsStr>,
    installed: impl Fn(&str) -> bool,
) -> bool {
    let tools: std::collections::BTreeSet<&str> =
        (names.into_iter()).map(|name| unpacker(name).unwrap_or("bsdtar")).collect();
    tools.into_iter().all(installed)
}

reprisexdg::names! {
    /// An archive menu's extract rows, the same in Explorer and on the desktop, by their words on
    /// Explorer's `--extract` command line.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum ExtractAt {
        All = "all",
        Here = "here",
        Folder = "to",
    }
}

pub fn folder_label(archive: &Path) -> String {
    let name = folder_name(archive.file_name().unwrap_or_default());
    format!("{}/", name.to_string_lossy())
}

/// The folder Extract to names after `archive`: its name less the archive suffix.
pub fn folder_name(archive: &OsStr) -> OsString {
    let bytes = archive.as_bytes();
    let cut = suffix_of(archive).map_or(0, |(s, _)| s.len());
    OsStr::from_bytes(&bytes[..bytes.len() - cut]).to_owned()
}

pub fn list_argv(archive: &Path) -> Vec<OsString> {
    ["bsdtar", "-tv", "--numeric-owner", "-f"]
        .map(OsString::from)
        .into_iter()
        .chain([archive.into()])
        .collect()
}

pub fn extract_argv(archive: &Path, into: &Path) -> Vec<OsString> {
    ["bsdtar", "-xv", "-f"]
        .map(OsString::from)
        .into_iter()
        .chain([archive.into(), "-C".into(), into.into()])
        .collect()
}

/// By a `..` step, or a path from the root, which bsdtar would strip.
pub fn climbs_out(entry: &[u8]) -> bool {
    Path::new(OsStr::from_bytes(entry))
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::RootDir))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Listed {
    pub(crate) entries: u64,
    /// The bytes its files hold, as their headers say.
    pub(crate) bytes: u64,
    /// The bytes of the longest path it writes under the folder, as [`path_len`] counts them.
    pub(crate) longest: usize,
    /// A top-level entry's name starts with a `.`.
    pub(crate) hidden: bool,
    /// A top-level entry is named `bin`.
    pub(crate) bin: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Limits {
    pub(crate) bytes: u64,
    pub(crate) entries: u64,
}

impl Limits {
    /// `inodes` is None where the file system does not count them.
    pub(crate) fn from_free(free: u64, inodes: Option<u64>) -> Limits {
        Limits {
            bytes: (u128::from(free) * u128::from(FREE_SHARE_PERCENT) / 100) as u64,
            entries: inodes.map_or(MAX_ENTRIES, |n| n.min(MAX_ENTRIES)),
        }
    }

    /// [`Limits::from_free`] of the file system holding `dir`; none it cannot ask.
    pub(crate) fn of(dir: &Path) -> Limits {
        let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else {
            return Limits::from_free(u64::MAX, None);
        };
        // SAFETY: `c` is NUL-terminated and `st` is a writable `statvfs` the call fills in.
        let st = unsafe {
            let mut st: libc::statvfs = std::mem::zeroed();
            if libc::statvfs(c.as_ptr(), &mut st) != 0 {
                return Limits::from_free(u64::MAX, None);
            }
            st
        };
        let free = (st.f_bavail as u64).saturating_mul(st.f_frsize as u64);
        Limits::from_free(free, (st.f_files > 0).then_some(st.f_favail as u64))
    }

    pub(crate) fn admit(self, l: Listed) -> Result<(), Failure> {
        if l.entries > self.entries {
            return Err(Failure::Refused(tr!(
                "extract-too-many",
                entries = l.entries,
                most = self.entries
            )));
        }
        if l.bytes > self.bytes {
            return Err(Failure::Refused(tr!(
                "extract-no-room",
                size = crate::props::short_size(l.bytes),
                room = crate::props::short_size_floor(self.bytes)
            )));
        }
        Ok(())
    }
}

/// One archive of a batch: into its own folder, or `here` beside it. Its own folder is made in
/// `to` when set (Extract All), else beside it.
#[derive(Clone, Debug)]
pub struct Archive {
    pub src: PathBuf,
    pub here: bool,
    pub to: Option<PathBuf>,
}

impl Archive {
    fn dir(&self) -> &Path {
        self.to.as_deref().or(self.src.parent()).unwrap_or(Path::new("/"))
    }

    /// The folder it comes out in, as it is at the click.
    pub fn target(self) -> (Archive, Target) {
        let target = Target::of(self.dir());
        (self, target)
    }
}

#[derive(Debug)]
pub enum ArchiveEvent {
    /// Archive `index` is out, into `into`; a compression's zip landed at `into`.
    Landed {
        index: usize,
        into: PathBuf,
        /// What Extract Here put into `into`, a folder that was there; else empty.
        put: Vec<PathBuf>,
        undo: ForUndo,
    },
    /// What an extraction or a compression left out, by path in the archive or the items' folder.
    /// Comes just before the [`ArchiveEvent::Landed`], if one comes.
    Left {
        index: usize,
        left: LeftOut,
    },
    /// A compression can't read an item and holds for a [`Decision`]; `text` is its box's.
    Unread {
        text: String,
    },
    /// Archive `index` failed; `text` says why, for the error box. `why` is the reason in it, of a
    /// job that goes on with the other archives.
    Failed {
        index: usize,
        text: String,
        why: Option<String>,
    },
    /// The drive could not take in all that landed on it; `text` says so. Comes after every
    /// [`ArchiveEvent::Landed`].
    Unflushed {
        text: String,
    },
    /// What landed on a drive without a journal before it was unplugged. Comes after every
    /// [`ArchiveEvent::Landed`]. `ntfs` for an NTFS drive.
    Unsure {
        paths: Vec<PathBuf>,
        ntfs: bool,
    },
    /// What failed tries left on a drive that was pulled out. Comes last. `ntfs` for an NTFS drive.
    Unfinished {
        paths: Vec<PathBuf>,
        ntfs: bool,
    },
    /// An encrypted zip: the job waits for a password ([`ArchiveJob::unlock`]).
    Locked {
        index: usize,
        ask: Ask,
    },
    /// Extract Here waits for what to do about the names taken ([`ArchiveJob::put_over`]).
    Taken(Taken),
    /// A Delete inside a zip deleted nothing, as Undo could not take it back: the host may ask to
    /// delete for good ([`crate::zipwrite::Keep::ForGood`]).
    Unkept {
        no_undo: crate::zipwrite::NoUndo,
    },
    /// A save into a zip wrote nothing, as the zip holds this, or no file, in place of what
    /// [`crate::archivecopy::ZipEntry::seen`] says.
    Changed {
        now: Option<crate::archivecopy::Sum>,
    },
    Finished,
}

/// The items of an archive, out in their hidden folder, and what holds their names in `dir`, for an
/// [`Asker`](crate::replace::Asker).
#[derive(Debug)]
pub struct Taken {
    pub items: Vec<PathBuf>,
    pub dir: PathBuf,
    pub found: Vec<Option<Found>>,
    /// [`Clashes::gone`].
    pub gone: BTreeSet<FileAt>,
}

/// What an archive or a write into a zip that landed leaves for Undo ([`ArchiveEvent::Landed`]).
#[derive(Debug)]
pub enum ForUndo {
    /// A copy, a save into a zip, or an item made that could not be read back.
    Nothing,
    /// The entry that takes back the folder or zip it made, or what it put into a folder or a zip.
    Entry(Box<Undoable>),
    /// No entry, though it rewrote the zip: the host explains that to the Deletes there
    /// ([`crate::undo::SharedUndo::explain`]).
    Rewrote(std::path::PathBuf, crate::undo::Rewrote),
    /// It deleted for good what it replaced, or changed a zip's password: Undo must not pass it.
    Barrier,
}

impl ForUndo {
    /// The entry of the folder or zip that the job made at `path` in `place`, read there as `landed`.
    pub(crate) fn made(
        path: PathBuf,
        landed: Option<crate::undo::Landed>,
        place: Target,
        label: Label,
    ) -> ForUndo {
        match landed {
            Some(_) => ForUndo::put(place, vec![Undoable::Landed(path, landed, label)], label),
            None => ForUndo::Nothing,
        }
    }

    fn put(place: Target, steps: Vec<Undoable>, label: Label) -> ForUndo {
        let about = About { label: Some(label), places: vec![place] };
        ForUndo::Entry(Box::new(Undoable::Batch(about, steps)))
    }
}

/// The folders a job lands things in, each opened before its first write there for the flush at the
/// end ([`crate::jobs::flush_at_end`]).
#[derive(Default)]
pub(crate) struct Flushes {
    open: Vec<Flush>,
    /// What landed on drives that were unplugged since.
    unsure: Vec<PathBuf>,
}

struct Flush {
    dir: PathBuf,
    opened: std::io::Result<std::fs::File>,
    /// See [`crate::ops::mounted`].
    mount: Option<String>,
    landed: Vec<PathBuf>,
}

impl Flush {
    fn unplugged(&self) -> bool {
        crate::ops::out_since(&self.dir, self.mount.as_deref())
    }
}

impl Flushes {
    pub(crate) fn before(&mut self, dir: &Path) {
        for old in self.open.extract_if(.., |f| f.dir == dir && f.unplugged()) {
            self.unsure.extend(old.landed);
        }
        if !self.open.iter().any(|f| f.dir == dir) {
            let (opened, mount) = (crate::jobs::open_for_flush(dir), crate::ops::mounted(dir));
            self.open.push(Flush { dir: dir.into(), opened, mount, landed: Vec::new() });
        }
    }

    pub(crate) fn landed(&mut self, dir: &Path, paths: &[PathBuf]) {
        let at = self.open.iter_mut().filter(|f| f.dir == dir);
        at.for_each(|f| f.landed.extend_from_slice(paths));
    }

    /// Waits until each drive holds what landed on it, and sends the first failure and what a drive
    /// may have lost as it was unplugged. A cancelled job waits for none.
    pub(crate) fn end(mut self, m: &Meter, send: &dyn Fn(ArchiveEvent) -> bool) {
        let mut unflushed = None;
        for f in self.open.into_iter().filter(|f| !f.landed.is_empty()) {
            let Flush { dir, opened, mount, landed } = f;
            let failed = (!m.cancelled())
                .then(|| crate::jobs::flush_at_end(m, &dir, opened, &|| {}))
                .flatten();
            match crate::ops::out_since(&dir, mount.as_deref()) {
                true => self.unsure.extend(landed),
                false => unflushed = unflushed.or(failed),
            }
        }
        if !self.unsure.is_empty() {
            let ntfs = crate::ops::on_ntfs(&self.unsure[0]);
            send(ArchiveEvent::Unsure { paths: self.unsure, ntfs });
        }
        if let Some(e) = unflushed {
            let text = tr!("put-unflushed", why = e.to_string());
            send(ArchiveEvent::Unflushed { text });
        }
    }
}

/// Why an extraction asks for a password ([`ArchiveEvent::Locked`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// It has none for the zip yet.
    First,
    /// The last one given does not open the zip.
    Wrong,
    /// The ones given open some files of the zip but not all of them, or one came out garbled.
    Another,
}

pub struct ArchiveJob {
    events: Receiver<ArchiveEvent>,
    meter: Arc<Meter>,
    finished: bool,
    given: Given,
}

/// The host's answer on its way to the job's thread.
#[derive(Default)]
struct Answer {
    key: Option<Key>,
    verdicts: Vec<Verdict>,
}

type Given = Arc<Mutex<Answer>>;

/// Why an archive did not come out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    Climbs(String),
    /// Why Reprise will not extract it.
    Refused(String),
    /// An encrypted zip, read with no password; once asked for, its box was cancelled.
    Locked,
    /// An encrypted zip the passwords given do not open whole.
    WrongKey,
    Tool(String),
    /// The drive, or the user's share of it, has no room left.
    Full(String),
    /// Extract Here stopped part way and could not move everything back.
    Kept(String),
    Cancelled,
}

impl Failure {
    fn of(e: &std::io::Error) -> Failure {
        let why = reprisekit::ioerr::why(e);
        match crate::progress::Cause::of(e) {
            crate::progress::Cause::Full => Failure::Full(why),
            _ => Failure::Tool(why),
        }
    }

    fn text(&self, name: &str) -> String {
        tr!("extract-failed", name = name, why = self.why())
    }

    pub(crate) fn why(&self) -> String {
        match self {
            Failure::Climbs(entry) => tr!("extract-climbs", entry = entry.as_str()),
            Failure::Tool(why)
            | Failure::Refused(why)
            | Failure::Full(why)
            | Failure::Kept(why) => why.clone(),
            Failure::Locked => tr!("archive-locked"),
            Failure::WrongKey => tr!("archive-wrong-key"),
            Failure::Cancelled => tr!("extract-cancelled"),
        }
    }
}

impl ArchiveJob {
    /// Lists every archive before the first comes out. A failed one holds the job for a
    /// [`Decision`]. A zip's password in `archives` goes before any it asks for.
    pub fn extract(
        items: Vec<(Archive, Target)>,
        archives: Listings,
        wake: impl Fn() + Send + 'static,
    ) -> ArchiveJob {
        ArchiveJob::extract_within(items, archives, Limits::of, wake)
    }

    /// [`ArchiveJob::extract`], `limits` saying how much each folder takes.
    pub(crate) fn extract_within(
        items: Vec<(Archive, Target)>,
        archives: Listings,
        limits: fn(&Path) -> Limits,
        wake: impl Fn() + Send + 'static,
    ) -> ArchiveJob {
        let meter = Arc::new(Meter::default());
        meter.ask_on_failure();
        let given = Given::default();
        let to_take = given.clone();
        let mut job = ArchiveJob::on_thread("reprisefs-extract", meter, wake, move |m, send| {
            run(&items, (&archives, &to_take), limits, m, send)
        });
        job.given = given;
        job
    }

    /// Each event sent wakes the host. A send returns false once the host dropped the job.
    pub(crate) fn on_thread(
        name: &str,
        meter: Arc<Meter>,
        wake: impl Fn() + Send + 'static,
        body: impl FnOnce(&Meter, &dyn Fn(ArchiveEvent) -> bool) + Send + 'static,
    ) -> ArchiveJob {
        let (tx, events) = mpsc::channel();
        let m = meter.clone();
        let failed = tx.clone();
        #[cfg(test)]
        let fs = crate::ops::FS_TYPE.get();
        #[cfg(test)]
        let flush_fault = crate::progress::FLUSH_FAULT.get();
        #[cfg(test)]
        let pulled = crate::places::PULLED.with_borrow(Clone::clone);
        let spawned = std::thread::Builder::new().name(name.into()).spawn(move || {
            #[cfg(test)]
            crate::ops::FS_TYPE.set(fs);
            #[cfg(test)]
            crate::progress::FLUSH_FAULT.set(flush_fault);
            #[cfg(test)]
            crate::places::PULLED.set(pulled);
            crate::ops::collect_left();
            body(&m, &|ev| {
                if matches!(ev, ArchiveEvent::Finished) {
                    let paths = crate::ops::settle_left(&m.cancel);
                    // The program can end with the event.
                    crate::ops::end_builds();
                    if !paths.is_empty() {
                        let ntfs = crate::ops::on_ntfs(&paths[0]);
                        let _ = tx.send(ArchiveEvent::Unfinished { paths, ntfs });
                    }
                }
                let sent = tx.send(ev).is_ok();
                wake();
                sent
            })
        });
        // A job with no thread ends with a failure, read at the host's next wake.
        if let Err(e) = spawned {
            log::error!("reprisefs: cannot spawn {name}: {e}");
            let text = tr!("job-no-thread", why = reprisekit::ioerr::why_ended(&e));
            let _ = failed.send(ArchiveEvent::Failed { index: 0, text, why: None });
        }
        ArchiveJob { events, meter, finished: false, given: Given::default() }
    }

    /// Answers `asked`'s [`ArchiveEvent::Locked`]; None, for a cancelled box, leaves the archive out.
    pub fn unlock(&self, key: Option<Key>, asked: Asked) {
        lock(&self.given).key = key;
        asked.answer(Decision::Retry);
    }

    /// Answers `asked`'s [`ArchiveEvent::Taken`], a verdict for each item. An item without one
    /// replaces nothing, and what stays out is named. Letting go of `asked` cancels the job.
    pub fn put_over(&self, verdicts: Vec<Verdict>, asked: Asked) {
        lock(&self.given).verdicts = verdicts;
        asked.answer(Decision::Retry);
    }

    /// For tests in other crates: a job whose poll reads `events`.
    #[doc(hidden)]
    pub fn replaying(events: Vec<ArchiveEvent>) -> ArchiveJob {
        let (tx, rx) = mpsc::channel();
        events.into_iter().for_each(|ev| drop(tx.send(ev)));
        ArchiveJob { events: rx, meter: Arc::default(), finished: false, given: Given::default() }
    }

    pub fn meter(&self) -> &Arc<Meter> {
        &self.meter
    }

    pub fn poll(&mut self) -> Vec<ArchiveEvent> {
        let mut out = Vec::new();
        while !self.finished {
            match self.events.try_recv() {
                Ok(ArchiveEvent::Finished) | Err(TryRecvError::Disconnected) => {
                    self.finished = true;
                    out.push(ArchiveEvent::Finished);
                }
                Ok(ev) => out.push(ev),
                Err(TryRecvError::Empty) => break,
            }
        }
        out
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// For a program quitting mid-job: waits up to `within` for the thread to remove what it made.
    pub fn stop_and_wait(&mut self, within: Duration) {
        if self.finished {
            return;
        }
        self.meter.cancel();
        let until = Instant::now() + within;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            match self.events.recv_timeout(left) {
                Ok(_) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    log::warn!("reprisefs: quit with a job still stopping");
                    break;
                }
            }
        }
        self.finished = true;
    }
}

/// So a paused job neither sleeps nor keeps its stopped bsdtar for good.
impl Drop for ArchiveJob {
    fn drop(&mut self) {
        if !self.finished {
            self.meter.cancel();
        }
    }
}

fn run(
    items: &[(Archive, Target)],
    passwords: (&Listings, &Given),
    limits: fn(&Path) -> Limits,
    m: &Meter,
    send: &dyn Fn(ArchiveEvent) -> bool,
) {
    let name = |a: &Archive| a.src.file_name().unwrap_or_default().to_owned();
    let mut lists: Vec<Result<Listed, Failure>> = Vec::new();
    let mut keys: Vec<Vec<Key>> = vec![Vec::new(); items.len()];
    let mut apart: Vec<Vec<Apart>> = vec![Vec::new(); items.len()];
    for (index, (a, _)) in items.iter().enumerate() {
        m.set_current(&name(a));
        let listed = list_unlocked((index, &a.src), &mut keys[index], passwords, m, send);
        if listed == Err(Failure::Cancelled) {
            send(ArchiveEvent::Finished);
            return;
        }
        if let Ok(l) = &listed {
            m.add_totals(measure(a, l));
        }
        lists.push(listed);
    }
    m.set_phase(Phase::Copying);
    let mut done = Totals::default();
    let mut index = 0;
    let mut again = false;
    let mut flushes = Flushes::default();
    let mut halves: Vec<Made> = Vec::new();
    while let Some((a, target)) = items.get(index) {
        if m.hold().is_err() {
            break;
        }
        m.set_at(index);
        m.set_current(&name(a));
        if std::mem::take(&mut again) && lists[index].is_err() {
            lists[index] = list_unlocked((index, &a.src), &mut keys[index], passwords, m, send);
            if let Ok(l) = &lists[index] {
                m.add_totals(measure(a, l));
            }
        }
        let dir = a.dir();
        flushes.before(dir);
        [Some(dir), a.src.parent()].into_iter().flatten().for_each(crate::ops::uses);
        let mut half = None;
        let ask = |taken| ask_taken(taken, passwords.1, m, send);
        let r = match &lists[index] {
            Ok(l) => loop {
                let mut failed = Vec::new();
                let on = (a, target, keys[index].as_slice(), apart[index].as_slice());
                match extract(on, &mut failed, &mut half, m, done, *l, (limits, &ask)) {
                    Err(Failure::WrongKey) if keys[index].len() < MOST_KEYS => {
                        match ask_key(index, Ask::Another, passwords.1, m, send) {
                            Ok(typed) => {
                                keys[index].push(typed);
                                go_apart(&mut apart[index], failed, keys[index].len() - 1);
                            }
                            Err(e) => break Err(e),
                        }
                    }
                    r => break r,
                }
            },
            Err(e) => Err(e.clone()),
        };
        let why = match &r {
            Err(e) => cause(e, a, lists[index].as_ref().ok(), limits),
            Ok(_) => Cause::Item,
        };
        // The folder's removal did not reach the drive.
        if !matches!(&r, Ok(Extracted { made: true, .. }))
            && (crate::places::drive_away(dir).is_some()
                || flushes.open.iter().any(|f| f.dir == dir && f.unplugged()))
        {
            halves.extend(half);
        }
        let ev = match r {
            Ok(Extracted { into, put, left, undo, .. }) => {
                let paths = if put.is_empty() { std::slice::from_ref(&into) } else { &put };
                flushes.landed(dir, paths);
                if !left.is_empty() && !send(ArchiveEvent::Left { index, left }) {
                    return;
                }
                Some(ArchiveEvent::Landed { index, into, put, undo })
            }
            Err(_) if m.cancelled() => break,
            Err(Failure::Locked) => None,
            Err(e) => {
                let e = match e {
                    Failure::Tool(why) | Failure::Refused(why) | Failure::Full(why) => {
                        Failure::Tool(unless_pulled(why, [dir, &a.src]))
                    }
                    e => e,
                };
                Some(ArchiveEvent::Failed {
                    index,
                    text: e.text(&name(a).to_string_lossy()),
                    why: Some(e.why()),
                })
            }
        };
        let failed = matches!(ev, Some(ArchiveEvent::Failed { .. }));
        if failed {
            m.ask(why);
        }
        if ev.is_some_and(|ev| !send(ev)) {
            return;
        }
        if failed {
            match m.decision() {
                Decision::Retry => {
                    again = true;
                    // The drive may be back under a new mount. An error may be about what landed.
                    flushes.open.retain(|f| f.dir != dir || !f.landed.is_empty());
                    continue;
                }
                Decision::Skip => {}
                Decision::Pending | Decision::Abort => break,
            }
        }
        if let Ok(l) = &lists[index] {
            done = done + measure(a, l);
            m.settle(done);
        }
        index += 1;
    }
    flushes.end(m, send);
    // Another folder can have the name by now, also the one that landed.
    let still = |(path, made): Made| {
        let there = crate::ops::born_at(&path).is_some_and(|b| crate::ops::made_at_once(b, made));
        (there || crate::ops::drive_gone(&path).is_some()).then_some(path)
    };
    let paths: Vec<PathBuf> = halves.into_iter().filter_map(still).collect();
    if !paths.is_empty() {
        let ntfs = crate::ops::on_ntfs(&paths[0]);
        send(ArchiveEvent::Unfinished { paths, ntfs });
    }
    send(ArchiveEvent::Finished);
}

/// `why` a job failed, or that a drive of `paths` was pulled out: to bsdtar an archive there ends
/// too early.
pub(crate) fn unless_pulled<'a>(why: String, paths: impl IntoIterator<Item = &'a Path>) -> String {
    let away = paths.into_iter().find_map(crate::ops::drive_gone);
    away.map_or(why, |e| reprisekit::ioerr::why(&e))
}

/// What `a`, listed as `l`, counts on the bar: a lone compressed file, whose size inside is not
/// known, by the bytes it takes.
fn measure(a: &Archive, l: &Listed) -> Totals {
    let lone = unpacker(a.src.file_name().unwrap_or_default()).is_some();
    Totals {
        bytes: match lone {
            true => std::fs::metadata(&a.src).map_or(0, |m| m.len()),
            false => l.bytes,
        },
        items: l.entries,
    }
}

/// The [`Cause`] of extracting `a` failing with `e`: by the folder it goes to, by the system's
/// error, and by the text of a tool's, which is all there is of one.
fn cause(e: &Failure, a: &Archive, listed: Option<&Listed>, limits: fn(&Path) -> Limits) -> Cause {
    let (Failure::Tool(why) | Failure::Refused(why) | Failure::Full(why)) = e else {
        return Cause::Item;
    };
    let Some(dir) = a.to.as_deref().or(a.src.parent()) else {
        return Cause::Item;
    };
    let full = ["No space left on device", "Disk quota exceeded"];
    if std::fs::symlink_metadata(dir).is_err() {
        Cause::Gone
    } else if !crate::ops::can_write(dir) {
        Cause::ReadOnly
    } else if matches!(e, Failure::Full(_))
        || full.iter().any(|f| why.contains(f))
        || listed.is_some_and(|l| l.bytes > limits(dir).bytes)
    {
        Cause::Full
    } else {
        Cause::Item
    }
}

/// The raw name, and the index of the only key that run is given.
type Apart = (Vec<u8>, usize);

/// Puts the entries `failed` apart with the key `k` alone, while their names fit on one bsdtar
/// command line; one whose path is no plain path or longer than a path may be stays with the rest.
fn go_apart(apart: &mut Vec<Apart>, failed: Vec<Vec<u8>>, k: usize) {
    let fits =
        |n: &[u8]| crate::archive::clean(n).is_some() && 2 * n.len() + 3 < libc::PATH_MAX as usize;
    apart.retain(|(n, _)| !failed.contains(n));
    apart.extend(failed.into_iter().filter(|n| fits(n)).map(|n| (n, k)));
    let mut bytes = 0usize;
    let most = crate::archive::batch_name_bytes();
    apart.retain(|(n, _)| {
        bytes = bytes.saturating_add(2 * n.len() + 3 + 8);
        bytes <= most
    });
}

/// [`list`], trying the window's own password on an encrypted zip and then asking the host for one
/// ([`ArchiveEvent::Locked`]) until one opens it, which `keys` keeps, or the host gives none.
fn list_unlocked(
    (index, archive): (usize, &Path),
    keys: &mut Vec<Key>,
    (archives, given): (&Listings, &Given),
    m: &Meter,
    send: &dyn Fn(ArchiveEvent) -> bool,
) -> Result<Listed, Failure> {
    let mut own = archives.key(archive);
    let mut ask = Ask::First;
    loop {
        match list(archive, !keys.is_empty(), m) {
            Err(Failure::Locked) => {}
            listed => return listed,
        }
        let (key, wrong) = match own.take() {
            Some(key) => (key, Ask::First),
            None => (ask_key(index, ask, given, m, send)?, Ask::Wrong),
        };
        match crate::archive::try_key(archive, &key, m) {
            Ok(true) => keys.push(key),
            Ok(false) => ask = wrong,
            Err(_) if m.cancelled() => return Err(Failure::Cancelled),
            Err(why) => return Err(Failure::Tool(why)),
        }
    }
}

/// [`Failure::Locked`] when the box was cancelled, [`Failure::Cancelled`] when the job ends.
fn ask_key(
    index: usize,
    ask: Ask,
    given: &Given,
    m: &Meter,
    send: &dyn Fn(ArchiveEvent) -> bool,
) -> Result<Key, Failure> {
    m.ask(Cause::Item);
    if !send(ArchiveEvent::Locked { index, ask }) {
        return Err(Failure::Cancelled);
    }
    let decided = m.decision();
    let typed = lock(given).key.take();
    if decided != Decision::Retry {
        return Err(Failure::Cancelled);
    }
    typed.ok_or(Failure::Locked)
}

/// Cancel at the box ends the whole job.
fn ask_taken(
    taken: Taken,
    given: &Given,
    m: &Meter,
    send: &dyn Fn(ArchiveEvent) -> bool,
) -> Result<Vec<Verdict>, Failure> {
    m.ask(Cause::Item);
    if !send(ArchiveEvent::Taken(taken)) || m.decision() != Decision::Retry {
        m.cancel();
        return Err(Failure::Cancelled);
    }
    Ok(std::mem::take(&mut lock(given).verdicts))
}

/// The listing of `archive`; an encrypted zip is [`Failure::Locked`] unless it is `keyed`.
fn list(archive: &Path, keyed: bool, m: &Meter) -> Result<Listed, Failure> {
    let name = archive.file_name().unwrap_or_default();
    // Its size shows only as it comes out, where [`unpack`] bounds it.
    if unpacker(name).is_some() {
        let file = folder_name(name);
        return Ok(Listed {
            entries: 1,
            longest: file.len(),
            hidden: file.as_bytes().starts_with(b"."),
            ..Listed::default()
        });
    }
    if !keyed && crate::archive::zip_encrypted(archive) {
        return Err(Failure::Locked);
    }
    let held = crate::archive::hold(archive).map_err(Failure::Tool)?;
    let budget = crate::archive::cpu_secs(crate::archive::held_bytes(&held));
    match listing((&held, &list_argv(&proc_path(held.as_fd()))), budget, m) {
        Err(Failure::Tool(why)) if crate::archive::locked(why.as_bytes()) => {
            Err(Failure::Refused(tr!("archive-locked")))
        }
        listed => listed,
    }
}

/// Refuses an entry that lands outside, and drains stderr on a thread so a chatty listing cannot
/// fill that pipe and stall.
fn listing(
    (archive, argv): (&std::fs::File, &[OsString]),
    cpu_secs: u64,
    m: &Meter,
) -> Result<Listed, Failure> {
    let mut child = spawn_with(argv, true, Fence::Read(Some(archive.as_fd())), |cmd| {
        // The dates in the C locale's three words.
        c_locale(cmd, "LC_TIME", std::env::var_os("LC_ALL"));
        crate::archive::limit(cmd, cpu_secs, None);
    })?;
    let out = child.stdout.take().ok_or_else(no_pipe)?;
    let mut err = child.stderr.take().ok_or_else(no_pipe)?;
    let drain = std::thread::spawn(move || tail(&mut err));
    let mut got = Listed::default();
    let mut climbs = None;
    let mut unread = false;
    let read = lines(&mut child, out, m, |line| {
        let Some((kind, size, rest)) = listed_line(line) else {
            unread = true;
            return true;
        };
        let cut = |sep: &[u8]| {
            (rest.windows(sep.len())).position(|w| w == sep).map_or(rest, |at| &rest[..at])
        };
        let entry = match kind {
            b'l' => cut(b" -> "),
            b'h' => cut(b" link to "),
            _ => rest,
        };
        if climbs_out(entry) {
            climbs = Some(String::from_utf8_lossy(entry).into_owned());
            return false;
        }
        got.entries += 1;
        got.bytes = got.bytes.saturating_add(size);
        got.longest = got.longest.max(path_len(kind, rest));
        let top = top_name(entry);
        got.hidden |= top.is_some_and(|n| n.starts_with(b"."));
        got.bin |= top == Some(b"bin".as_slice());
        true
    });
    let status = finish_status(child, &read);
    let stderr = drain.join().unwrap_or_default();
    if let Some(entry) = climbs {
        return Err(Failure::Climbs(entry));
    }
    match status? {
        s if s.success() && unread => Err(Failure::Tool(tr!("archive-unread"))),
        s if s.success() => Ok(got),
        s if crate::archive::ran_out(&s) => Err(Failure::Refused(tr!("extract-list-too-long"))),
        _ => Err(Failure::Tool(said(&stderr, &tr!("archive-unread")))),
    }
}

/// Unescaped: the name up to the last link separator, so a name holding one still counts in full,
/// and a hard link's target, which is a path under the folder too.
fn path_len(kind: u8, rest: &[u8]) -> usize {
    use crate::archive::unescape;
    let sep: &[u8] = match kind {
        b'l' => b" -> ",
        b'h' => b" link to ",
        _ => return unescape(rest).len(),
    };
    let Some(first) = rest.windows(sep.len()).position(|w| w == sep) else {
        return unescape(rest).len();
    };
    let last = rest.windows(sep.len()).rposition(|w| w == sep);
    let name = unescape(&rest[..last.unwrap_or(first)]).len();
    match kind {
        b'h' => name.max(unescape(&rest[first + sep.len()..]).len()),
        _ => name,
    }
}

/// Gives `cmd` the C locale in `category` alone. An `LC_ALL` of `all` would win over it, so its
/// character set, which names are read in, moves to `LC_CTYPE`.
fn c_locale(cmd: &mut Command, category: &str, all: Option<OsString>) {
    // An empty one counts as unset.
    if let Some(all) = all.filter(|all| !all.is_empty()) {
        cmd.env_remove("LC_ALL").env("LC_CTYPE", all);
    }
    cmd.env(category, "C");
}

/// Has `cmd` write the system's errors in English, which [`cause`] knows a full drive by.
fn english_errors(cmd: &mut Command) {
    c_locale(cmd, "LC_MESSAGES", std::env::var_os("LC_ALL"));
}

/// Type letter, size and rest (name, then link target) of a `bsdtar -tv --numeric-owner` line:
/// mode, links, uid, gid, size, a three-word date. A device's `major,minor` size holds no bytes.
fn listed_line(line: &[u8]) -> Option<(u8, u64, &[u8])> {
    let (words, rest) = crate::archive::line_words(line)?;
    let kind = *words[0].first()?;
    let size = match kind {
        b'c' | b'b' if words[4].contains(&b',') => 0,
        _ => std::str::from_utf8(words[4]).ok()?.parse().ok()?,
    };
    Some((kind, size, rest.strip_prefix(b" ")?))
}

fn top_name(entry: &[u8]) -> Option<&[u8]> {
    Path::new(OsStr::from_bytes(entry)).components().find_map(|c| match c {
        Component::Normal(n) => Some(n.as_bytes()),
        _ => None,
    })
}

/// For a hidden top-level entry, or a top-level `bin` in the home folder (docs/security.md).
fn kept_apart(listed: Listed, dir: &Path, home: Option<&Path>) -> bool {
    listed.hidden || listed.bin && home.is_some_and(|h| is_same_dir(dir, h))
}

fn is_same_dir(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => false,
    }
}

#[derive(Debug)]
struct Extracted {
    into: PathBuf,
    /// Whether it made `into`.
    made: bool,
    put: Vec<PathBuf>,
    /// The entries whose names Extract Here found taken, or another entry of the archive took.
    left: LeftOut,
    /// Of what it `put`.
    undo: ForUndo,
}

impl Extracted {
    /// At `path`, a name in `to`.
    fn made(to: &Held, path: &Path) -> Extracted {
        let name = path.file_name().unwrap_or_default();
        let into = to.shown.join(name);
        let landed = crate::undo::landed(&to.path().join(name));
        let undo = ForUndo::made(into.clone(), landed, to.target(), Label::Extract);
        Extracted { into, made: true, put: Vec::new(), left: LeftOut::default(), undo }
    }
}

/// Gets the answers about [`Taken`] from the host.
type AskTaken<'a> = dyn Fn(Taken) -> Result<Vec<Verdict>, Failure> + 'a;

/// The folder an extraction made to fill, and when.
type Made = (PathBuf, std::time::SystemTime);

/// The bar stands at `before`. Entries of `apart` come out with the one key each names; on
/// [`Failure::WrongKey`] `failed` holds those for the next key. Rules: docs/security.md.
fn extract(
    (a, target, keys, apart): (&Archive, &Target, &[Key], &[Apart]),
    failed: &mut Vec<Vec<u8>>,
    half: &mut Option<Made>,
    m: &Meter,
    before: Totals,
    listed: Listed,
    (limits, ask): (fn(&Path) -> Limits, &AskTaken),
) -> Result<Extracted, Failure> {
    let io = |e: std::io::Error| Failure::of(&e);
    let open = || target.open().map_err(|e| Failure::Tool(reprisekit::ioerr::why_ended(&e)));
    let to = open()?;
    let (dir, at) = (&*to.shown, &*to.path());
    // Of a path in `at`, the one it is known by.
    let shown = |path: &Path| dir.join(path.file_name().unwrap_or_default());
    limits(dir).admit(listed)?;
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let here = a.here && !kept_apart(listed, at, home.as_deref());
    let name = folder_name(a.src.file_name().unwrap_or_default());
    crate::ops::builds_in(at);
    let (into, made) = make_folder(at, &if here { staging(&name) } else { name.clone() })?;
    *half = crate::ops::born_at(&into).map(|born| (shown(&into), born));
    let mount = crate::ops::mounted(dir);
    // On a drive plugged in anew the path and the number can be those of a half folder.
    let remove = |into: &Path| {
        if crate::ops::mounted(dir) == mount {
            discard(into, made);
        }
    };
    let undo = |e: Failure| {
        remove(&into);
        e
    };
    // The walks after bsdtar go by full path; a listed path that cannot fit in one is refused here.
    if shown(&into).as_os_str().len() + 1 + listed.longest >= libc::PATH_MAX as usize {
        return Err(undo(Failure::Refused(tr!("extract-path-too-long"))));
    }
    #[cfg(test)]
    crate::testfs::dead::at("made", &into);
    let into_fd = crate::ops::at::c_path(&into)
        .and_then(|p| crate::ops::at::open_dir(crate::ops::at::cwd(), &p, false))
        .map(std::fs::File::from)
        .and_then(|fd| crate::ops::same_entry(&fd, made).map(|()| fd))
        .map_err(io)
        .map_err(undo)?;
    let fresh = &*proc_path(into_fd.as_fd());
    #[cfg(test)]
    crate::testfs::dead::at("filling", &into);
    if let Some(tool) = unpacker(a.src.file_name().unwrap_or_default()) {
        let file = fresh.join(&name);
        unpack(tool, &a.src, &file, limits(dir), (m, before)).map_err(undo)?;
        if !here {
            return Ok(Extracted::made(&to, &into));
        }
        let landed = set_apart(at, &file, &name, false).map_err(undo)?;
        remove(&into);
        return Ok(Extracted::made(&to, &landed));
    }
    let held = crate::archive::hold(&a.src).map_err(Failure::Tool).map_err(undo)?;
    let argv = extract_argv(&proc_path(held.as_fd()), fresh);
    let runs = runs(&argv, keys, apart);
    let encrypted = match keys.is_empty() {
        true => Vec::new(),
        false => crate::archive::zip_locked_names(&a.src).unwrap_or_default(),
    };
    let budget = crate::archive::held_bytes(&held).saturating_add(listed.bytes);
    // The runs share one CPU limit.
    let cpu = crate::archive::cpu_secs(budget);
    let mut cpu_spent = 0u64;
    // What bsdtar may write: the listed bytes, its stderr, and what that pipe still holds; the
    // runs before this one count what they wrote (`spent`).
    let said_bytes = std::cell::Cell::new(0u64);
    let spent = std::cell::Cell::new(0u64);
    let landed = std::cell::RefCell::new(Landed::default());
    let out = std::cell::Cell::new(Totals::default());
    let count = |done: Totals| {
        if out.replace(done) != done {
            m.settle(before + done);
        }
    };
    let mut first = None;
    let mut others = 0;
    let mut locked = false;
    let mut garbled = false;
    let mut ok = true;
    // A tar holds a file's newer copy after the older one, which is to land on it.
    let updates = suffix_of(a.src.file_name().unwrap_or_default())
        .is_some_and(|(suffix, _)| !matches!(suffix, ".zip" | ".7z"));
    // By hash, as a million names can take 4 GB.
    let (hasher, mut seen) = (RandomState::new(), HashSet::new());
    let mut replaced = LeftOut::default();
    for (argv, keys, alone) in &runs {
        let fence = Fence::Write(held.as_fd(), into_fd.as_fd());
        let mut child = spawn_keyed(argv, false, keys, fence, |cmd| {
            english_errors(cmd);
            crate::archive::limit(cmd, cpu.saturating_sub(cpu_spent).max(1), Some(listed.bytes));
        })
        .map_err(undo)?;
        let err = child.stderr.take().ok_or_else(no_pipe).map_err(undo)?;
        let pid = child.id();
        let past = std::cell::Cell::new(false);
        let stop = || {
            past.set(true);
            // SAFETY: `pid` is our own unreaped child, so the id names no other process.
            unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
        };
        let wrote = || io_count(pid, "wchar");
        let is_past = |w: u64| {
            let allowed =
                (listed.bytes).saturating_add(said_bytes.get()).saturating_add(WRITE_SLACK);
            spent.get().saturating_add(w) > allowed
        };
        // Without a write count as it starts (no /proc, or one that does not show it), each entry
        // bsdtar reports is measured once as it lands instead.
        let counted = wrote().is_some();
        let mut sampled: Option<std::time::Instant> = None;
        let mut named = Vec::new();
        let tick = |started: &[u8]| {
            let due = sampled.is_none_or(|s| s.elapsed() >= WRITES_EVERY);
            if !due || past.get() {
                return;
            }
            sampled = Some(std::time::Instant::now());
            if named != started {
                named = started.to_vec();
                if let Some(entry) = started.strip_prefix(b"x ") {
                    m.set_current(OsStr::from_bytes(without_asks(entry)));
                }
            }
            let now = wrote();
            if now.is_some_and(is_past) {
                stop();
            }
            let bytes = match now {
                Some(w) => (spent.get().saturating_add(w)).saturating_sub(said_bytes.get()),
                None => landed.borrow().bytes,
            };
            count(Totals { bytes: bytes.min(listed.bytes), ..out.get() });
        };
        let read = lines_ticking(
            &mut child,
            err,
            m,
            |line| {
                said_bytes.set(said_bytes.get() + line.len() as u64 + 1);
                match line.strip_prefix(b"x ") {
                    Some(entry) => {
                        let entry = without_asks(entry);
                        m.set_current(OsStr::from_bytes(entry));
                        let done = out.get();
                        count(Totals { items: done.items + 1, ..done });
                        // bsdtar ends an entry's line once it is written, with `: why` when that
                        // failed. A name holding `: ` is told apart by having landed.
                        let fails = entry.windows(2).any(|w| w == b": ");
                        let measured = !counted && !past.get();
                        let again = !updates && !seen.insert(hasher.hash_one(entry));
                        let stat = (fails || measured || again)
                            .then(|| landed_at(into_fd.as_fd(), entry).ok())
                            .flatten();
                        // The entry past the listing has landed whole, and so have those whose
                        // lines the pipe still holds: each under RLIMIT_FSIZE, which stops the one
                        // bsdtar is writing at the listing's total.
                        if let Some(st) = stat.as_ref().filter(|_| measured)
                            && landed.borrow_mut().add(st) > listed.bytes
                        {
                            stop();
                        }
                        if again
                            && stat.is_some_and(|st| st.st_mode & libc::S_IFMT != libc::S_IFDIR)
                            && let Some(path) =
                                crate::archive::clean(&crate::archive::unescape(entry))
                        {
                            replaced.add(path, Why::Failed(tr!("extract-same-name")));
                        }
                        if fails && stat.is_none() {
                            // Only a failed entry's line: a name that landed says nothing.
                            let name = failed_name(entry, &encrypted);
                            let entry_locked = crate::archive::locked(entry);
                            // An unencrypted entry garbled is a read error, not a wrong key.
                            let entry_garbled = name.is_some() && crate::archive::garbled(entry);
                            locked |= entry_locked;
                            garbled |= entry_garbled;
                            // A key that passed an entry's check and garbled it is tried on it
                            // first again, so it goes alone with the next key; and so does an
                            // entry its own key did not open.
                            if (entry_garbled || *alone && entry_locked)
                                && let Some(name) = name
                            {
                                failed.push(name.to_vec());
                            }
                            match first {
                                None => first = Some(entry.to_vec()),
                                Some(_) => others += 1,
                            }
                        }
                    }
                    None if !String::from_utf8_lossy(line).contains(DELAYED) => {
                        locked |= crate::archive::locked(line);
                        garbled |= crate::archive::garbled(line);
                        first.get_or_insert_with(|| line.to_vec());
                    }
                    None => {}
                }
                true
            },
            tick,
        );
        // The child is unreaped, so its count is still there when it ended between samples.
        if !past.get() && matches!(read, Ok(true)) && wrote().is_some_and(is_past) {
            past.set(true);
        }
        spent.set(spent.get().saturating_add(wrote().unwrap_or(0)));
        cpu_spent = cpu_spent.saturating_add(cpu_used(pid).unwrap_or(0));
        let status = finish_status(child, &read).map_err(undo)?;
        let wrote_too_much =
            std::os::unix::process::ExitStatusExt::signal(&status) == Some(libc::SIGXFSZ);
        if past.get() || wrote_too_much {
            return Err(undo(Failure::Refused(tr!("archive-more-than-listed"))));
        }
        if crate::archive::ran_out(&status) {
            return Err(undo(Failure::Refused(tr!("extract-too-long"))));
        }
        ok &= status.success();
    }
    if !ok && !keys.is_empty() && (locked || garbled) {
        return Err(undo(Failure::WrongKey));
    }
    failed.clear();
    if !ok && locked {
        return Err(undo(Failure::Refused(tr!("archive-locked"))));
    }
    if !ok {
        let why = and_others(said(&first.unwrap_or_default(), &tr!("archive-unread")), others);
        return Err(undo(Failure::Tool(why)));
    }
    let modes = open_up(fresh).map_err(io).map_err(undo)?;
    // What landed holds whatever the write count or the reported entries missed.
    let full = crate::ops::is_full(&into_fd);
    let bytes = landed_bytes(fresh, full).map_err(io).map_err(undo)?;
    if bytes > listed.bytes {
        return Err(undo(Failure::Refused(tr!("archive-more-than-listed"))));
    }
    // bsdtar closes its files without asking what became of them.
    if full && bytes < listed.bytes {
        return Err(undo(io(std::io::Error::from_raw_os_error(libc::ENOSPC))));
    }
    let reach = leads_out(fresh).map_err(io).map_err(undo)?;
    if let Some(entry) = reach.out {
        return Err(undo(Failure::Refused(tr!("extract-link-out", entry = entry))));
    }
    // By what landed too, as a harmful archive can have bsdtar list other names.
    let tops = crate::ops::entries_at(into_fd.as_fd()).map_err(io).map_err(undo)?;
    let landed = Listed {
        hidden: tops.iter().any(|(name, _)| name.to_bytes().starts_with(b".")),
        bin: tops.iter().any(|(name, _)| name.to_bytes() == b"bin"),
        ..listed
    };
    // Merged into `dir`, a link to nothing in the archive could name what `dir` already holds.
    if !here || reach.dangles || kept_apart(landed, at, home.as_deref()) {
        let into = match here {
            true => set_apart(at, &into, &name, true).map_err(undo)?,
            false => into.clone(),
        };
        if let Err(e) = set_modes(fresh, &modes, |_| true) {
            remove(&into);
            return Err(io(e));
        }
        return Ok(Extracted { left: replaced, ..Extracted::made(&to, &into) });
    }
    let mut items: Vec<PathBuf> = tops
        .iter()
        .map(|(name, _)| shown(&into).join(OsStr::from_bytes(name.to_bytes())))
        .collect();
    items.sort();
    let moves = || items.iter().map(|it| (it.as_path(), DropOp::Move));
    let found = crate::replace::clashes(moves().map(|(it, op)| (it, op, false)), dir);
    let Clashes { found, gone, bins } = Clashes::read(found, moves(), |_| dir.to_path_buf());
    let verdicts = match found.iter().all(Option::is_none) {
        true => Vec::new(),
        false => {
            let (items, dir) = (items.clone(), dir.to_path_buf());
            ask(Taken { items, dir, found, gone }).map_err(undo)?
        }
    };
    let answered = (items.iter().zip(verdicts))
        .filter(|(_, verdict)| *verdict != Verdict::Put)
        .filter_map(|(item, verdict)| Some((item.file_name()?.into(), verdict)))
        .collect();
    // Anew, as the question may have been open for long.
    let to = open().map_err(undo)?;
    let from = (into_fd.as_fd(), &*shown(&into));
    let merged = merge_into(from, &to, (answered, bins.as_deref()), m);
    if !matches!(merged, Err(Failure::Kept(_))) {
        remove(&into);
    }
    let Merged { mut steps, gone, mut left } = merged?;
    let moved: Vec<_> =
        steps.iter().filter_map(|step| step.takes()?.strip_prefix(dir).ok()).collect();
    let landed = |rel: &Path| moved.iter().any(|m| rel.starts_with(m));
    if let Err(e) = set_modes(&to.path(), &modes, landed) {
        log::warn!("reprisefs: cannot set the folder modes of {}: {e}", a.src.display());
    }
    left.absorb(Path::new(""), replaced);
    let tops = moved.iter().filter_map(|m| m.components().next());
    let mut put: Vec<_> = tops.map(|top| dir.join(top)).collect();
    put.dedup();
    #[cfg(test)]
    crate::testfs::dead::at("merged", dir);
    // After the modes, which Undo compares too.
    for step in &mut steps {
        if let Undoable::Landed(path, read, _) = step {
            *read = path.strip_prefix(dir).ok().and_then(|rel| read_landed(&to, rel));
        }
    }
    let undo = match steps.is_empty() {
        _ if gone => ForUndo::Barrier,
        true => ForUndo::Nothing,
        false => ForUndo::put(to.target(), steps, Label::Extract),
    };
    Ok(Extracted { into: dir.to_path_buf(), made: false, put, left, undo })
}

/// Only its owner reads `to` until it is whole and takes `src`'s permissions, less execute and what
/// its folder denies: a drive without modes shows every file as open to all.
fn unpack(
    tool: &str,
    src: &Path,
    to: &Path,
    limits: Limits,
    (m, before): (&Meter, Totals),
) -> Result<(), Failure> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    let io = |e: std::io::Error| Failure::of(&e);
    if crate::search::which(tool).is_none() {
        return Err(Failure::Tool(tr!("extract-no-tool", tool = tool)));
    }
    let from = std::fs::File::open(src).map_err(io)?;
    let meta = from.metadata().map_err(io)?;
    let date = meta.modified().map_err(io)?;
    let folder = to.parent().unwrap_or(to).metadata().map_err(io)?;
    let mut new = std::fs::File::options();
    let out = (new.write(true).create_new(true).mode(0o600).open(to)).map_err(io)?;
    let cpu = crate::archive::cpu_secs(meta.len().saturating_add(limits.bytes));
    let stdout = out.try_clone().map_err(io)?;
    let mut argv = vec![tool.into(), "-dc".into()];
    // A hole left at the end would pass the limit unwritten, and read as a failed write.
    if matches!(tool, "xz" | "zstd") {
        argv.push("--no-sparse".into());
    }
    // A thread per CPU can take more address space than `limit` gives.
    if tool == "xz" {
        argv.push("-T1".into());
    }
    let mut child = spawn_io(&argv, (from.into(), stdout.into()), Fence::Read(None), |cmd| {
        english_errors(cmd);
        crate::archive::limit(cmd, cpu, Some(limits.bytes))
    })?;
    let err = child.stderr.take().ok_or_else(no_pipe)?;
    let mut last = Vec::new();
    let each = |line: &[u8]| {
        if !line.is_empty() {
            last = line.to_vec();
        }
        true
    };
    let pid = child.id();
    let mut looked = Instant::now();
    let read = lines_ticking(&mut child, err, m, each, |_| {
        if looked.elapsed() < WRITES_EVERY {
            return;
        }
        looked = Instant::now();
        if let Some(read) = io_count(pid, "rchar") {
            let bytes = read.min(meta.len());
            m.settle(before + Totals { bytes, items: 0 });
        }
    });
    let status = finish_status(child, &read)?;
    if status.success() {
        crate::ops::written(&out).map_err(io)?;
        out.set_modified(date).map_err(io)?;
        // Refused where the file system holds no modes (FAT); the file is no more open than it was.
        let mode = meta.mode() & folder.mode() & 0o666;
        let _ = out.set_permissions(PermissionsExt::from_mode(mode));
        return crate::ops::close_written(out, to, false).map(drop).map_err(io);
    }
    if out.metadata().map_err(io)?.len() >= limits.bytes {
        return Err(Failure::Refused(tr!(
            "extract-lone-no-room",
            room = crate::props::short_size_floor(limits.bytes)
        )));
    }
    if crate::archive::ran_out(&status) {
        return Err(Failure::Refused(tr!("extract-too-long")));
    }
    Err(Failure::Tool(said(&last, &tr!("extract-tool-failed", tool = tool))))
}

/// One run of every entry but those `apart` names, then one per key `apart` names of its entries
/// alone, flagged as such.
fn runs<'a>(
    argv: &[OsString],
    keys: &'a [Key],
    apart: &[Apart],
) -> Vec<(Vec<OsString>, &'a [Key], bool)> {
    let mut all = argv.to_vec();
    // bsdtar matches a pattern against the path less its `./` and doubled slashes.
    let path = |name: &[u8]| crate::archive::clean(name).map(PathBuf::into_os_string);
    let apart: Vec<(OsString, usize)> = (apart.iter())
        .filter(|(_, k)| *k < keys.len())
        .filter_map(|(name, k)| Some((path(name)?, *k)))
        .collect();
    for (path, _) in &apart {
        all.extend(["--exclude".into(), crate::archive::excluding(path.as_bytes())]);
    }
    let mut runs = vec![(all, keys, false)];
    let mut by_key: std::collections::BTreeMap<usize, Vec<&[u8]>> = Default::default();
    for (path, k) in &apart {
        by_key.entry(*k).or_default().push(path.as_bytes());
    }
    for (k, names) in by_key {
        let mut alone = argv.to_vec();
        alone.extend(names.into_iter().map(crate::archive::member));
        runs.push((alone, std::slice::from_ref(&keys[k]), true));
    }
    runs
}

/// The name, among the zip's `encrypted` entries, that the failed `x` line `entry` reports: the
/// longest one it starts with, after bsdtar's escapes, before any asks for a password and `: `.
fn failed_name<'a>(entry: &[u8], encrypted: &'a [Vec<u8>]) -> Option<&'a [u8]> {
    let line = crate::archive::unescape(entry);
    let ends = |rest: &[u8]| {
        let mut rest = rest;
        while let Some(r) = rest.strip_prefix(ASK) {
            rest = r;
        }
        rest.starts_with(b": ")
    };
    (encrypted.iter())
        .filter(|n| line.strip_prefix(n.as_slice()).is_some_and(ends))
        .max_by_key(|n| n.len())
        .map(Vec::as_slice)
}

/// Gives every folder under `root` its owner's read, write and search bits, so the walk and the
/// move into place can enter and rename it, returning each changed one's mode for [`set_modes`].
fn open_up(root: &Path) -> std::io::Result<Vec<(PathBuf, libc::mode_t)>> {
    use crate::ops::at::{c_path, cwd, open_dir, stat_at};
    let mut changed = Vec::new();
    let top = std::rc::Rc::new(open_dir(cwd(), &c_path(root)?, true)?);
    // A folder still to list holds its parent's descriptor, so about one is open per level.
    let mut pending = Vec::new();
    let mut next = Some((top, PathBuf::new()));
    while let Some((fd, rel)) = next.take() {
        for (name, is_dir) in crate::ops::entries_at(fd.as_fd())? {
            if !is_dir {
                continue;
            }
            let mode = stat_at(fd.as_fd(), &name)?.st_mode & 0o7777;
            let sub = rel.join(OsStr::from_bytes(name.to_bytes()));
            if mode & 0o700 != 0o700 {
                // SAFETY: `name` is NUL-terminated and `fd` is an open folder.
                if unsafe { libc::fchmodat(fd.as_raw_fd(), name.as_ptr(), mode | 0o700, 0) } != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                changed.push((sub.clone(), mode));
            }
            pending.push((fd.clone(), name, sub));
        }
        if let Some((parent, name, rel)) = pending.pop() {
            next = Some((open_dir(parent.as_fd(), &name, false)?.into(), rel));
        }
    }
    Ok(changed)
}

/// Deepest first, so a folder closed to its owner is closed only once its children are set.
fn set_modes(
    root: &Path,
    modes: &[(PathBuf, libc::mode_t)],
    landed: impl Fn(&Path) -> bool,
) -> std::io::Result<()> {
    use crate::ops::at::{c_path, cwd, open_dir};
    let mut picked: Vec<_> = modes.iter().filter(|(rel, _)| landed(rel)).collect();
    picked.sort_by_key(|(rel, _)| std::cmp::Reverse(rel.components().count()));
    let base = open_dir(cwd(), &c_path(root)?, true)?;
    for (rel, mode) in picked {
        let at = steps(base.as_fd(), rel)?;
        // SAFETY: `at` is an open folder.
        if unsafe { libc::fchmod(at.as_raw_fd(), *mode) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Removes the folder an extraction made, while `folder` is still the one `made` names.
fn discard(folder: &Path, made: crate::undo::FileId) {
    if let Err(e) = crate::ops::remove_built(folder, Some(made)) {
        log::warn!("reprisefs: cannot remove {}: {e}", folder.display());
    }
}

/// To the first free `name`, `name (2)`... in `dir`.
fn set_apart(dir: &Path, from: &Path, name: &OsStr, folder: bool) -> Result<PathBuf, Failure> {
    use crate::ops::at::{c_name, c_path, cwd, open_dir, rename_free};
    let io = |e: std::io::Error| Failure::of(&e);
    let at = open_dir(cwd(), &c_path(dir).map_err(io)?, true).map_err(io)?;
    let held = c_path(from.parent().unwrap_or(dir)).map_err(io)?;
    let held = open_dir(cwd(), &held, true).map_err(io)?;
    let from = c_name(from.file_name().unwrap_or_default()).map_err(io)?;
    let ((), landed) = crate::ops::try_numbered(dir, name, folder, |to| {
        let to = c_name(to.file_name().unwrap_or_default())?;
        rename_free(held.as_fd(), &from, at.as_fd(), &to)
    })
    .map_err(io)?;
    Ok(landed)
}

/// Ends the name of a [`staging`] folder.
pub(crate) const STAGING: &str = ".extracting";

/// The hidden folder Extract Here fills before moving its entries into place.
fn staging(name: &OsStr) -> OsString {
    let mut s = OsString::from(".");
    s.push(name);
    s.push(STAGING);
    s
}

/// Where the entries under a folder just extracted into lead.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Reach {
    /// The first link that does not resolve beneath it, or file with a hard link from elsewhere or
    /// a set-id bit, which bsdtar never leaves.
    pub(crate) out: Option<String>,
    /// A link resolves to nothing in it.
    pub(crate) dangles: bool,
}

pub(crate) fn leads_out(root: &Path) -> std::io::Result<Reach> {
    use std::os::unix::fs::MetadataExt;
    let mut reach = Reach::default();
    let base = std::fs::File::open(root)?;
    let mut linked: std::collections::HashMap<(u64, u64), (u64, PathBuf)> = Default::default();
    let mut dirs = vec![PathBuf::new()];
    while let Some(rel) = dirs.pop() {
        for e in std::fs::read_dir(root.join(&rel))? {
            let e = e?;
            let (kind, rel) = (e.file_type()?, rel.join(e.file_name()));
            if kind.is_dir() {
                dirs.push(rel);
            } else if kind.is_symlink() {
                match resolves(&base, &rel)? {
                    Resolves::Beneath => {}
                    Resolves::Nothing => reach.dangles = true,
                    Resolves::Outside => {
                        reach.out = Some(rel.to_string_lossy().into_owned());
                        return Ok(reach);
                    }
                }
            } else if let Ok(meta) = e.metadata() {
                if meta.mode() & 0o6000 != 0 {
                    reach.out = Some(rel.to_string_lossy().into_owned());
                    return Ok(reach);
                }
                if meta.nlink() == 1 {
                    continue;
                }
                let seen = linked.entry((meta.dev(), meta.ino())).or_insert((0, rel));
                seen.0 += 1;
            }
        }
    }
    let out = linked.into_values().find(|(seen, path)| {
        std::fs::symlink_metadata(root.join(path)).is_ok_and(|m| m.nlink() > *seen)
    });
    reach.out = out.map(|(_, path)| path.to_string_lossy().into_owned());
    Ok(reach)
}

enum Resolves {
    Beneath,
    Nothing,
    Outside,
}

/// A link through a folder it cannot search counts as outside.
fn resolves(base: &std::fs::File, rel: &Path) -> std::io::Result<Resolves> {
    use crate::ops::at::{c_path, open_resolved};
    let e = match open_resolved(base.as_fd(), &c_path(rel)?, libc::O_PATH, libc::RESOLVE_BENEATH) {
        Ok(_) => return Ok(Resolves::Beneath),
        Err(e) => e,
    };
    match e.raw_os_error() {
        Some(libc::EXDEV | libc::EACCES) => Ok(Resolves::Outside),
        Some(libc::ENOENT | libc::ELOOP | libc::ENOTDIR) => Ok(Resolves::Nothing),
        _ => Err(e),
    }
}

/// The items of the archive that were asked about, by name.
type Answered = BTreeMap<PathBuf, Verdict>;

/// What went from the hidden folder into its target.
#[derive(Default)]
struct Merged {
    /// The [`Undoable::Landed`] of each item, after the [`Undoable::Binned`] of what it replaced.
    steps: Vec<Undoable>,
    /// [`crate::ops::Over::gone`].
    gone: bool,
    left: LeftOut,
}

fn read_landed(to: &Held, rel: &Path) -> Option<crate::undo::Landed> {
    let folder = to.folder(rel.parent()?).ok()?;
    crate::undo::landed(&proc_path(folder.as_fd()).join(rel.file_name()?))
}

/// The step of what landed at `rel`, still without its [`read_landed`].
fn unread(to: &Held, rel: &Path) -> Undoable {
    Undoable::Landed(to.shown.join(rel), None, Label::Extract)
}

/// A failure moves what landed back, or `Kept` says some stayed: what was asked about comes after
/// the last that can.
fn merge_into(
    (from_fd, from): (BorrowedFd, &Path),
    to: &Held,
    (answered, bins): (Answered, Option<&crate::trash::Bins>),
    m: &Meter,
) -> Result<Merged, Failure> {
    use crate::ops::at::rename_free;
    let (mut moved, mut left) = (Vec::new(), LeftOut::default());
    let top = Path::new("");
    let merged = merge_at(from_fd, to.as_fd(), top, &answered, (&mut moved, &mut left));
    let Err(why) = merged else {
        let steps = moved.iter().map(|rel| unread(to, rel)).collect();
        let mut merged = Merged { steps, gone: false, left };
        put_answered(from_fd, to, answered, bins, m, &mut merged);
        return Ok(merged);
    };
    let back = |rel: &Path| -> std::io::Result<()> {
        let parent = rel.parent().unwrap_or(Path::new(""));
        let name = crate::ops::at::c_name(rel.file_name().unwrap_or_default())?;
        let there = steps(to.as_fd(), parent)?;
        let here = steps(from_fd, parent)?;
        rename_free(there.as_fd(), &name, here.as_fd(), &name)
    };
    let mut stuck = false;
    for rel in moved.iter().rev() {
        if let Err(e) = back(rel) {
            log::warn!("reprisefs: cannot move {} back: {e}", rel.display());
            stuck = true;
        }
    }
    Err(match stuck {
        false => why,
        true => Failure::Kept(tr!(
            "extract-kept",
            why = why.why(),
            folder = crate::netshare::shown_path(from)
        )),
    })
}

fn put_answered(
    from_fd: BorrowedFd,
    to: &Held,
    answered: Answered,
    bins: Option<&crate::trash::Bins>,
    m: &Meter,
    merged: &mut Merged,
) {
    let why = |e: std::io::Error| Why::Failed(reprisekit::ioerr::why(&e));
    for (name, verdict) in answered {
        let over = match &verdict {
            Verdict::Skip => continue,
            Verdict::Replace(over) => Some(over),
            Verdict::Put | Verdict::Beside => None,
        };
        let there =
            std::fs::symlink_metadata(to.path().join(&name)).map(|meta| Seen::of_meta(&meta));
        let refused = match (over, there) {
            _ if m.hold().is_err() => Some(Why::Stopped),
            // FAT finds nothing on a drive that was pulled out.
            (Some(_), Err(e))
                if e.kind() != std::io::ErrorKind::NotFound
                    || crate::ops::drive_gone(&to.shown).is_some() =>
            {
                Some(why(e))
            }
            (Some(over), Ok(there)) if !over.seen.still_as(Some(there)) => Some(Why::Kept),
            _ => None,
        };
        let src = proc_path(from_fd).join(&name);
        // A link keeps its text, as what it names comes out of the archive with it.
        let says = std::fs::read_link(&src).ok();
        let put = || {
            crate::ops::put_in_until(
                &src,
                "",
                false,
                None,
                to,
                DropOp::Move,
                &[],
                &|_| None,
                over,
                bins,
                says.as_deref(),
                &m.cancel,
            )
        };
        let named = Box::new(move |_: &Path, e| (Decision::Skip, why(e)));
        let put = match refused {
            Some(why) => Err((why, Default::default())),
            None => crate::progress::asking_entries(Some(named), put)
                .map_err(|e| (Why::Failed(e.error.to_string()), e.over)),
        };
        let (over, whole) = match put {
            Ok(landing) => {
                merged.left.absorb(&name, landing.left);
                let whole = (!landing.over.merge).then(|| unread(to, landing.name.as_ref()));
                (landing.over, whole)
            }
            Err((why, over)) => {
                let why = match crate::ops::drive_gone(&to.shown) {
                    _ if m.cancelled() => Why::Stopped,
                    Some(e) => Why::Failed(reprisekit::ioerr::why(&e)),
                    None => why,
                };
                merged.left.add(name, why);
                (over, None)
            }
        };
        merged.gone |= over.gone;
        // Nothing can move back into the hidden folder.
        let steps = over.steps.into_iter().filter(|step| !matches!(step, Undoable::Emptied(..)));
        merged.steps.extend(steps.map(|step| {
            match step.takes().and_then(|at| at.strip_prefix(&to.shown).ok()) {
                Some(rel) => unread(to, rel),
                None => step,
            }
        }));
        merged.steps.extend(whole);
    }
}

/// Folder `rel` under `base`, each step opened without following a link.
pub(crate) fn steps(
    base: std::os::fd::BorrowedFd,
    rel: &Path,
) -> std::io::Result<std::os::fd::OwnedFd> {
    use crate::ops::at::{c_name, open_dir};
    let mut at = open_dir(base, c".", false)?;
    for part in rel.components() {
        at = open_dir(at.as_fd(), &c_name(part.as_os_str())?, false)?;
    }
    Ok(at)
}

/// [`merge_into`] of the folder at `rel`, never through a link. Leaves the items of `answered`; an
/// entry that fails is named by its path under the top ([`crate::ops::in_tree`]).
fn merge_at(
    from: std::os::fd::BorrowedFd,
    to: std::os::fd::BorrowedFd,
    rel: &Path,
    answered: &Answered,
    (moved, left): (&mut Vec<PathBuf>, &mut LeftOut),
) -> Result<(), Failure> {
    use crate::ops::at::{open_dir, rename_free};
    let io = |rel: &Path, e| Failure::of(&crate::ops::in_tree(rel, e));
    for (name, is_dir) in crate::ops::entries_at(from).map_err(|e| io(rel, e))? {
        let rel = rel.join(OsStr::from_bytes(name.to_bytes()));
        if answered.contains_key(&rel) {
            continue;
        }
        match rename_free(from, &name, to, &name) {
            Ok(()) => {
                moved.push(rel);
                continue;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(io(&rel, e)),
        }
        if !is_dir {
            left.add(rel, Why::Taken);
            continue;
        }
        let there = open_dir(to, &name, false).map_err(|_| {
            Failure::Refused(tr!("extract-not-a-folder", folder = rel.display().to_string()))
        })?;
        let here = open_dir(from, &name, false).map_err(|e| io(&rel, e))?;
        merge_at(here.as_fd(), there.as_fd(), &rel, answered, (&mut *moved, &mut *left))?;
    }
    Ok(())
}

/// The first free folder `name`, `name (2)`... made in `dir`, with its device and inode.
fn make_folder(dir: &Path, name: &OsStr) -> Result<(PathBuf, crate::undo::FileId), Failure> {
    use std::os::unix::fs::MetadataExt;
    let (m, path) = crate::ops::try_numbered(dir, name, true, |path| {
        std::fs::create_dir(path).and_then(|()| std::fs::symlink_metadata(path))
    })
    .map_err(|e| Failure::of(&e))?;
    Ok((path, (m.dev(), m.ino())))
}

pub(crate) fn no_pipe() -> Failure {
    Failure::Tool(tr!("extract-no-output"))
}

/// The bytes of a tool's stderr kept for [`said`], which reads only its last line.
const STDERR_TAIL: usize = 4096;

/// Reads `r` to its end, keeping only its last `cap` bytes.
pub(crate) fn tail(r: &mut impl Read) -> Vec<u8> {
    let mut kept = Vec::new();
    let mut buf = [0; 8192];
    loop {
        let n = match r.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        kept.extend_from_slice(&buf[..n]);
        if kept.len() > 2 * STDERR_TAIL {
            kept.drain(..kept.len() - STDERR_TAIL);
        }
    }
    kept.drain(..kept.len().saturating_sub(STDERR_TAIL));
    kept
}

/// The line bsdtar ends on after an error it went past, which says nothing of the error.
pub(crate) const DELAYED: &str = "Error exit delayed from previous errors";

/// How bsdtar says that a file is no archive. It takes a text of one word for a list of files.
const UNKNOWN: [&str; 2] = ["Unrecognized archive format", "in mtree specification"];

/// How bsdtar names an archive that it cannot open or read when [`proc_path`] gave it the name.
const HELD: &str = "'/proc/self/fd/";

/// How bsdtar, gzip, xz and zstd say that a file ends too early.
const CUT_OFF: [&str; 8] = [
    ": Truncated input file",
    ": Truncated tar archive",
    ": Truncated ZIP file",
    // Listing unpacks a zip only when the list at its end is missing; -5 is no more data.
    "bsdtar: ZIP decompression failed (-5)",
    // An xz file that ends before its data does.
    "Lzma library error:  No progress is possible",
    ": truncated ",
    "nexpected end of ",
    ": premature end",
];

/// Without its own name, or `fallback` when it said nothing. An unknown format, a file cut off and
/// one that does not open are worded here.
pub(crate) fn said(stderr: &[u8], fallback: &str) -> String {
    let text = String::from_utf8_lossy(stderr);
    let line =
        text.lines().rev().find(|l| !l.trim().is_empty() && !l.contains(DELAYED)).unwrap_or("");
    if CUT_OFF.iter().any(|c| line.contains(c)) {
        return tr!("archive-cut-off");
    }
    let line = line.strip_prefix("bsdtar: ").unwrap_or(line).trim();
    match line {
        "" => fallback.into(),
        l if UNKNOWN.iter().any(|u| l.contains(u)) => tr!("archive-unknown"),
        l if l.contains(HELD) => tr!("archive-missing"),
        l => l.to_string(),
    }
}

/// `why`, then how many `others` entries could not be extracted too.
fn and_others(why: String, others: usize) -> String {
    match others {
        0 => why,
        n => tr!("extract-and-others", why = why, others = n),
    }
}

/// What a child of [`spawn_io`] may reach by name; the descriptors it is given stay as they are.
#[derive(Clone, Copy)]
pub(crate) enum Fence<'a> {
    /// All that the person can, for one that packs files from anywhere.
    None,
    /// Programs and system files, and the archive that its command line names by the descriptor.
    Read(Option<BorrowedFd<'a>>),
    /// [`Fence::Read`] of the archive, and all but running programs in the folder that the command
    /// line names by its descriptor too.
    Write(BorrowedFd<'a>, BorrowedFd<'a>),
}

/// The calls that set a file's permissions, owner, dates or extended attributes.
const ATTRIBUTE_CALLS: &[libc::c_long] = &[
    #[cfg(target_arch = "x86_64")]
    libc::SYS_chmod,
    libc::SYS_fchmod,
    libc::SYS_fchmodat,
    libc::SYS_fchmodat2,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_chown,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_lchown,
    libc::SYS_fchown,
    libc::SYS_fchownat,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_utime,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_utimes,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_futimesat,
    libc::SYS_utimensat,
    libc::SYS_setxattr,
    libc::SYS_lsetxattr,
    libc::SYS_fsetxattr,
    libc::SYS_removexattr,
    libc::SYS_lremovexattr,
    libc::SYS_fremovexattr,
    // setxattrat, removexattrat and file_setattr, which libc does not name yet.
    463,
    466,
    469,
];

/// Keeps the program that `cmd` starts, and those it starts itself, to `fence`, with no network.
/// One in a folder outside `/usr` does not start: the exec goes on along `PATH`.
fn confine(cmd: &mut Command, fence: Fence) -> std::io::Result<()> {
    use repriseconfine::landlock::{
        self, ACCESS_FS_EXECUTE, ACCESS_FS_READ_DIR, ACCESS_FS_READ_FILE, ACCESS_FS_WRITE, Handled,
        Ruleset,
    };
    use std::os::unix::process::CommandExt;
    static ABI: LazyLock<i64> = LazyLock::new(|| {
        let abi = landlock::abi();
        if abi == 0 {
            log::warn!("reprisefs: the kernel has no Landlock, so archives are read unconfined");
        }
        abi
    });
    let (archive, into) = match fence {
        Fence::None => return Ok(()),
        Fence::Read(archive) => (archive, None),
        Fence::Write(archive, into) => (Some(archive), Some(into)),
    };
    for named in [archive, into].into_iter().flatten() {
        crate::subprocess::keep_open(cmd, named.as_raw_fd());
    }
    if *ABI == 0 {
        return Ok(());
    }
    let named = |path| crate::ops::at::open_at(crate::ops::at::cwd(), path, libc::O_PATH);
    let all = Handled::all(*ABI);
    let rules = Ruleset::new(all)?;
    let read = ACCESS_FS_READ_FILE | ACCESS_FS_READ_DIR;
    rules.add_rule(named(c"/usr")?, read | ACCESS_FS_EXECUTE)?;
    rules.add_rule(named(c"/etc")?, read)?;
    if let Some(archive) = archive {
        rules.add_rule(archive, ACCESS_FS_READ_FILE)?;
    }
    if let Some(into) = into {
        rules.add_rule(into, all.fs & (read | ACCESS_FS_WRITE))?;
    }
    // What Landlock has no rule for, or not on every kernel. One that left the group of the job
    // would outlive it.
    let mut calls =
        vec![libc::SYS_socket, libc::SYS_socketpair, libc::SYS_setsid, libc::SYS_setpgid];
    if into.is_none() {
        calls.extend(ATTRIBUTE_CALLS);
    }
    let filter = crate::thumbnailers::refused(&calls);
    // SAFETY: the hook makes three system calls and allocates nothing.
    unsafe {
        cmd.pre_exec(move || {
            repriseconfine::no_new_privs()?;
            rules.restrict_self()?;
            repriseconfine::seccomp::install(&filter)
        });
    }
    Ok(())
}

/// `path` replaces the `PATH` `argv` is looked up in.
pub(crate) fn spawn(
    argv: &[OsString],
    stdout: bool,
    path: Option<&OsStr>,
) -> Result<Child, Failure> {
    spawn_with(argv, stdout, Fence::None, |cmd| {
        if let Some(path) = path {
            cmd.env("PATH", path);
        }
    })
}

/// The child has no terminal, a stdin it cannot read, and dies with the thread that started it.
pub(crate) fn spawn_with(
    argv: &[OsString],
    stdout: bool,
    fence: Fence,
    env: impl FnOnce(&mut Command),
) -> Result<Child, Failure> {
    // bsdtar asks for an encrypted entry's passphrase on the terminal, else on stdin, and asks
    // again forever when stdin answers nothing. With no terminal and a stdin it cannot read,
    // it fails at once.
    let stdin = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/null")
        .map_or_else(|_| Stdio::null(), Stdio::from);
    let stdout = match stdout {
        true => Stdio::piped(),
        false => Stdio::null(),
    };
    spawn_io(argv, (stdin, stdout), fence, env)
}

/// What bsdtar asks for a password with when it has no terminal: on stderr, with no line break, at
/// the end of the `-v` line of the entry it reads.
const ASK: &[u8] = b"Enter passphrase:";

/// `name` without the asks for a password bsdtar wrote after it.
pub(crate) fn without_asks(mut name: &[u8]) -> &[u8] {
    while let Some(n) = name.strip_suffix(ASK) {
        name = n;
    }
    name
}

pub(crate) const MOST_KEYS: usize = 8;

/// [`spawn_with`], with `keys` written, one per line, into a pipe that is the child's stdin before
/// it starts. The pipe reads without blocking and the child holds a write end, so an ask past the
/// last key finds it empty and bsdtar stops. At a pipe's end it would read an empty key and ask
/// again forever. The pipe goes with the child.
pub(crate) fn spawn_keyed(
    argv: &[OsString],
    stdout: bool,
    keys: &[Key],
    fence: Fence,
    env: impl FnOnce(&mut Command),
) -> Result<Child, Failure> {
    if keys.is_empty() {
        return spawn_with(argv, stdout, fence, env);
    }
    let stdout = match stdout {
        true => Stdio::piped(),
        false => Stdio::null(),
    };
    spawn_keyed_io(argv, stdout, keys, fence, env)
}

/// [`spawn_keyed`] writing to `stdout`, with at least one key.
pub(crate) fn spawn_keyed_io(
    argv: &[OsString],
    stdout: Stdio,
    keys: &[Key],
    fence: Fence,
    env: impl FnOnce(&mut Command),
) -> Result<Child, Failure> {
    use std::io::Write;
    let tool = |e: std::io::Error| Failure::of(&e);
    let (read, mut write) = std::io::pipe().map_err(tool)?;
    // [`MOST_KEYS`] lines take up to 8 KiB. A pipe gets 64 KiB, or one page once the user's pipes
    // pass `pipe-user-pages-soft`: it asks for room, and the writes never block, failing instead
    // when the room is not given.
    // SAFETY: fcntl on a descriptor this function owns.
    unsafe { libc::fcntl(write.as_raw_fd(), libc::F_SETPIPE_SZ, 16 << 10) };
    // SAFETY: fcntl on a descriptor this function owns.
    if unsafe { libc::fcntl(write.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } == -1 {
        return Err(tool(std::io::Error::last_os_error()));
    }
    for key in keys.iter().take(MOST_KEYS) {
        write.write_all(&key.line()).map_err(tool)?;
    }
    let read = std::os::fd::OwnedFd::from(read);
    // SAFETY: fcntl on a descriptor this function owns.
    if unsafe { libc::fcntl(read.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } == -1 {
        return Err(tool(std::io::Error::last_os_error()));
    }
    // Above 2, so the child's stdio set-up cannot land on it.
    // SAFETY: fcntl duplicates a descriptor this function owns into a new one it then owns.
    let held = unsafe { libc::fcntl(write.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 3) };
    if held == -1 {
        return Err(tool(std::io::Error::last_os_error()));
    }
    // SAFETY: `held` is the new descriptor fcntl just returned.
    let held = unsafe { <std::os::fd::OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(held) };
    drop(write);
    let fd = held.as_raw_fd();
    spawn_io(argv, (Stdio::from(read), stdout), fence, |cmd| {
        env(cmd);
        crate::subprocess::keep_open(cmd, fd);
    })
}

/// [`spawn_with`] reading and writing the `(stdin, stdout)` given, stderr piped.
pub(crate) fn spawn_io(
    argv: &[OsString],
    (stdin, stdout): (Stdio, Stdio),
    fence: Fence,
    env: impl FnOnce(&mut Command),
) -> Result<Child, Failure> {
    use std::os::unix::process::CommandExt;
    let mut cmd = Command::new(&argv[0]);
    env(&mut cmd);
    // No terminal also means no terminal's signals, so the child dies with the thread that
    // started it instead.
    crate::subprocess::die_with_thread(&mut cmd);
    // SAFETY: setsid is async-signal-safe.
    unsafe {
        cmd.pre_exec(|| match libc::setsid() {
            -1 => Err(std::io::Error::last_os_error()),
            _ => Ok(()),
        });
    }
    confine(&mut cmd, fence).map_err(|e| Failure::of(&e))?;
    cmd.args(&argv[1..]).stdin(stdin).stdout(stdout);
    cmd.stderr(Stdio::piped());
    let child = cmd.spawn().map_err(|e| {
        let package = crate::sysinfo::family().pick("libarchive", "libarchive-tools");
        let why = reprisekit::ioerr::start_why(&e);
        Failure::Tool(tr!("extract-no-bsdtar", why = why, package = package))
    })?;
    #[cfg(test)]
    tests::spawned(&child);
    Ok(child)
}

/// The longest line [`lines`] takes: an output with a longer one is no listing.
const MAX_LINE: usize = 1 << 20;

/// Feeds each line of `out` to `each` until it ends, `each` says stop or `m` is cancelled
/// (`Ok(false)`). The child is stopped while `m` is paused.
pub(crate) fn lines(
    child: &mut Child,
    out: impl Read + AsFd,
    m: &Meter,
    each: impl FnMut(&[u8]) -> bool,
) -> std::io::Result<bool> {
    lines_ticking(child, out, m, each, |_| {})
}

/// [`lines`], calling `tick` with the start of the next line at least every [`SLICE`] while the
/// child is unreaped. A line past [`MAX_LINE`] is an error.
pub(crate) fn lines_ticking(
    child: &mut Child,
    out: impl Read + AsFd,
    m: &Meter,
    mut each: impl FnMut(&[u8]) -> bool,
    mut tick: impl FnMut(&[u8]),
) -> std::io::Result<bool> {
    let pending = std::cell::RefCell::new(Vec::new());
    let mut long = false;
    let read = chunks(
        child,
        out,
        m,
        |chunk| {
            let mut pending = pending.borrow_mut();
            pending.extend_from_slice(chunk);
            let mut start = 0;
            while let Some(nl) = pending[start..].iter().position(|&b| b == b'\n') {
                if !each(&pending[start..start + nl]) {
                    return false;
                }
                start += nl + 1;
            }
            pending.drain(..start);
            long = pending.len() > MAX_LINE;
            !long
        },
        || tick(&pending.borrow()),
    )?;
    if long {
        return Err(std::io::Error::other(tr!("archive-line-too-long")));
    }
    let last = pending.into_inner();
    Ok(read && (last.is_empty() || each(&last)))
}

/// How often [`writing`] looks at what a child has read; tests look at every tick.
const READS_EVERY: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 100 });

/// What bsdtar says when it cannot write its zip, whatever the reason.
const WRITE_ERROR: &str = "Write error";

/// Bytes an entry counts for on the bar beside its own, as bsdtar reads more of its own files than
/// many small ones hold.
const ENTRY_WEIGHS: u64 = 4 << 10;

/// The bar of a bsdtar that writes a zip.
#[derive(Clone, Copy)]
pub(crate) struct Written {
    /// The bytes counted before it starts.
    pub from: u64,
    pub total: Totals,
    /// It reads the packed zip, so what it has read falls short of the total.
    pub packed: bool,
}

/// Follows `child`, a bsdtar writing a zip with `-v`, by its stderr `err`, and gives the first error
/// it said. It writes an entry's name before the entry's data and ends that line after it, with the
/// error when it fails there, so the bar follows the bytes it has read. A look that finds no more
/// read moves nothing: a child stuck on a dead mount is a stall.
pub(crate) fn writing(
    child: &mut Child,
    err: std::process::ChildStderr,
    m: &Meter,
    Written { from, total, packed }: Written,
) -> (std::io::Result<bool>, Vec<u8>) {
    let pid = child.id();
    let items = std::cell::Cell::new(0u64);
    let read = std::cell::Cell::new(io_count(pid, "rchar"));
    let part = |of: u128, whole: u128| (u128::from(total.bytes) * of / whole.max(1)) as u64;
    let weigh = |bytes: u64, items: u64| u128::from(bytes) + u128::from(ENTRY_WEIGHS * items);
    let settle = || {
        let items = items.get();
        let share = part(items.into(), total.items.into());
        let bytes = match read.get() {
            Some(read) if packed => read.max(share),
            Some(read) => read,
            None => share,
        };
        let done = weigh(bytes.min(total.bytes), items);
        m.settle(Totals { items, bytes: from + part(done, weigh(total.bytes, total.items)) });
    };
    let look = || {
        let now = io_count(pid, "rchar");
        let more = now > read.get();
        if more {
            read.set(now);
            settle();
        }
        #[cfg(test)]
        tests::looked(more);
    };
    let name = |line: &[u8]| {
        let entry = line.strip_prefix(b"a ")?;
        m.set_current(OsStr::from_bytes(without_asks(entry)));
        Some(())
    };
    let mut first = None;
    let mut named = Vec::new();
    let mut looked = Instant::now();
    let ended = lines_ticking(
        child,
        err,
        m,
        |line| {
            let (line, said) = match line.windows(8).rposition(|w| w == b"bsdtar: ") {
                Some(at) if at > 0 => line.split_at(at),
                _ => (line, &b""[..]),
            };
            if !said.is_empty() {
                first.get_or_insert_with(|| said.to_vec());
            }
            if name(line).is_some() {
                items.set((items.get() + 1).min(total.items));
                settle();
            } else if !String::from_utf8_lossy(line).contains(DELAYED) {
                first.get_or_insert_with(|| line.to_vec());
            }
            true
        },
        |started| {
            if looked.elapsed() < READS_EVERY {
                return;
            }
            looked = Instant::now();
            if named != started {
                named = started.to_vec();
                name(started);
            }
            look();
        },
    );
    // Unreaped, it still has its count.
    look();
    (ended, first.unwrap_or_default())
}

/// `why`, what a bsdtar said that could not write a zip of up to `size` bytes in `dir`, or that
/// there is no room for it. Asked while what it wrote is still there.
pub(crate) fn unwritten(why: String, dir: &Path, size: u64) -> String {
    unwritten_with(why, Limits::of(dir).bytes, size)
}

fn unwritten_with(why: String, room: u64, size: u64) -> String {
    // A full drive can have some blocks left that no write gets.
    match why.contains(WRITE_ERROR) && room < 1 << 20 {
        true => tr!("archive-no-room", size = crate::props::short_size(size)),
        false => why,
    }
}

/// Whether a child that failed as `status`, saying `stderr`, only lost the one it wrote to.
pub(crate) fn cut_off(status: &std::process::ExitStatus, stderr: &[u8]) -> bool {
    use std::os::unix::process::ExitStatusExt;
    status.signal() == Some(libc::SIGPIPE) || said(stderr, "").contains(WRITE_ERROR)
}

/// `Ok(true)` at the end of `out`, `Ok(false)` once `each` says stop or `m` is cancelled. `tick`
/// runs at least every [`SLICE`]; the child is stopped while `m` is paused.
pub(crate) fn chunks(
    child: &mut Child,
    mut out: impl Read + AsFd,
    m: &Meter,
    mut each: impl FnMut(&[u8]) -> bool,
    mut tick: impl FnMut(),
) -> std::io::Result<bool> {
    let pid = child.id() as libc::pid_t;
    let mut stopped = false;
    let mut buf = vec![0u8; 64 * 1024];
    let read = loop {
        if m.cancelled() {
            break Ok(false);
        }
        if m.paused() != stopped {
            stopped = !stopped;
            let sig = if stopped { libc::SIGSTOP } else { libc::SIGCONT };
            // SAFETY: `pid` is our own unreaped child, so the id names no other process.
            unsafe { libc::kill(pid, sig) };
        }
        let ready = reprisebus::ready(&out, libc::POLLIN, Some(SLICE));
        tick();
        match ready {
            Ok(0) => continue,
            Ok(_) => {}
            Err(e) => break Err(e),
        }
        match out.read(&mut buf) {
            Ok(0) => break Ok(true),
            Ok(n) if !each(&buf[..n]) => break Ok(false),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => break Err(e),
        }
    };
    if stopped {
        // SAFETY: as above.
        unsafe { libc::kill(pid, libc::SIGCONT) };
    }
    read
}

/// Whether it exited cleanly. A child cut short is killed first and counts as cancelled.
pub(crate) fn finish(child: Child, read: &std::io::Result<bool>) -> Result<bool, Failure> {
    finish_status(child, read).map(|s| s.success())
}

/// [`finish`], with how the child ended.
pub(crate) fn finish_status(
    mut child: Child,
    read: &std::io::Result<bool>,
) -> Result<std::process::ExitStatus, Failure> {
    if !matches!(read, Ok(true)) {
        let _ = child.kill();
    }
    let status = crate::subprocess::wait_group(&mut child);
    match read {
        Err(e) => Err(Failure::of(e)),
        Ok(false) => Err(Failure::Cancelled),
        Ok(true) => status.map_err(|e| Failure::of(&e)),
    }
}

/// Each file counts once however many links it has, by what it gives when `read`. No link is
/// followed.
fn landed_bytes(root: &Path, read: bool) -> std::io::Result<u64> {
    use crate::ops::at::{c_path, cwd, open_dir, path_in, stat_at};
    let gone = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    let mut seen = std::collections::HashSet::new();
    let mut bytes = 0u64;
    // A folder still to list holds its parent's descriptor, so about one is open per level.
    let mut pending = Vec::new();
    let mut next = Some(std::rc::Rc::new(open_dir(cwd(), &c_path(root)?, true)?));
    while let Some(fd) = next.take() {
        for (name, _) in crate::ops::entries_at(fd.as_fd())? {
            let st = match stat_at(fd.as_fd(), &name) {
                Err(e) if gone(&e) => continue,
                st => st?,
            };
            match st.st_mode & libc::S_IFMT {
                libc::S_IFDIR => pending.push((fd.clone(), name)),
                libc::S_IFREG if st.st_nlink == 1 || seen.insert((st.st_dev, st.st_ino)) => {
                    bytes = bytes.saturating_add(match read {
                        true => crate::ops::read_back(&path_in(fd.as_fd(), &name))?,
                        false => st.st_size as u64,
                    });
                }
                _ => {}
            }
        }
        while let Some((parent, name)) = pending.pop() {
            match open_dir(parent.as_fd(), &name, false) {
                Err(e) if gone(&e) => {}
                fd => {
                    next = Some(fd?.into());
                    break;
                }
            }
        }
    }
    Ok(bytes)
}

/// Each file counts at the largest size it was seen at, however many links were reported.
#[derive(Default)]
struct Landed {
    sizes: std::collections::HashMap<(libc::dev_t, libc::ino_t), u64>,
    bytes: u64,
}

impl Landed {
    /// Counts the entry `st` and returns the total.
    fn add(&mut self, st: &libc::stat) -> u64 {
        let size = st.st_size as u64;
        if st.st_mode & libc::S_IFMT == libc::S_IFREG && size > 0 {
            let was = self.sizes.entry((st.st_dev, st.st_ino)).or_insert(0);
            self.bytes = self.bytes.saturating_add(size.saturating_sub(*was));
            *was = size.max(*was);
        }
        self.bytes
    }
}

/// Each step is opened without following a link, `O_PATH`, so like bsdtar it needs only search
/// permission on each folder.
fn landed_at(into: std::os::fd::BorrowedFd, entry: &[u8]) -> std::io::Result<libc::stat> {
    use crate::ops::at::{c_name, open_at, stat_at};
    let name = crate::archive::unescape(entry);
    let mut parts = Vec::new();
    for c in Path::new(OsStr::from_bytes(&name)).components() {
        match c {
            Component::Normal(part) => parts.push(c_name(part)?),
            Component::CurDir => {}
            _ => return Err(std::io::ErrorKind::InvalidInput.into()),
        }
    }
    let (leaf, steps) = parts.split_last().ok_or(std::io::ErrorKind::InvalidInput)?;
    let mut at: Option<std::os::fd::OwnedFd> = None;
    for step in steps {
        let dir = at.as_ref().map_or(into, |fd| fd.as_fd());
        let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW;
        at = Some(open_at(dir, step, flags)?);
    }
    stat_at(at.as_ref().map_or(into, |fd| fd.as_fd()), leaf)
}

#[cfg(test)]
thread_local! {
    /// The write counts a test lets this thread read before they go, as on a system without
    /// `/proc/<pid>/io`; `u32::MAX` never runs out.
    static IO_COUNTS_LEFT: std::cell::Cell<u32> = const { std::cell::Cell::new(u32::MAX) };
}

/// The whole seconds of CPU time the process `pid` has used, rounded up, from `/proc`.
fn cpu_used(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let mut fields = stat.get(stat.rfind(')')? + 1..)?.split_whitespace().skip(11);
    let user: u64 = fields.next()?.parse().ok()?;
    let system: u64 = fields.next()?.parse().ok()?;
    // SAFETY: sysconf only reads a limit.
    let tick = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).ok()?.max(1);
    Some((user + system).div_ceil(tick))
}

/// `field` is `rchar` or `wchar`; reaped children count too.
pub(crate) fn io_count(pid: u32, field: &str) -> Option<u64> {
    #[cfg(test)]
    match IO_COUNTS_LEFT.with(|c| c.get()) {
        0 => return None,
        u32::MAX => {}
        left => IO_COUNTS_LEFT.with(|c| c.set(left - 1)),
    }
    let io = std::fs::read_to_string(format!("/proc/{pid}/io")).ok()?;
    io.lines().find_map(|l| l.strip_prefix(field)?.strip_prefix(':'))?.trim().parse().ok()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::archive::tests::{Raw, SECRET_BY_PW, garbling_zip, raw_zip, two_password_zip};
    use crate::progress::{FLUSH_FAULT, FlushFault};
    use crate::replace::Step;
    use crate::testfs::dead;
    use reprisebus::testsession::TestDir as _;
    use reprisekit::controls::replacebox::Answer::{self, Cancel, KeepBoth, No, Yes};
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    type Look = Box<dyn FnMut(bool)>;

    thread_local! {
        /// Hears each look of this thread's [`writing`], and whether it stepped the meter.
        pub(crate) static LOOKED: std::cell::RefCell<Option<Look>> =
            const { std::cell::RefCell::new(None) };
        /// What `/proc` said of each child this thread started.
        static SPAWNED: std::cell::RefCell<Vec<String>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    pub(super) fn spawned(child: &Child) {
        let status = std::fs::read_to_string(format!("/proc/{}/status", child.id())).unwrap();
        SPAWNED.with_borrow_mut(|s| s.push(status));
    }

    pub(super) fn looked(more: bool) {
        LOOKED.with_borrow_mut(|l| {
            if let Some(l) = l {
                l(more);
            }
        });
    }

    #[test]
    fn a_packing_bsdtar_names_the_entry_under_way_and_gives_its_first_error() {
        let script = "printf 'a x\\na big.bin' >&2; read go; \
             printf 'bsdtar: Write error\\nbsdtar: Error exit delayed from previous errors.\\n' >&2";
        let argv = ["sh", "-c", script].map(OsString::from);
        let mut child =
            spawn_io(&argv, (Stdio::piped(), Stdio::null()), Fence::None, |_| {}).unwrap();
        let (err, go) = (child.stderr.take().unwrap(), child.stdin.take());
        let m = Arc::new(Meter::default());
        let waits = {
            let m = m.clone();
            std::thread::spawn(move || {
                let until = Instant::now() + Duration::from_secs(60);
                while m.snapshot().current != "big.bin" && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(5));
                }
                let at = m.snapshot();
                drop(go);
                at
            })
        };
        let bar = Written { from: 0, total: Totals { bytes: 0, items: 9 }, packed: false };
        let (read, first) = writing(&mut child, err, &m, bar);
        assert!(finish(child, &read).is_ok());
        let at = waits.join().unwrap();
        assert_eq!((at.current.as_str(), at.items), ("big.bin", 1));
        assert_eq!(first, b"bsdtar: Write error");
        assert_eq!(m.snapshot().items, 2);
    }

    #[test]
    fn the_bar_of_an_extraction_moves_and_names_a_file_while_it_comes_out() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        d.file("big.bin", vec![7; 4 << 20]);
        bsdtar(d, &["-cf", "whole.tar", "big.bin"]);
        let whole = std::fs::read(d.join("whole.tar")).unwrap();
        let src = d.join("a.tar");
        reprisebus::testbus::mkfifo(&src);
        let m = Arc::new(Meter::default());
        let half = {
            let (m, src) = (m.clone(), src.clone());
            std::thread::spawn(move || {
                let mut to = std::fs::OpenOptions::new().write(true).open(src).unwrap();
                let (first, rest) = whole.split_at(whole.len() / 2);
                to.write_all(first).unwrap();
                let until = Instant::now() + Duration::from_secs(60);
                let mut half = m.snapshot();
                while (half.bytes < 100 + (1 << 20) || half.current.is_empty())
                    && Instant::now() < until
                {
                    std::thread::sleep(Duration::from_millis(5));
                    half = m.snapshot();
                }
                to.write_all(rest).unwrap();
                half
            })
        };
        let a = Archive { src, here: false, to: None };
        let listed = Listed { entries: 1, bytes: 4 << 20, longest: 7, ..Listed::default() };
        let before = Totals { bytes: 100, items: 5 };
        let to = Target::of(a.dir());
        let on = (&a, &to, &[][..], &[][..]);
        let out =
            extract(on, &mut Vec::new(), &mut None, &m, before, listed, (Limits::of, &unasked));
        assert!(out.is_ok(), "{out:?}");
        let half = half.join().unwrap();
        assert_eq!((half.current.as_str(), half.items), ("big.bin", 5));
        assert!((100 + (1 << 20)..100 + (3 << 20)).contains(&half.bytes), "{half:?}");
        assert_eq!(m.snapshot().items, 6);
    }

    #[test]
    fn an_extraction_and_a_compression_end_once_the_drive_holds_what_landed() {
        let finished = |onto_a_drive, fault| {
            let t = tempfile::tempdir().unwrap();
            let d = t.path();
            d.file("a.txt", "a");
            std::fs::create_dir(d.join("packed")).unwrap();
            bsdtar(d, &["-cf", "packed/a.tar", "a.txt"]);
            crate::jobs::ONTO_A_DRIVE.set(Some(onto_a_drive));
            FLUSH_FAULT.set(fault);
            let mut ended = Vec::new();
            let archives =
                [false, true].map(|here| Archive { src: d.join("packed/a.tar"), here, to: None });
            for zips in [false, true] {
                let m = Meter::default();
                let got = std::cell::RefCell::new(Vec::new());
                let send = |ev| {
                    got.borrow_mut().push(ev);
                    true
                };
                match zips {
                    false => run(
                        &archives,
                        (&Listings::default(), &Given::default()),
                        Limits::of,
                        &m,
                        &send,
                    ),
                    true => crate::compress::tests::compressed(&d.join("a.txt"), &m, &send),
                }
                let told = got.into_inner().into_iter().find_map(|ev| match ev {
                    ArchiveEvent::Unflushed { text } => Some(text),
                    _ => None,
                });
                ended.push((m.phase(), told));
            }
            ended
        };
        let calm = finished(false, Some(FlushFault::Eio));
        assert_eq!(calm, vec![(Phase::Copying, None); 2], "an internal disk");
        assert_eq!(finished(true, None), vec![(Phase::Finishing, None); 2]);
        let said = "Some of the items may not have been written completely: \
                    The drive cannot be read or written";
        let failed = (Phase::Finishing, Some(said.to_string()));
        assert_eq!(finished(true, Some(FlushFault::Eio)), vec![failed; 2]);
    }

    #[test]
    fn a_retried_extraction_flushes_the_drive_put_back_in_and_still_what_landed_before() {
        crate::jobs::ONTO_A_DRIVE.set(Some(true));
        for landed_before in [false, true] {
            let t = tempfile::tempdir().unwrap();
            let d = t.path();
            d.file("a.txt", "a");
            bsdtar(d, &["-cf", "a.tar", "a.txt"]);
            let to = d.join("STICK");
            let archive = |name| Archive { src: d.join(name), here: false, to: Some(to.clone()) };
            let mut archives = vec![archive("a.tar")];
            if landed_before {
                std::fs::create_dir(&to).unwrap();
                archives.push(archive("missing.tar"));
                FLUSH_FAULT.set(Some(FlushFault::Eio));
            }
            let m = Meter::default();
            m.ask_on_failure();
            let got = std::cell::RefCell::new(Vec::new());
            let send = |ev| {
                let said = match ev {
                    ArchiveEvent::Failed { .. } => "failed",
                    ArchiveEvent::Landed { .. } => "landed",
                    ArchiveEvent::Unflushed { .. } => "unflushed",
                    _ => return true,
                };
                if said == "failed" {
                    let again = !got.borrow().contains(&said);
                    m.decide(if again { Decision::Retry } else { Decision::Skip });
                    let _ = std::fs::create_dir(&to);
                }
                got.borrow_mut().push(said);
                true
            };
            run(&archives, (&Listings::default(), &Given::default()), Limits::of, &m, &send);
            let want = match landed_before {
                false => &["failed", "landed"][..],
                true => &["landed", "failed", "failed", "unflushed"],
            };
            assert_eq!(got.into_inner(), want);
        }
    }

    #[test]
    fn nothing_stays_of_what_a_full_drive_cut_as_it_came_out_or_was_packed() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        d.file("a.txt", "a");
        bsdtar(d, &["-cf", "a.tar", "a.txt"]);
        lone(d, "b.txt.gz", "gzip", b"b");
        let got = std::cell::RefCell::new(Vec::new());
        let send = |ev| {
            if let ArchiveEvent::Failed { text, .. } = ev {
                got.borrow_mut().push(text);
            }
            true
        };
        crate::testfs::hiding(crate::progress::Hidden::Cut, 0, || {
            for (name, here) in
                [("a.tar", false), ("a.tar", true), ("b.txt.gz", false), ("b.txt.gz", true)]
            {
                let archive = [Archive { src: d.join(name), here, to: None }];
                let given = (&Listings::default(), &Given::default());
                run(&archive, given, Limits::of, &Meter::default(), &send);
            }
            crate::compress::tests::compressed(&d.join("a.txt"), &Meter::default(), &send);
        });
        let got = got.into_inner();
        assert_eq!(got.len(), 5);
        assert!(got.iter().all(|text| text.contains("The drive is full")), "{got:?}");
        assert_eq!(std::fs::read_dir(d).unwrap().count(), 3);
    }

    #[test]
    fn a_job_from_or_onto_a_drive_that_was_pulled_out_names_the_drive() {
        use crate::archive::{Scratch, copy_job};
        use crate::zipwrite::Keep;
        let t = tempfile::tempdir().unwrap();
        let (stick, home) = (t.folder("STICK"), t.folder("home"));
        t.file("big.bin", vec![7; 1 << 20]);
        bsdtar(t.path(), &["-cf", "whole.tar", "big.bin"]);
        bsdtar(&stick, &["-a", "-cf", "whole.zip", "-C", "..", "big.bin"]);
        let whole = std::fs::read(t.path().join("whole.tar")).unwrap();
        let cut = |dir: &Path| dir.file("a.tar", &whole[..whole.len() / 2]);
        let zip = stick.file("a.zip", "cut");
        let extract = |from: &Path, to: &Path| {
            let archive = Archive { src: cut(from), here: false, to: Some(to.into()) };
            ArchiveJob::extract(vec![archive.target()], Listings::default(), || {})
        };
        let copy = |from: &Path, to: &Path| {
            let to = (Scratch::beside(&Target::of(to)).unwrap(), Some(to.to_path_buf()));
            copy_job((cut(from), Listings::default()), vec!["big.bin".into()], to, None, || {})
        };
        let compress = || {
            let c = crate::compress::Compress {
                zip: stick.join("b.zip"),
                paths: vec![stick.join("gone")],
            };
            ArchiveJob::compress(c, || {})
        };
        let rename =
            || ArchiveJob::rename_in_zip(zip.clone(), "big.bin".into(), "new".into(), || {});
        let delete = || {
            let zip = stick.join("whole.zip");
            let keep = Keep::Copy(crate::undo::SharedUndo::default());
            ArchiveJob::delete_in_zip(zip, vec!["big.bin".into()], keep, || {})
        };
        let jobs: [(&str, &dyn Fn() -> ArchiveJob); 7] = [
            ("extract from", &|| extract(&stick, &home)),
            ("extract onto", &|| extract(&home, &stick)),
            ("copy from", &|| copy(&stick, &home)),
            ("copy onto", &|| copy(&home, &stick)),
            ("compress", &compress),
            ("rename", &rename),
            ("delete", &delete),
        ];
        let away = "the drive STICK is not connected";
        let mut wrong = Vec::new();
        for (name, start) in jobs {
            let said = [None, Some(stick.clone())].map(|pulled| {
                crate::places::PULLED.set(pulled);
                let mut job = start();
                crate::places::PULLED.set(None);
                let mut said = String::new();
                reprisebus::testbus::until("the job ends", || {
                    for ev in job.poll() {
                        match ev {
                            ArchiveEvent::Failed { text, .. } => {
                                job.meter().decide(Decision::Abort);
                                said += &text;
                            }
                            ArchiveEvent::Unkept { .. } => said += "a question",
                            _ => {}
                        }
                    }
                    job.is_finished()
                });
                said
            });
            if said[0].is_empty() || said.each_ref().map(|s| s.contains(away)) != [false, true] {
                wrong.push((name, said));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn an_extraction_to_a_drive_that_was_unplugged_names_what_landed_and_keeps_its_half() {
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        thread_local! {
            static LOOKS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        }
        // The second look at the room comes with the folder made.
        fn replugs(dir: &Path) -> Limits {
            LOOKS.set(LOOKS.get() + 1);
            if LOOKS.get() == 2 {
                crate::testfs::replug();
            }
            Limits::of(dir)
        }
        let stick = crate::testfs::stick();
        let (fat, ntfs) = (Some(libc::MSDOS_SUPER_MAGIC as u64), Some(0x7366_746e));
        let t = tempfile::tempdir().unwrap();
        t.file("a.txt", "a");
        t.file("cut.gz", b"\x1f\x8b\x08");
        bsdtar(t.path(), &["-cf", "a.tar", "a.txt"]);
        for (fs, first, last, limits, here) in [
            (fat, "a.tar", None, Limits::of as fn(&Path) -> Limits, false),
            (fat, "a.tar", Some("a.tar"), Limits::of, false),
            (None, "a.tar", None, Limits::of, false),
            (fat, "cut.gz", None, replugs, false),
            (ntfs, "a.tar", None, Limits::of, false),
            (ntfs, "cut.gz", None, replugs, false),
            (None, "cut.gz", None, replugs, false),
            (None, "a.tar", None, Limits::of, true),
            (fat, "cut.gz", None, replugs, true),
            (fat, "a.tar", None, Limits::of, true),
        ] {
            LOOKS.set(0);
            crate::testfs::sh("rm -rf /run/stick/*");
            crate::testfs::forget_jobs();
            crate::ops::FS_TYPE.set(fs);
            let (unsure, half) = (std::cell::RefCell::default(), std::cell::RefCell::default());
            let m = Meter::default();
            m.ask_on_failure();
            let send = |ev| {
                match ev {
                    ArchiveEvent::Failed { index, .. } => {
                        if index == 1 {
                            crate::testfs::replug();
                        }
                        m.decide(Decision::Skip);
                    }
                    ArchiveEvent::Unsure { paths, ntfs: said } => {
                        assert_eq!(said, fs == ntfs);
                        unsure.replace(paths);
                    }
                    ArchiveEvent::Unfinished { paths, ntfs: said } => {
                        assert_eq!(said, fs == ntfs);
                        half.replace(paths);
                    }
                    _ => {}
                }
                true
            };
            let archive =
                |name| Archive { src: t.path().join(name), here, to: Some(stick.clone()) };
            let archives = [Some(first), Some("missing.tar"), last];
            let archives: Vec<_> = archives.into_iter().flatten().map(archive).collect();
            run(&archives, (&Listings::default(), &Given::default()), limits, &m, &send);
            crate::ops::end_builds();
            crate::ops::FS_TYPE.set(None);
            let row = format!("{first} {fs:?} {here}");
            let named =
                |of, name| Vec::from_iter((fs.is_some() && first == of).then(|| stick.join(name)));
            let landed = named("a.tar", if here { "a.txt" } else { "a" });
            assert_eq!(
                (unsure.take(), half.take()),
                (landed, named("cut.gz", if here { ".cut.extracting" } else { "cut" })),
                "{row}"
            );
            assert_eq!(names_in(&stick).is_empty(), first == "cut.gz" && fs.is_none(), "{row}");
            assert_eq!(crate::testfs::keeps_a_later_original(&stick, fs), fs.is_some(), "{row}");
        }
    }

    #[test]
    fn an_extraction_to_a_drive_that_left_only_its_folder_there_names_it_and_the_half() {
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        // `/run`, which holds the folder, has little room.
        fn limits(dir: &Path) -> Limits {
            let bare = !crate::listing::is_mount_root(dir);
            Limits { entries: if bare { 0 } else { 9 }, ..Limits::of(dir) }
        }
        let stick = crate::testfs::stick();
        let t = tempfile::tempdir().unwrap();
        let src = t.file("cut.gz", b"\x1f\x8b\x08");
        let (said, half) = (std::cell::RefCell::new(Vec::new()), std::cell::RefCell::default());
        let m = Meter::default();
        m.ask_on_failure();
        let send = |ev| {
            match ev {
                ArchiveEvent::Failed { why, .. } => {
                    let first = said.borrow().is_empty();
                    if first {
                        crate::places::PULLED.set(None);
                        crate::testfs::sh("umount -l /run/media/u/STICK");
                    }
                    said.borrow_mut().extend(why);
                    m.decide(if first { Decision::Retry } else { Decision::Skip });
                }
                ArchiveEvent::Unfinished { paths, .. } => _ = half.replace(paths),
                _ => {}
            }
            true
        };
        let archive = [Archive { src, here: false, to: Some(stick.clone()) }];
        crate::places::PULLED.set(Some(stick.clone()));
        crate::ops::FS_TYPE.set(Some(libc::MSDOS_SUPER_MAGIC as u64));
        run(&archive, (&Listings::default(), &Given::default()), limits, &m, &send);
        crate::ops::FS_TYPE.set(None);
        assert_eq!(said.take(), ["the drive STICK is not connected"; 2]);
        assert_eq!(half.take(), [stick.join("cut")]);
    }

    #[test]
    fn a_half_folder_is_named_while_it_is_on_the_drive_put_back_in() {
        let (retry, skip, cancel) = (Decision::Retry, Decision::Skip, Decision::Abort);
        for (here, pulled, back, answer, named, there) in [
            (false, true, "half", retry, true, &["a", "a (2)"][..]),
            (true, true, "half", retry, true, &[".a.extracting", "a.txt"]),
            (false, true, "half", skip, true, &["a"]),
            (false, true, "nothing", skip, false, &[]),
            (false, true, "nothing", retry, false, &["a"]),
            (false, true, "another", retry, false, &["a", "a (2)"]),
            (false, false, "half", retry, false, &["a", "a (2)"]),
            (false, true, "still out", cancel, true, &[]),
            (false, true, "cancelled before the question", cancel, true, &[]),
        ] {
            let t = tempfile::tempdir().unwrap();
            t.file("a.txt", "a");
            bsdtar(t.path(), &["-cf", "a.tar", "a.txt"]);
            let (stick, out) = (t.folder("STICK"), t.path().join("out"));
            let half = stick.join(if here { ".a.extracting" } else { "a" });
            let went = (half.clone(), out.clone());
            let m = Arc::new(Meter::default());
            m.ask_on_failure();
            let stopped = m.clone();
            // The drive goes as the failed try removes its folder.
            crate::ops::LISTED.set(Some(Box::new(move |_| {
                std::fs::rename(&went.0, &went.1).unwrap();
                if back == "cancelled before the question" {
                    stopped.cancel();
                }
            })));
            crate::places::PULLED.set(pulled.then(|| stick.clone()));
            let got = std::cell::RefCell::new(Vec::new());
            let send = |ev| {
                match ev {
                    ArchiveEvent::Failed { .. } => {
                        crate::ops::LISTED.set(None);
                        if back != "still out" {
                            crate::places::PULLED.set(None);
                        }
                        FLUSH_FAULT.set(None);
                        let made = crate::ops::born_at(&out).unwrap();
                        reprisebus::testbus::until("a later folder is told apart", || {
                            made.elapsed().unwrap() > Duration::from_millis(50)
                        });
                        match back {
                            "half" => std::fs::rename(&out, &half).unwrap(),
                            "another" => std::fs::create_dir(&half).unwrap(),
                            _ => {}
                        }
                        m.decide(answer);
                    }
                    ArchiveEvent::Unfinished { paths, .. } => got.borrow_mut().extend(paths),
                    _ => {}
                }
                true
            };
            let archive = [Archive { src: t.path().join("a.tar"), here, to: Some(stick.clone()) }];
            let given = (&Listings::default(), &Given::default());
            crate::testfs::hiding(crate::progress::Hidden::Cut, 0, || {
                run(&archive, given, Limits::of, &m, &send);
            });
            crate::places::PULLED.set(None);
            assert_eq!(names_in(&stick), there, "{back} {answer:?}");
            assert_eq!(got.into_inner(), Vec::from_iter(named.then_some(half)), "{back} {pulled}");
        }
    }

    #[test]
    fn a_write_error_on_a_full_drive_is_said_as_no_room() {
        let size = crate::props::short_size(5 << 30);
        let no_room = format!("it takes {size}, and there is not that much room here.");
        for (said, room, want) in [
            (WRITE_ERROR, 0, no_room.as_str()),
            (WRITE_ERROR, 1 << 30, WRITE_ERROR),
            ("ZIP bad CRC", 0, "ZIP bad CRC"),
        ] {
            assert_eq!(unwritten_with(said.into(), room, 5 << 30), want);
        }
    }

    #[test]
    fn a_file_that_is_no_archive_or_is_cut_off_is_said_so_in_plain_words() {
        let stderr = b"bsdtar: Error opening archive: Unrecognized archive format\n\
            bsdtar: Error exit delayed from previous errors.\n";
        let word = b"bsdtar: Missing type keyword in mtree specification\n\
            bsdtar: Error exit delayed from previous errors.\n";
        for stderr in [&stderr[..], word] {
            assert_eq!(
                said(stderr, "nothing"),
                "it is not an archive that can be opened here, or it is damaged."
            );
        }
        // bsdtar 3.8.11, gzip 1.14, xz 5.8.5 and zstd 1.5.7.
        for line in [
            "bsdtar: Truncated input file (needed 300032 bytes, only 0 available)",
            "x a.bin: Truncated tar archive detected while reading data: Unknown error -1",
            "bsdtar: Error opening archive: truncated bzip2 input",
            "bsdtar: Truncated ZIP file header",
            "in/b.txt: Truncated ZIP file data: Unknown error 134",
            "bsdtar: ZIP decompression failed (-5)",
            "bsdtar: Error opening archive: Lzma library error:  No progress is possible",
            "gzip: stdin: unexpected end of file",
            "xz: (stdin): Unexpected end of input",
            "/*stdin*\\ : Read error (39) : premature end ",
        ] {
            assert_eq!(said(line.as_bytes(), "nothing"), tr!("archive-cut-off"), "{line}");
        }
        // The first part of a RAR and of a 7z, which are whole.
        for part in ["Truncated RAR5 archive: file continues in a subsequent volume", "Seek error"]
        {
            assert_eq!(said(format!("bsdtar: {part}\n").as_bytes(), "nothing"), part);
        }
        for gone in [
            "bsdtar: Error opening archive: Failed to open '/proc/self/fd/7'\n",
            "bsdtar: Error opening archive: Error reading '/proc/self/fd/7'\n",
            "x a.txt: Error reading '/proc/self/fd/7'\n",
        ] {
            assert_eq!(said(gone.as_bytes(), "nothing"), tr!("archive-missing"));
        }
        assert_eq!(said(b"bsdtar: a.txt: Not found\n", "nothing"), "a.txt: Not found");
        assert_eq!(said(b"", "nothing"), "nothing");
    }

    #[test]
    fn an_archive_refused_by_its_drive_is_told_from_a_broken_one() {
        let t = tempfile::tempdir().unwrap();
        let a = Archive { src: t.path().join("a.zip"), here: false, to: Some(t.path().join("to")) };
        let tool = |why: &str| Failure::Tool(why.into());
        let of = |e: &Failure, listed: Option<&Listed>| {
            cause(e, &a, listed, |_| Limits::from_free(1000, None))
        };
        assert_eq!(of(&tool("broken"), None), Cause::Gone);
        std::fs::create_dir(t.path().join("to")).unwrap();
        assert_eq!(of(&tool("broken"), None), Cause::Item);
        let big = Listed { bytes: 2000, ..Listed::default() };
        assert_eq!(of(&Failure::Refused("no room".into()), Some(&big)), Cause::Full);
        let write = "a.txt: Write failed: No space left on device";
        assert_eq!(of(&tool(write), None), Cause::Full);
        for errno in [libc::ENOSPC, libc::EDQUOT] {
            let e = || std::io::Error::from_raw_os_error(errno);
            assert_eq!(of(&Failure::of(&e()), None), Cause::Full, "{errno}");
            let named = crate::ops::in_tree(Path::new("sub/a"), e());
            assert_eq!(of(&Failure::of(&named), None), Cause::Full, "{errno}");
        }
        let denied = std::io::Error::from_raw_os_error(libc::EACCES);
        assert_eq!(of(&Failure::of(&denied), None), Cause::Item);
    }

    #[test]
    fn a_tool_run_with_c_messages_keeps_the_character_set_of_lc_all() {
        let envs = |all: Option<&str>| {
            let mut cmd = Command::new("bsdtar");
            c_locale(&mut cmd, "LC_MESSAGES", all.map(Into::into));
            let own = |s: &OsStr| s.to_string_lossy().into_owned();
            (cmd.get_envs().map(|(k, v)| (own(k), v.map(own)))).collect::<Vec<_>>()
        };
        let messages = ("LC_MESSAGES".to_string(), Some("C".to_string()));
        assert_eq!(envs(None), std::slice::from_ref(&messages));
        assert_eq!(
            envs(Some("de_DE.UTF-8")),
            [("LC_ALL".into(), None), ("LC_CTYPE".into(), Some("de_DE.UTF-8".into())), messages]
        );
    }

    fn bsdtar(dir: &Path, args: &[&str]) {
        let st = Command::new("bsdtar").current_dir(dir).args(args).status().expect("bsdtar runs");
        assert!(st.success(), "bsdtar {args:?}");
    }

    fn unasked(_: Taken) -> Result<Vec<Verdict>, Failure> {
        Ok(Vec::new())
    }

    fn run(
        items: &[Archive],
        passwords: (&Listings, &Given),
        limits: fn(&Path) -> Limits,
        m: &Meter,
        send: &dyn Fn(ArchiveEvent) -> bool,
    ) {
        let items: Vec<_> = items.iter().cloned().map(Archive::target).collect();
        super::run(&items, passwords, limits, m, send);
    }

    fn run_job(items: Vec<Archive>, pick: Decision) -> Vec<ArchiveEvent> {
        run_keyed(items, pick, &[])
    }

    /// [`run_job`], answering each [`ArchiveEvent::Locked`] with the next of `keys`, None for
    /// a box cancelled.
    fn run_keyed(items: Vec<Archive>, pick: Decision, keys: &[Option<&str>]) -> Vec<ArchiveEvent> {
        run_keyed_on(Listings::default(), items, pick, keys).0
    }

    /// [`run_keyed`] for a window with `archives`, with the job's meter as it ended.
    fn run_keyed_on(
        archives: Listings,
        items: Vec<Archive>,
        pick: Decision,
        keys: &[Option<&str>],
    ) -> (Vec<ArchiveEvent>, Arc<Meter>) {
        run_over(archives, items, pick, keys, &|_| Some(Vec::new()))
    }

    /// [`run_keyed_on`], answering each [`ArchiveEvent::Taken`] with `over`, None for its box
    /// closed.
    fn run_over(
        archives: Listings,
        items: Vec<Archive>,
        pick: Decision,
        keys: &[Option<&str>],
        over: &dyn Fn(Taken) -> Option<Vec<Verdict>>,
    ) -> (Vec<ArchiveEvent>, Arc<Meter>) {
        let (wtx, woke) = mpsc::channel();
        let items = items.into_iter().map(Archive::target).collect();
        let mut job = ArchiveJob::extract(items, archives, move || {
            let _ = wtx.send(());
        });
        let mut keys = keys.iter();
        let mut all = Vec::new();
        while !job.is_finished() {
            woke.recv_timeout(std::time::Duration::from_secs(30)).expect("a wake");
            for ev in job.poll() {
                match ev {
                    ArchiveEvent::Failed { .. } => job.meter().decide(pick),
                    ArchiveEvent::Locked { .. } => {
                        let typed = keys.next().expect("a password for each ask");
                        let key = typed.map(|k| Key::new(zeroize::Zeroizing::new(k.into())).ok());
                        let asked = Asked::new(job.meter().clone());
                        job.unlock(key.map(|k| k.expect("a key")), asked);
                    }
                    ArchiveEvent::Taken(taken) => {
                        let asked = Asked::new(job.meter().clone());
                        if let Some(verdicts) = over(taken) {
                            job.put_over(verdicts, asked);
                        }
                        continue;
                    }
                    _ => {}
                }
                all.push(ev);
            }
        }
        (all, job.meter().clone())
    }

    #[test]
    fn extract_asks_for_an_encrypted_zips_password_until_one_opens_it() {
        for how in ["zipcrypt", "aes256"] {
            let t = tempfile::tempdir().unwrap();
            let d = t.path();
            d.file("a.txt", "secret");
            let options = format!("zip:encryption={how}");
            let args = ["--options", &options, "--passphrase", "pw", "-a", "-cf", "locked.zip"];
            bsdtar(d, &[&args[..], &["a.txt"]].concat());
            std::fs::create_dir(d.join("out")).unwrap();
            let got = run_keyed(
                vec![Archive { src: d.join("locked.zip"), here: false, to: Some(d.join("out")) }],
                Decision::Abort,
                &[Some("nope"), Some("pw")],
            );
            assert!(
                matches!(
                    &got[..],
                    [
                        ArchiveEvent::Locked { index: 0, ask: Ask::First },
                        ArchiveEvent::Locked { index: 0, ask: Ask::Wrong },
                        ArchiveEvent::Landed { index: 0, .. },
                        ArchiveEvent::Finished,
                    ]
                ),
                "{how}: {got:?}"
            );
            let out = std::fs::read_to_string(d.join("out/locked/a.txt")).unwrap();
            assert_eq!(out, "secret", "{how}");
        }
    }

    #[test]
    fn extract_takes_the_windows_password_only_while_the_zip_is_the_one_it_opened() {
        for replaced in [false, true] {
            let t = tempfile::tempdir().unwrap();
            let d = t.path();
            let pack = |text: &str| {
                d.file("a.txt", text);
                let args = ["--options", "zip:encryption=aes256", "--passphrase", "pw"];
                bsdtar(d, &[&args[..], &["-a", "-cf", "locked.zip", "a.txt"]].concat());
            };
            pack("secret");
            let zip = d.join("locked.zip");
            let window = Listings::default();
            let key = Key::new(zeroize::Zeroizing::new("pw".into())).expect("a key");
            window.keep(
                crate::archive::check_key(&zip, key, &Default::default())
                    .unwrap()
                    .expect("it opens the zip"),
            );
            if replaced {
                pack("another secret");
            }
            let items = vec![Archive { src: zip, here: false, to: None }];
            let answers: &[_] = if replaced { &[None] } else { &[] };
            let (got, _) = run_keyed_on(window, items, Decision::Abort, answers);
            let asks = matches!(got[0], ArchiveEvent::Locked { ask: Ask::First, .. });
            assert_eq!((asks, d.join("locked/a.txt").exists()), (replaced, !replaced), "{got:?}");
        }
    }

    #[test]
    fn a_name_loses_the_asks_for_a_password_bsdtar_wrote_after_it() {
        assert_eq!(without_asks(b"a.txtEnter passphrase:Enter passphrase:"), b"a.txt");
        assert_eq!(without_asks(b"a.txt"), b"a.txt");
    }

    #[test]
    fn extract_names_an_encrypted_file_without_the_ask_for_its_password() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        d.file("a.txt", "secret");
        let args = ["--options", "zip:encryption=aes256", "--passphrase", "pw"];
        bsdtar(d, &[&args[..], &["-a", "-cf", "locked.zip", "a.txt"]].concat());
        std::fs::create_dir(d.join("out")).unwrap();
        let (got, m) = run_keyed_on(
            Listings::default(),
            vec![Archive { src: d.join("locked.zip"), here: false, to: Some(d.join("out")) }],
            Decision::Abort,
            &[Some("pw")],
        );
        assert!(matches!(got.last(), Some(ArchiveEvent::Finished)), "{got:?}");
        assert_eq!(m.snapshot().current, "a.txt");
    }

    #[test]
    fn a_file_garbled_by_the_first_password_comes_out_with_the_one_typed_for_it() {
        for (b, lands) in [("b.txt", "b.txt"), ("./b.txt", "b.txt"), ("a//b.txt", "a/b.txt")] {
            let t = tempfile::tempdir().unwrap();
            let zip = garbling_zip(t.path(), b);
            std::fs::create_dir(t.path().join("out")).unwrap();
            let got = run_keyed(
                vec![Archive { src: zip, here: false, to: Some(t.path().join("out")) }],
                Decision::Abort,
                &[Some("pw1"), Some("pw2"), None],
            );
            assert!(
                matches!(
                    &got[..],
                    [
                        ArchiveEvent::Locked { index: 0, ask: Ask::First },
                        ArchiveEvent::Locked { index: 0, ask: Ask::Another },
                        ArchiveEvent::Landed { index: 0, .. },
                        ArchiveEvent::Finished,
                    ]
                ),
                "{b}: {got:?}"
            );
            let read = |n: &str| std::fs::read_to_string(t.path().join("out/garbling").join(n));
            assert_eq!(
                (read("a.txt").unwrap(), read(lands).unwrap()),
                ("first".into(), "second".into()),
                "{b}"
            );
        }
    }

    #[test]
    fn a_child_counts_the_cpu_time_it_used() {
        let mut child = Command::new("sh")
            .args(["-c", "i=0; while [ $i -lt 400000 ]; do i=$((i+1)); done; sleep 30"])
            .spawn()
            .unwrap();
        reprisebus::testbus::until("the loop takes some CPU time", || {
            cpu_used(child.id()) != Some(0)
        });
        assert!(cpu_used(child.id()).is_some_and(|s| s >= 1));
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(cpu_used(u32::MAX), None);
    }

    #[test]
    fn a_name_that_is_no_plain_path_or_too_long_stays_with_the_rest() {
        let mut apart = Vec::new();
        let long = vec![b'a'; 4000];
        go_apart(&mut apart, vec![b"../x".to_vec(), long, b"./b.txt".to_vec()], 1);
        assert_eq!(apart, [(b"./b.txt".to_vec(), 1)]);
    }

    #[test]
    fn a_failed_line_names_the_encrypted_entry_it_reports() {
        let names = [b"a".to_vec(), b"a: b".to_vec(), b"c d".to_vec()];
        let name = |line: &[u8]| failed_name(line, &names);
        assert_eq!(name(b"a: ZIP bad CRC"), Some(&b"a"[..]));
        assert_eq!(name(b"a: bEnter passphrase:: ZIP bad CRC"), Some(&b"a: b"[..]));
        assert_eq!(name(b"c\\040d: Incorrect passphrase"), Some(&b"c d"[..]));
        assert_eq!(name(b"c d: Incorrect passphrase"), Some(&b"c d"[..]));
        assert_eq!(name(b"e: ZIP bad CRC"), None);
    }

    #[test]
    fn extract_asks_for_another_password_when_the_first_opens_only_some_files() {
        let t = tempfile::tempdir().unwrap();
        let zip = two_password_zip(t.path());
        std::fs::create_dir(t.path().join("out")).unwrap();
        let got = run_keyed(
            vec![Archive { src: zip, here: false, to: Some(t.path().join("out")) }],
            Decision::Abort,
            &[Some("pw1"), Some("pw2")],
        );
        assert!(
            matches!(
                &got[..],
                [
                    ArchiveEvent::Locked { index: 0, ask: Ask::First },
                    ArchiveEvent::Locked { index: 0, ask: Ask::Another },
                    ArchiveEvent::Landed { index: 0, .. },
                    ArchiveEvent::Finished,
                ]
            ),
            "{got:?}"
        );
        let read = |n: &str| std::fs::read_to_string(t.path().join("out/two").join(n)).unwrap();
        assert_eq!((read("a.txt"), read("b.txt")), ("first".into(), "second".into()));
    }

    #[test]
    fn a_garbled_unencrypted_file_with_the_right_password_is_a_read_error() {
        let t = tempfile::tempdir().unwrap();
        let files: [Raw; 2] = [
            (b"plain.txt", 0, b"", (b"plain text", b"plain test")),
            (b"secret.txt", 1, b"", SECRET_BY_PW),
        ];
        let zip = raw_zip((t.path(), "mixed.zip"), &files);
        std::fs::create_dir(t.path().join("out")).unwrap();
        let got = run_keyed(
            vec![Archive { src: zip, here: false, to: Some(t.path().join("out")) }],
            Decision::Abort,
            &[Some("pw"), None],
        );
        assert!(
            matches!(
                &got[..],
                [
                    ArchiveEvent::Locked { index: 0, ask: Ask::First },
                    ArchiveEvent::Failed { index: 0, .. },
                    ArchiveEvent::Finished,
                ]
            ),
            "{got:?}"
        );
    }

    fn no_landlock() -> bool {
        let none = repriseconfine::landlock::abi() == 0;
        if none {
            eprintln!("skipped: the kernel has no Landlock");
        }
        none
    }

    #[test]
    fn a_child_reads_the_archive_and_the_system_and_nothing_else_of_the_person() {
        if no_landlock() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        t.file("a.zip", "archive");
        t.file("secret", "secret");
        let heard = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = heard.local_addr().unwrap().port();
        let held = crate::archive::hold(&t.path().join("a.zip")).unwrap();
        std::fs::create_dir(t.path().join("into")).unwrap();
        let into = std::fs::File::open(t.path().join("into")).unwrap();
        // UDP, which no rule of Landlock's holds back.
        let script = "exec 2>&1; try() { \"$@\" >&$out && echo reached || echo refused; }
            exec {out}>&1; try cat \"$1\"; cd \"$2\"; try cat secret; try ls; try eval 'echo > new'
            try chmod 600 secret; try setsid true
            try mv into/there into/moved
            try eval \"echo sent > /dev/udp/127.0.0.1/$3\"";
        let ran = |fence| {
            t.file("into/there", "");
            let (at, dir) = (proc_path(held.as_fd()), t.path().as_os_str());
            let mut argv: Vec<OsString> = ["bash", "-c", script, "bash"].map(Into::into).into();
            argv.extend([at.into(), dir.into(), port.to_string().into()]);
            let mut child = spawn_with(&argv, true, fence, |cmd| {
                crate::subprocess::keep_open(cmd, held.as_raw_fd());
            })
            .unwrap();
            let mut out = String::new();
            child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
            assert!(child.wait().unwrap().success());
            let ends = |l: &&str| l.ends_with("reached") || l.ends_with("refused");
            out.lines().filter(ends).map(str::to_owned).collect::<Vec<_>>()
        };
        let (yes, no) = ("reached", "refused");
        assert_eq!(
            ran(Fence::None),
            ["archivereached", "secretreached", yes, yes, yes, yes, yes, yes]
        );
        let read = Fence::Read(Some(held.as_fd()));
        assert_eq!(ran(read), ["archivereached", no, no, no, no, no, no, no]);
        let write = Fence::Write(held.as_fd(), into.as_fd());
        assert_eq!(ran(write), ["archivereached", no, no, no, yes, no, yes, no]);
    }

    #[test]
    fn each_job_reads_an_archive_in_a_confined_child() {
        if no_landlock() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        t.file("a.txt", "hello");
        bsdtar(t.path(), &["-cf", "a.tar", "a.txt"]);
        let (tar, out) = (t.path().join("a.tar"), t.folder("out"));
        let gz = lone(t.path(), "b.txt.gz", "gzip", b"hello");
        let entries = crate::archive::list(&tar, &Meter::default()).unwrap();
        let key = Key::new(zeroize::Zeroizing::new("pw".into())).unwrap();
        let extracted = |src: &Path, m: &Meter| {
            let a = Archive { src: src.into(), here: false, to: Some(out.clone()) };
            let listed = Listed { entries: 1, bytes: 5, ..Listed::default() };
            let limits = |_: &Path| Limits::from_free(u64::MAX, None);
            drop(extract(
                (&a, &Target::of(a.dir()), &[], &[]),
                &mut Vec::new(),
                &mut None,
                m,
                Totals::default(),
                listed,
                (limits, &unasked),
            ));
        };
        type Job<'a> = (&'a str, &'a dyn Fn(&Meter));
        let jobs: [Job; 6] = [
            ("a folder's listing", &|m| drop(crate::archive::list(&tar, m))),
            ("Extract's listing", &|m| drop(list(&tar, false, m))),
            ("Extract", &|m| extracted(&tar, m)),
            ("a lone compressed file", &|m| extracted(&gz, m)),
            ("a copy", &|m| drop(crate::archive::copy_out((&tar, None), &entries[0], &out, m))),
            ("a password", &|m| drop(crate::archive::try_key(&tar, &key, m))),
        ];
        for (name, job) in jobs {
            SPAWNED.take();
            job(&Meter::default());
            let children = SPAWNED.take();
            assert!(!children.is_empty(), "{name}");
            for status in children {
                assert!(status.contains("\nNoNewPrivs:\t1\n"), "{name}: {status}");
            }
        }
    }

    #[test]
    fn a_program_outside_usr_is_passed_over_for_the_systems() {
        if no_landlock() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        reprisebus::testbus::script(t.path(), "bsdtar", "echo mine");
        let argv = ["bsdtar", "--version"].map(OsString::from);
        let path = format!("{}:/usr/bin", t.path().display());
        let mut child = spawn_with(&argv, true, Fence::Read(None), |cmd| {
            cmd.env("PATH", path);
        })
        .unwrap();
        let mut out = String::new();
        child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
        child.wait().unwrap();
        assert!(out.starts_with("bsdtar "), "{out}");
    }

    #[test]
    fn a_key_reaches_the_child_on_stdin_and_a_second_read_finds_it_empty() {
        let key = Key::new(zeroize::Zeroizing::new("pw".into())).unwrap();
        let argv = ["sh", "-c", "head -n 1; cat; echo \"cat $?\""].map(OsString::from);
        let mut child =
            spawn_keyed(&argv, true, std::slice::from_ref(&key), Fence::Read(None), |_| {})
                .unwrap();
        let mut out = String::new();
        child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
        child.wait().unwrap();
        assert_eq!(out, "pw\ncat 1\n", "the line, then a read that fails, not an end");
    }

    #[test]
    fn the_argv_lists_and_extracts_with_bsdtar_and_never_passes_p() {
        let (a, d) = (Path::new("/d/-x.zip"), Path::new("/d/-x"));
        assert_eq!(list_argv(a), ["bsdtar", "-tv", "--numeric-owner", "-f", "/d/-x.zip"]);
        assert_eq!(
            extract_argv(a, d),
            ["bsdtar", "-xv", "-f", "/d/-x.zip", "-C", "/d/-x"],
            "a name like an option is an option's argument"
        );
    }

    #[test]
    fn archives_are_extractable_and_a_lone_compressed_file_is_not() {
        for mime in [
            "application/zip",
            "application/x-7z-compressed",
            "application/x-compressed-tar",
            "application/x-zstd-compressed-tar",
        ] {
            assert!(is_archive(mime), "{mime}");
        }
        for mime in ["application/gzip", "application/x-xz", "application/zstd", "text/plain"] {
            assert!(!is_archive(mime), "{mime}");
        }
    }

    #[test]
    fn the_folder_drops_the_archive_suffix() {
        for (archive, folder) in [
            ("photos.zip", "photos"),
            ("src-1.2.tar.gz", "src-1.2"),
            ("Backup.TAR.XZ", "Backup"),
            ("a.tgz", "a"),
            ("set.7z", "set"),
            ("dump.tar.zst", "dump"),
            (".zip", ".zip"),
            ("plain", "plain"),
            ("notes.txt.gz", "notes.txt"),
            ("disk.img.XZ", "disk.img"),
        ] {
            assert_eq!(folder_name(OsStr::new(archive)), folder, "{archive}");
        }
    }

    #[test]
    fn a_lone_compressed_file_is_offered_extract_by_its_name() {
        let offered = |name: &str, mime| extractable(OsStr::new(name), mime);
        for name in ["notes.txt.gz", "disk.img.xz", "dump.zst", "log.BZ2"] {
            assert!(offered(name, None), "{name}");
        }
        assert!(offered("a.tar.gz", Some("application/x-compressed-tar")));
        for name in ["notes.txt", ".gz", "a.tar.gz"] {
            assert!(!offered(name, None), "{name}");
        }
    }

    #[test]
    fn extracting_needs_only_the_programs_of_the_files_picked() {
        let can = |names: &[&str], tool: &str| {
            can_extract_with(names.iter().map(OsStr::new), |t| t == tool)
        };
        assert!(can(&["notes.txt.gz"], "gzip"));
        assert!(!can(&["notes.txt.gz"], "bsdtar"));
        assert!(can(&["a.zip", "a.tar.gz"], "bsdtar"));
        assert!(!can(&["a.zip", "notes.txt.gz"], "bsdtar"));
    }

    #[test]
    fn each_program_is_looked_up_once_however_many_files_it_extracts() {
        let asked = std::cell::RefCell::new(Vec::new());
        let names = ["a.gz", "b.zip", "c.gz", "d.zip", "e.gz"].map(OsStr::new);
        assert!(can_extract_with(names, |t| {
            asked.borrow_mut().push(t.to_string());
            true
        }));
        assert_eq!(asked.into_inner(), ["bsdtar", "gzip"]);
    }

    /// `name` in `dir`: `text` through `tool`.
    fn lone(dir: &Path, name: &str, tool: &str, text: &[u8]) -> PathBuf {
        let path = dir.join(name);
        let mut child = Command::new(tool)
            .arg("-c")
            .stdin(Stdio::piped())
            .stdout(std::fs::File::create(&path).unwrap())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(text).unwrap();
        assert!(child.wait().unwrap().success());
        path
    }

    #[test]
    fn a_lone_compressed_file_comes_out_beside_it_or_in_its_folder_with_its_date() {
        let date = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        for (suffix, tool) in SUFFIXES.iter().filter_map(|(s, t)| Some((s, (*t)?))) {
            let t = tempfile::tempdir().unwrap();
            let src = lone(t.path(), &format!("notes.txt{suffix}"), tool, b"hello");
            let packed = std::fs::File::options().append(true).open(&src).unwrap();
            packed.set_modified(date).unwrap();
            only(&src, true);
            only(&src, false);
            for out in ["notes.txt", "notes.txt (2)/notes.txt"] {
                let out = t.path().join(out);
                assert_eq!(std::fs::read(&out).unwrap(), b"hello", "{}", out.display());
                let modified = out.metadata().unwrap().modified().unwrap();
                assert_eq!(modified, date, "{}", out.display());
            }
            assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 3, "{tool}");
        }
    }

    #[test]
    fn a_lone_compressed_file_lands_beside_a_file_of_its_name_and_undo_takes_it_back() {
        let t = tempfile::tempdir().unwrap();
        let src = lone(t.path(), "notes.txt.gz", "gzip", b"new");
        t.file("notes.txt", "old");
        let events = only(&src, true);
        let landed = t.path().join("notes (2).txt");
        let [ArchiveEvent::Landed { into, undo: ForUndo::Entry(u), .. }, ArchiveEvent::Finished] =
            events.as_slice()
        else {
            panic!("{events:?}");
        };
        assert_eq!((into, u.landed_copies()), (&landed, vec![landed.as_path()]));
        assert_eq!(std::fs::read(&landed).unwrap(), b"new");
        assert_eq!(std::fs::read(t.path().join("notes.txt")).unwrap(), b"old");
        assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 3);
    }

    #[test]
    fn a_lone_compressed_file_comes_out_as_private_as_it_was() {
        for (packed, out) in [(0o600, 0o600), (0o640, 0o640), (0o755, 0o644)] {
            let t = tempfile::tempdir().unwrap();
            let src = lone(t.path(), "dump.sql.gz", "gzip", b"hello");
            std::fs::set_permissions(&src, PermissionsExt::from_mode(packed)).unwrap();
            only(&src, true);
            let meta = t.path().join("dump.sql").metadata().unwrap();
            assert_eq!(meta.permissions().mode() & 0o7777, out, "{packed:o}");
        }
    }

    #[test]
    fn a_lone_compressed_file_open_to_all_comes_out_no_more_open_than_its_new_folder() {
        for (folder, out) in [(0o755, 0o644), (0o700, 0o600)] {
            let t = tempfile::tempdir().unwrap();
            let src = lone(t.path(), "dump.sql.gz", "gzip", b"hello");
            std::fs::set_permissions(&src, PermissionsExt::from_mode(0o777)).unwrap();
            let into = t.folder("into");
            std::fs::set_permissions(&into, PermissionsExt::from_mode(folder)).unwrap();
            let to = into.join("dump.sql");
            let limits = Limits::from_free(1 << 20, None);
            unpack("gzip", &src, &to, limits, (&Meter::default(), Totals::default())).unwrap();
            let mode = to.metadata().unwrap().permissions().mode();
            assert_eq!(mode & 0o7777, out, "{folder:o}");
        }
    }

    #[test]
    fn extract_here_puts_a_hidden_lone_file_in_a_new_folder() {
        let t = tempfile::tempdir().unwrap();
        let src = lone(t.path(), ".profile.gz", "gzip", b"hello");
        only(&src, true);
        let out = t.path().join(".profile/.profile");
        assert_eq!(std::fs::read(out).unwrap(), b"hello");
    }

    #[test]
    fn a_file_that_is_not_compressed_as_named_fails_and_leaves_nothing() {
        let t = tempfile::tempdir().unwrap();
        let src = t.file("bad.gz", "not compressed");
        let events = only(&src, true);
        let [ArchiveEvent::Failed { text, .. }, ..] = events.as_slice() else {
            panic!("{events:?}");
        };
        assert!(text.contains("not in gzip format"), "{text}");
        assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_lone_compressed_file_that_outgrows_the_free_share_is_stopped() {
        let t = tempfile::tempdir().unwrap();
        for (suffix, tool) in SUFFIXES.iter().filter_map(|(s, t)| Some((s, (*t)?))) {
            let src = lone(t.path(), &format!("big{suffix}"), tool, &[0; 4 << 20]);
            let to = t.path().join(tool);
            let limits = Limits { bytes: 1 << 20, entries: 1 };
            let r = unpack(tool, &src, &to, limits, (&Meter::default(), Totals::default()));
            let Err(Failure::Refused(why)) = r else {
                panic!("{tool}: {r:?}");
            };
            assert!(why.contains("1.00 MB"), "{why}");
            let meta = to.metadata().unwrap();
            assert!(meta.len() <= limits.bytes, "{tool}");
            let mode = std::os::unix::fs::MetadataExt::mode(&meta);
            assert_eq!(mode & 0o777, 0o600, "{tool}: private until it is whole");
        }
    }

    #[test]
    fn an_extraction_writing_past_its_listing_is_stopped_and_leaves_nothing() {
        let room = |_: &Path| Limits::from_free(u64::MAX, None);
        // One file over the listing's total, and files each under it that pass it together, with
        // the write count read, without it, and with one read only as bsdtar starts.
        let cases = [(1u64, 8usize << 20, 1000u64), (8, 1 << 20, 3 << 20)];
        for (counts, (files, size, listed)) in
            [u32::MAX, 0, 1].into_iter().flat_map(|c| cases.map(|case| (c, case)))
        {
            IO_COUNTS_LEFT.with(|c| c.set(counts));
            let t = tempfile::tempdir().unwrap();
            let src = t.folder("src");
            let names: Vec<String> = (0..files).map(|i| format!("f{i}")).collect();
            for n in &names {
                std::fs::write(src.join(n), vec![b'x'; size]).unwrap();
            }
            let tar = t.path().join("p.tar.gz");
            let mut args = vec!["-czf", tar.to_str().unwrap()];
            args.extend(names.iter().map(String::as_str));
            bsdtar(&src, &args);
            let out = t.folder("out");
            let a = Archive { src: tar, here: false, to: Some(out.clone()) };
            let lying = Listed { entries: files, bytes: listed, ..Listed::default() };
            assert_eq!(
                extract(
                    (&a, &Target::of(a.dir()), &[], &[]),
                    &mut Vec::new(),
                    &mut None,
                    &Meter::default(),
                    Totals::default(),
                    lying,
                    (room, &unasked)
                )
                .map(drop),
                Err(Failure::Refused("it holds more than its listing says.".into())),
                "{files} files, write counts read: {counts}"
            );
            assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0, "nothing is left");
        }
        IO_COUNTS_LEFT.with(|c| c.set(u32::MAX));
    }

    #[test]
    fn without_a_write_count_an_extraction_past_its_listing_is_stopped_part_way() {
        IO_COUNTS_LEFT.with(|c| c.set(0));
        let t = tempfile::tempdir().unwrap();
        let src = t.folder("src");
        // Long names fill bsdtar's stderr pipe in a few hundred lines, so it cannot run ahead of
        // the reader to the last entry.
        let files = 2000;
        let names: Vec<String> = (0..files).map(|i| format!("{i:0>200}")).collect();
        for n in &names {
            std::fs::write(src.join(n), vec![b'x'; 4096]).unwrap();
        }
        let tar = t.path().join("p.tar");
        let list = t.file("names", names.join("\n"));
        bsdtar(&src, &["-cf", tar.to_str().unwrap(), "-T", list.to_str().unwrap()]);
        let out = t.folder("out");
        let a = Archive { src: tar, here: false, to: Some(out.clone()) };
        let lying = Listed { entries: files as u64, bytes: 100 << 10, ..Listed::default() };
        let m = Meter::default();
        assert_eq!(
            extract(
                (&a, &Target::of(a.dir()), &[], &[]),
                &mut Vec::new(),
                &mut None,
                &m,
                Totals::default(),
                lying,
                (|_| Limits::from_free(u64::MAX, None), &unasked)
            )
            .map(drop),
            Err(Failure::Refused("it holds more than its listing says.".into()))
        );
        IO_COUNTS_LEFT.with(|c| c.set(u32::MAX));
        let reported = m.snapshot().items;
        assert!(
            reported < files as u64 / 2,
            "bsdtar is stopped within a pipe's worth of entries of the 26th, not after all {files}: {reported}"
        );
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);
    }

    #[test]
    fn a_program_left_behind_that_holds_stderr_ends_with_the_listing() {
        let argv = ["sh", "-c", "sleep 600 >&- & exit 1"].map(OsString::from);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let null = std::fs::File::open("/dev/null").unwrap();
            let _ = tx.send(listing((&null, &argv), 60, &Meter::default()));
        });
        let ended = rx.recv_timeout(reprisebus::testbus::CEILING).expect("the listing ends");
        assert_eq!(ended, Err(Failure::Tool(tr!("archive-unread"))));
    }

    #[test]
    fn a_listing_that_floods_stderr_still_ends_with_its_count() {
        let script = "yes w | head -c 300000 | tr '\\n' w >&2; echo a; echo b; exit 1";
        let argv: Vec<OsString> = ["sh", "-c", script].map(OsString::from).to_vec();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let null = std::fs::File::open("/dev/null").unwrap();
            let _ = tx.send(listing((&null, &argv), 60, &Meter::default()));
        });
        let res = rx
            .recv_timeout(reprisebus::testbus::CEILING)
            .expect("the listing ends while stderr holds more than a pipe buffer");
        match res {
            Err(Failure::Tool(said)) => {
                assert_eq!(said.len(), STDERR_TAIL)
            }
            other => panic!("expected the tool's own message, got {other:?}"),
        }
    }

    #[test]
    fn an_entry_with_a_parent_step_or_from_the_root_climbs_out() {
        for (entry, climbs) in [
            ("a/b.txt", false),
            ("../b.txt", true),
            ("a/../../b", true),
            ("a/..b/c", false),
            ("/etc/passwd", true),
            ("..", true),
        ] {
            assert_eq!(climbs_out(entry.as_bytes()), climbs, "{entry}");
        }
    }

    #[test]
    fn a_cancelled_password_leaves_its_zip_out_and_a_self_extracting_one_is_refused() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        d.file("a.txt", "secret");
        let locked = [
            "--options",
            "zip:encryption=zipcrypt",
            "--passphrase",
            "pw",
            "-a",
            "-cf",
            "locked.zip",
            "a.txt",
        ];
        bsdtar(d, &locked);
        // A self-extracting zip, its leading bytes not a zip's, gets past the directory check
        // and is caught when bsdtar wants the passphrase.
        let zip = std::fs::read(d.join("locked.zip")).unwrap();
        d.file("sfx.zip", [b"MZ-stub-".as_slice(), &zip].concat());
        std::fs::create_dir(d.join("out")).unwrap();
        bsdtar(d, &["-a", "-cf", "plain.zip", "a.txt"]);
        let items = ["locked.zip", "sfx.zip", "plain.zip"].map(|n| Archive {
            src: d.join(n),
            here: false,
            to: Some(d.join("out")),
        });
        let got = run_keyed(items.into(), Decision::Skip, &[None]);
        assert!(
            matches!(
                &got[..],
                [
                    ArchiveEvent::Locked { index: 0, ask: Ask::First },
                    ArchiveEvent::Failed { index: 1, text, .. },
                    ArchiveEvent::Landed { index: 2, .. },
                    ArchiveEvent::Finished,
                ] if text.ends_with("it is password-protected.")
            ),
            "{got:?}"
        );
        assert!(!d.join("out/locked").exists() && !d.join("out/sfx").exists());
    }

    #[test]
    fn a_batch_extracts_into_free_folders_and_skips_a_broken_archive() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        std::fs::create_dir_all(d.join("src/sub")).unwrap();
        d.file("src/a.txt", "a");
        d.file("src/sub/b.txt", "b");
        bsdtar(&d.join("src"), &["-a", "-cf", "../pack.zip", "a.txt", "sub"]);
        d.file("broken.zip", "not an archive");
        std::fs::create_dir(d.join("pack")).unwrap();
        let got = run_job(
            vec![
                Archive { src: d.join("broken.zip"), here: false, to: None },
                Archive { src: d.join("pack.zip"), here: false, to: None },
            ],
            Decision::Skip,
        );
        assert!(
            matches!(
                &got[..],
                [
                    ArchiveEvent::Failed { index: 0, .. },
                    ArchiveEvent::Landed { index: 1, into, .. },
                    ArchiveEvent::Finished,
                ] if *into == d.join("pack (2)")
            ),
            "{got:?}"
        );
        assert_eq!(std::fs::read_to_string(d.join("pack (2)/sub/b.txt")).unwrap(), "b");
        assert!(!d.join("broken").exists());
    }

    #[test]
    fn a_paused_extract_let_go_is_cancelled_and_its_thread_ends() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        d.file("src/d/a", "a");
        bsdtar(&d.join("src"), &["-cf", "../pack.tar", "d"]);
        std::fs::remove_dir_all(d.join("src")).unwrap();
        let (wtx, woke) = mpsc::channel();
        let meter = Arc::new(Meter::default());
        meter.set_paused(true);
        let items = vec![Archive { src: d.join("pack.tar"), here: false, to: None }];
        let job = ArchiveJob::on_thread(
            "reprisefs-extract",
            meter.clone(),
            move || {
                let _ = wtx.send(());
            },
            move |m, send| {
                run(&items, (&Listings::default(), &Given::default()), Limits::of, m, send)
            },
        );
        drop(job);
        assert!(
            crate::testfs::released(&woke, reprisebus::testbus::CEILING),
            "the extraction's thread ends"
        );
        assert!(meter.cancelled());
        let left: Vec<_> = std::fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["pack.tar"]);
    }

    #[test]
    fn a_failed_extract_of_a_read_only_folder_leaves_nothing() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        for dir in ["src/d", "more/e"] {
            std::fs::create_dir_all(d.join(dir)).unwrap();
        }
        d.file("src/d/a", "a");
        d.file("src/e", "e");
        d.file("more/e/f", "f");
        let mode = |m| std::fs::Permissions::from_mode(m);
        std::fs::set_permissions(d.join("src/d"), mode(0o555)).unwrap();
        bsdtar(&d.join("src"), &["-cf", "../pack.tar", "d", "e"]);
        bsdtar(&d.join("more"), &["-rf", "../pack.tar", "e/f"]);
        std::fs::set_permissions(d.join("src/d"), mode(0o755)).unwrap();
        for dir in ["src", "more"] {
            std::fs::remove_dir_all(d.join(dir)).unwrap();
        }
        let got = run_job(
            vec![Archive { src: d.join("pack.tar"), here: false, to: None }],
            Decision::Skip,
        );
        assert!(
            matches!(&got[..], [ArchiveEvent::Failed { index: 0, .. }, ArchiveEvent::Finished]),
            "{got:?}"
        );
        let left: Vec<_> = std::fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["pack.tar"]);
    }

    fn only(src: &Path, here: bool) -> Vec<ArchiveEvent> {
        run_job(vec![Archive { src: src.to_path_buf(), here, to: None }], Decision::Abort)
    }

    #[test]
    fn extract_all_makes_the_archives_folder_in_the_destination_numbered_past_a_taken_name() {
        let t = tempfile::tempdir().unwrap();
        let (d, to) = (t.path().join("d"), t.path().join("to"));
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::create_dir_all(to.join("release-1.2")).unwrap();
        d.file("src/a.txt", "a");
        bsdtar(&d.join("src"), &["-cf", "../release-1.2.tar", "a.txt"]);
        let got = run_job(
            vec![Archive { src: d.join("release-1.2.tar"), here: false, to: Some(to.clone()) }],
            Decision::Abort,
        );
        assert!(
            matches!(&got[..], [ArchiveEvent::Landed { into, .. }, ArchiveEvent::Finished]
                if *into == to.join("release-1.2 (2)")),
            "{got:?}"
        );
        assert_eq!(names_in(&to.join("release-1.2 (2)")), ["a.txt"]);
        assert_eq!(names_in(&d), ["release-1.2.tar", "src"]);
    }

    #[test]
    fn a_made_folder_that_cannot_be_read_back_leaves_no_undo_entry() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        d.file("src/a.txt", "a");
        let spec = "#mtree\n./a.txt type=file mode=0644\n./locked type=dir mode=0300\n";
        d.file("src/spec", spec);
        bsdtar(&d.join("src"), &["-cf", "../pack.tar", "@spec"]);
        let got = run_job(
            vec![Archive { src: d.join("pack.tar"), here: false, to: None }],
            Decision::Abort,
        );
        let locked = d.join("pack/locked");
        let mode = std::fs::metadata(&locked).unwrap().permissions().mode() & 0o777;
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(mode, 0o300, "the folder keeps its unreadable mode");
        assert!(
            matches!(
                &got[..],
                [ArchiveEvent::Landed { undo: ForUndo::Nothing, .. }, ArchiveEvent::Finished]
            ),
            "{got:?}"
        );
    }

    fn names_in(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn extract_here_puts_an_archive_with_hidden_entries_in_a_new_folder() {
        let t = tempfile::tempdir().unwrap();
        let (d, src) = (t.path().join("d"), t.path().join("src"));
        std::fs::create_dir_all(src.join(".config/autostart")).unwrap();
        std::fs::create_dir(&d).unwrap();
        src.file(".config/autostart/x.desktop", "x");
        src.file("a.txt", "a");
        std::os::unix::fs::symlink("a.txt", src.join("ln")).unwrap();
        let tar = d.join("pack.tar");
        bsdtar(&src, &["-cf", tar.to_str().unwrap(), ".config", "a.txt", "ln"]);
        let got = only(&tar, true);
        assert!(
            matches!(&got[..], [ArchiveEvent::Landed { into, .. }, ArchiveEvent::Finished]
                if *into == d.join("pack")),
            "{got:?}"
        );
        assert_eq!(names_in(&d), ["pack", "pack.tar"]);
        assert!(d.join("pack/.config/autostart/x.desktop").exists());
        assert_eq!(
            std::fs::read_link(d.join("pack/ln")).unwrap(),
            Path::new("a.txt"),
            "a link inside the archive's own tree comes out"
        );
    }

    #[test]
    fn extract_here_puts_an_archive_with_a_link_to_nothing_in_it_in_a_new_folder() {
        let t = tempfile::tempdir().unwrap();
        let (d, src) = (t.path().join("d"), t.path().join("src"));
        d.file(".ssh/id", "key");
        std::fs::create_dir_all(src.join("pkg")).unwrap();
        src.file("a.txt", "a");
        for (i, (name, target)) in
            [("docs", ".ssh"), ("pkg/lnk", "../.ssh")].into_iter().enumerate()
        {
            let _ = std::fs::remove_file(src.join(name));
            std::os::unix::fs::symlink(target, src.join(name)).unwrap();
            std::fs::create_dir(d.join(format!("pack-1.{i}"))).unwrap();
            let tar = d.join(format!("pack-1.{i}.tar"));
            let top = name.split('/').next().unwrap();
            let mut args = vec!["-cf", tar.to_str().unwrap(), "a.txt", "pkg"];
            args.extend((top != "pkg").then_some(top));
            bsdtar(&src, &args);
            let got = only(&tar, true);
            let into = d.join(format!("pack-1.{i} (2)"));
            assert!(
                matches!(&got[..], [ArchiveEvent::Landed { into: at, .. }, ArchiveEvent::Finished]
                    if *at == into),
                "{name}: {got:?}"
            );
            assert_eq!(std::fs::read_link(into.join(name)).unwrap(), Path::new(target));
            assert!(into.join("a.txt").exists(), "{name}");
            assert!(!d.join("a.txt").exists(), "{name}: nothing merges into d");
            std::fs::remove_file(src.join(name)).unwrap();
        }
        assert_eq!(names_in(&d.join(".ssh")), ["id"]);
        assert!(!d.join("docs").exists() && !d.join("pkg").exists());
    }

    #[test]
    fn an_archive_with_a_link_out_of_its_folder_is_refused_and_leaves_nothing() {
        let t = tempfile::tempdir().unwrap();
        let (d, src) = (t.path().join("d"), t.path().join("src"));
        std::fs::create_dir(&d).unwrap();
        for (i, links) in
            [&[("ln", "/etc")][..], &[("ln", "../../x")], &[("sub/b", ".."), ("ln", "sub/b/..")]]
                .into_iter()
                .enumerate()
        {
            let _ = std::fs::remove_dir_all(&src);
            std::fs::create_dir_all(src.join("sub")).unwrap();
            for (name, target) in links {
                std::os::unix::fs::symlink(target, src.join(name)).unwrap();
            }
            let tar = d.join(format!("pack{i}.tar"));
            bsdtar(&src, &["-cf", tar.to_str().unwrap(), "sub", "ln"]);
            for here in [false, true] {
                let got = only(&tar, here);
                assert!(
                    matches!(&got[..], [ArchiveEvent::Failed { text, .. }, ArchiveEvent::Finished]
                        if text.contains("ln")),
                    "{links:?} here={here}: {got:?}"
                );
                let mut want: Vec<String> = (0..=i).map(|n| format!("pack{n}.tar")).collect();
                want.sort();
                assert_eq!(names_in(&d), want, "{links:?} here={here}: nothing lands");
            }
        }
    }

    #[test]
    fn an_archive_with_a_path_too_long_for_the_folder_is_refused_and_leaves_nothing() {
        let t = tempfile::tempdir().unwrap();
        let d = t.folder("d");
        t.file("f", "f");
        let long = format!("{}abcdefg", format!("{}/", "a".repeat(203)).repeat(20));
        assert_eq!(long.len(), 4087);
        let tar = d.join("pack.tar");
        let rename = format!(",^f$,{long},");
        bsdtar(t.path(), &["-cf", tar.to_str().unwrap(), "-s", &rename, "f"]);
        for here in [false, true] {
            let got = only(&tar, here);
            assert!(
                matches!(&got[..], [ArchiveEvent::Failed { text, .. }, ArchiveEvent::Finished]
                    if text == "Cannot extract pack.tar: it holds a path too long to extract here."),
                "here={here}: {got:?}"
            );
            assert_eq!(names_in(&d), ["pack.tar"], "here={here}: nothing lands");
        }
    }

    #[test]
    fn entries_that_fail_to_land_name_the_first_and_count_the_others() {
        let t = tempfile::tempdir().unwrap();
        let (d, src) = (t.path().join("d"), t.path().join("src"));
        for dir in [d.clone(), src.join("one/d"), src.join("one/e"), src.join("two")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        for f in ["one/d/f", "one/e/f", "one/a: b.txt", "two/d", "two/e"] {
            std::fs::write(src.join(f), "f").unwrap();
        }
        let (one, two) = (src.join("one.tar"), src.join("two.tar"));
        bsdtar(&src.join("one"), &["-cf", one.to_str().unwrap(), "d", "e", "a: b.txt"]);
        bsdtar(&src.join("two"), &["-cf", two.to_str().unwrap(), "d", "e"]);
        let both = d.join("both.tar");
        let cat = |p: &Path| format!("@{}", p.display());
        bsdtar(&src, &["-cf", both.to_str().unwrap(), &cat(&one), &cat(&two)]);
        let got = only(&both, false);
        let want = "Cannot extract both.tar: d: Can't replace existing directory with \
                    non-directory: Directory not empty, and 1 other item could not be extracted";
        assert!(
            matches!(&got[..], [ArchiveEvent::Failed { text, .. }, ArchiveEvent::Finished]
                if text == want),
            "{got:?}"
        );
        assert_eq!(names_in(&d), ["both.tar"]);
    }

    #[test]
    fn an_archive_with_an_entry_outside_its_folder_is_refused_and_extracts_nothing() {
        let t = tempfile::tempdir().unwrap();
        let (d, src) = (t.folder("d"), t.folder("src"));
        src.file("b", "b");
        let tar = d.join("bad.tar");
        for entry in ["/abs/b", "../evil"] {
            bsdtar(
                &src,
                &["-cf", tar.to_str().unwrap(), "-P", "-s", &format!(",^b,{entry},"), "b"],
            );
            for here in [false, true] {
                let got = only(&tar, here);
                assert!(
                    matches!(&got[..], [ArchiveEvent::Failed { index: 0, text, .. }, ArchiveEvent::Finished]
                        if text.contains(entry)),
                    "{entry}, here={here}: {got:?}"
                );
                assert_eq!(names_in(&d), ["bad.tar"], "{entry}, here={here}");
                assert_eq!(names_in(t.path()), ["d", "src"], "{entry}, here={here}");
            }
        }
    }

    #[test]
    fn extract_here_merges_into_a_folder_there_and_never_through_a_link() {
        let t = tempfile::tempdir().unwrap();
        let (d, src, away) = (t.path().join("d"), t.path().join("src"), t.path().join("away"));
        for dir in [d.join("real"), src.join("real"), src.join("linked"), away.clone()] {
            std::fs::create_dir_all(dir).unwrap();
        }
        d.file("real/old.txt", "old");
        src.file("real/new.txt", "new");
        src.file("linked/x", "x");
        std::os::unix::fs::symlink(&away, d.join("linked")).unwrap();
        let (one, two) = (d.join("one.tar"), d.join("two.tar"));
        bsdtar(&src, &["-cf", one.to_str().unwrap(), "real"]);
        bsdtar(&src, &["-cf", two.to_str().unwrap(), "linked"]);

        let got = only(&one, true);
        assert!(
            matches!(&got[..], [ArchiveEvent::Landed { put, .. }, ArchiveEvent::Finished]
                if *put == [d.join("real")]),
            "{got:?}"
        );
        assert_eq!(names_in(&d.join("real")), ["new.txt", "old.txt"]);

        let got = only(&two, true);
        assert!(
            matches!(&got[..], [ArchiveEvent::Failed { text, .. }, ArchiveEvent::Finished]
                if text.contains("linked")),
            "{got:?}"
        );
        assert_eq!(std::fs::read_dir(&away).unwrap().count(), 0);
        assert_eq!(names_in(&d), ["linked", "one.tar", "real", "two.tar"]);
    }

    #[test]
    fn a_file_hard_linked_from_outside_the_extraction_or_set_id_leads_out() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("pack");
        root.file("sub/a", "a");
        std::fs::hard_link(root.join("sub/a"), root.join("b")).unwrap();
        assert_eq!(leads_out(&root).unwrap().out, None, "links within the folder are fine");
        t.file("secret", "s");
        std::fs::hard_link(t.path().join("secret"), root.join("sub/c")).unwrap();
        assert_eq!(leads_out(&root).unwrap().out.as_deref(), Some("sub/c"));
        root.file("set", "");
        std::fs::set_permissions(root.join("set"), PermissionsExt::from_mode(0o4755)).unwrap();
        assert_eq!(leads_out(&root).unwrap().out.as_deref(), Some("set"));
    }

    #[test]
    fn the_listing_counts_entries_sums_file_sizes_and_sees_the_longest_and_hidden_ones() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("src");
        src.file("dir name/a b", "abc");
        src.file("e", "12345");
        std::fs::hard_link(src.join("e"), src.join("dir name/e2")).unwrap();
        std::os::unix::fs::symlink("e", src.join("l -> x")).unwrap();
        let tar = t.path().join("p.tar");
        bsdtar(&src, &["-cf", tar.to_str().unwrap(), "e", "dir name", "l -> x"]);
        let got = list(&tar, false, &Meter::default()).unwrap();
        assert_eq!(
            got,
            Listed { entries: 5, bytes: 8, longest: "dir name/a b".len(), ..Listed::default() },
            "a hard link adds no bytes"
        );
        src.file(".rc", "");
        bsdtar(&src, &["-cf", tar.to_str().unwrap(), "e", ".rc"]);
        assert!(list(&tar, false, &Meter::default()).unwrap().hidden);
        src.file("bin/sudo", "");
        std::fs::create_dir_all(src.join("pkg/bin")).unwrap();
        bsdtar(&src, &["-cf", tar.to_str().unwrap(), "e", "pkg"]);
        assert!(!list(&tar, false, &Meter::default()).unwrap().bin, "a bin below the top");
        bsdtar(&src, &["-cf", tar.to_str().unwrap(), "e", "bin"]);
        assert!(list(&tar, false, &Meter::default()).unwrap().bin);
    }

    #[test]
    fn the_longest_path_counts_raw_name_bytes_and_no_symlink_target() {
        use std::os::unix::ffi::OsStrExt;
        let t = tempfile::tempdir().unwrap();
        let src = t.folder("src");
        let raw = [[0xff_u8; 100].as_slice(), [b'\\'; 50].as_slice()].concat();
        std::fs::write(src.join(OsStr::from_bytes(&raw)), "").unwrap();
        std::os::unix::fs::symlink(format!("/{}", "x".repeat(1000)), src.join("s")).unwrap();
        let tar = t.path().join("p.tar");
        let tar_arg = tar.to_str().unwrap();
        bsdtar(&src, &["--format", "gnutar", "-cf", tar_arg, "."]);
        assert_eq!(list(&tar, false, &Meter::default()).unwrap().longest, "./".len() + 150);
    }

    #[test]
    fn a_link_line_counts_its_whole_name_and_a_device_no_bytes() {
        assert_eq!(path_len(b'l', b"a -> b -> /far/away"), "a -> b".len());
        assert_eq!(path_len(b'h', b"k link to dir/longer"), "dir/longer".len());
        assert_eq!(path_len(b'h', b"name link to x link to y"), "name link to x".len());
        assert_eq!(path_len(b'-', br"\377\\a"), 3);
        let line = b"crw-r--r--  0 0      0         1,3 Jan  1  2020 dev/null";
        assert_eq!(listed_line(line), Some((b'c', 0, &b"dev/null"[..])), "a device node");
    }

    #[test]
    fn extract_here_keeps_a_hidden_name_apart_that_the_listing_left_out() {
        let t = tempfile::tempdir().unwrap();
        t.file("src/.x", "");
        bsdtar(&t.path().join("src"), &["-cf", "../pack.tar", ".x"]);
        let a = Archive { src: t.path().join("pack.tar"), here: true, to: None };
        let lying = Listed { entries: 1, ..Listed::default() };
        let room = |_: &Path| Limits::from_free(u64::MAX, None);
        let m = Meter::default();
        extract(
            (&a, &Target::of(a.dir()), &[], &[]),
            &mut Vec::new(),
            &mut None,
            &m,
            Totals::default(),
            lying,
            (room, &unasked),
        )
        .unwrap();
        assert_eq!(names_in(t.path()), ["pack", "pack.tar", "src"]);
    }

    #[test]
    fn extract_here_keeps_a_top_level_bin_apart_only_in_the_home_folder() {
        let t = tempfile::tempdir().unwrap();
        let (home, other) = (t.path().join("home"), t.path().join("other"));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let bin = Listed { bin: true, ..Listed::default() };
        assert!(kept_apart(bin, &home, Some(&home)));
        assert!(
            kept_apart(bin, &home.join("."), Some(&t.path().join("other/../home"))),
            "the same folder by another path"
        );
        assert!(!kept_apart(bin, &other, Some(&home)));
        assert!(!kept_apart(bin, &home, None));
        assert!(!kept_apart(Listed::default(), &home, Some(&home)));
        let hidden = Listed { hidden: true, ..Listed::default() };
        assert!(kept_apart(hidden, &other, None));
    }

    #[test]
    fn an_extraction_takes_ninety_percent_of_the_free_space_and_a_million_entries() {
        let at = |bytes, entries| Listed { entries, bytes, ..Listed::default() };
        let limits = Limits::from_free(1000, None);
        assert_eq!(limits, Limits { bytes: 900, entries: 1_000_000 });
        assert!(limits.admit(at(900, 1_000_000)).is_ok());
        let e = limits.admit(at(901, 1)).unwrap_err();
        assert!(matches!(&e, Failure::Refused(why) if why.contains("takes 901 bytes")), "{e:?}");
        let e = limits.admit(at(1, 1_000_001)).unwrap_err();
        assert!(matches!(&e, Failure::Refused(why) if why.contains("1,000,001 entries")), "{e:?}");
        assert_eq!(Limits::from_free(1000, Some(7)).entries, 7, "fewer free inodes cap it lower");
    }

    #[test]
    fn an_archive_past_the_folder_limits_fails_and_writes_nothing() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        d.file("src/a.txt", "a");
        bsdtar(&d.join("src"), &["-cf", "../pack.tar", "a.txt"]);
        std::fs::remove_dir_all(d.join("src")).unwrap();
        for here in [false, true] {
            let (wtx, woke) = mpsc::channel();
            let items = vec![Archive { src: d.join("pack.tar"), here, to: None }.target()];
            let mut job = ArchiveJob::extract_within(
                items,
                Listings::default(),
                |_| Limits::from_free(0, None),
                move || {
                    let _ = wtx.send(());
                },
            );
            let mut got = Vec::new();
            while !job.is_finished() {
                woke.recv_timeout(std::time::Duration::from_secs(30)).expect("a wake");
                for ev in job.poll() {
                    if matches!(ev, ArchiveEvent::Failed { .. }) {
                        job.meter().decide(Decision::Abort);
                    }
                    got.push(ev);
                }
            }
            assert!(
                matches!(&got[..], [ArchiveEvent::Failed { text, .. }, ArchiveEvent::Finished]
                    if text.contains("there is room for 0 bytes")),
                "here={here}: {got:?}"
            );
            assert_eq!(names_in(d), ["pack.tar"], "here={here}");
        }
    }

    /// Makes `rel` under `root` writable again so the temp dir can go.
    fn writable(root: &Path, rel: &[&str]) {
        for r in rel {
            let _ = std::fs::set_permissions(root.join(r), std::fs::Permissions::from_mode(0o755));
        }
    }

    #[test]
    fn read_only_folders_extract_and_keep_their_modes() {
        let t = tempfile::tempdir().unwrap();
        let (d, src) = (t.path().join("d"), t.path().join("src"));
        std::fs::create_dir_all(src.join("pkg/sub")).unwrap();
        std::fs::create_dir(&d).unwrap();
        src.file("pkg/sub/g.txt", "g");
        let mode = |m| std::fs::Permissions::from_mode(m);
        std::fs::set_permissions(src.join("pkg/sub"), mode(0o500)).unwrap();
        std::fs::set_permissions(src.join("pkg"), mode(0o555)).unwrap();
        let tar = d.join("pack.tar");
        bsdtar(&src, &["-cf", tar.to_str().unwrap(), "pkg"]);
        writable(&src, &["pkg", "pkg/sub"]);
        for (here, into) in [(true, d.clone()), (false, d.join("pack"))] {
            let got = only(&tar, here);
            let g = std::fs::read_to_string(into.join("pkg/sub/g.txt")).ok();
            let modes: Vec<u32> = ["pkg", "pkg/sub"]
                .iter()
                .map(|r| {
                    std::fs::metadata(into.join(r)).map_or(0, |m| m.permissions().mode() & 0o777)
                })
                .collect();
            writable(&into, &["pkg", "pkg/sub"]);
            assert!(
                matches!(&got[..], [ArchiveEvent::Landed { .. }, ArchiveEvent::Finished]),
                "here={here}: {got:?}"
            );
            assert_eq!(g.as_deref(), Some("g"), "here={here}");
            assert_eq!(modes, [0o555, 0o500], "here={here}");
            assert_eq!(
                names_in(&d).len(),
                if here { 2 } else { 3 },
                "here={here}: no staging is left"
            );
        }
    }

    #[test]
    fn a_merge_that_stops_part_way_moves_nothing_into_place() {
        let t = tempfile::tempdir().unwrap();
        let (src, away) = (t.path().join("src"), t.path().join("away"));
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::create_dir(&away).unwrap();
        src.file("sub/x.txt", "x");
        let mut names = vec![];
        for i in 0..6 {
            for p in ["a", "z"] {
                src.file(format!("{p}{i}.txt"), "n");
                names.push(format!("{p}{i}.txt"));
            }
        }
        names.sort();
        let mut args: Vec<&str> = vec!["-cf", "../pack.tar"];
        args.extend(names[..6].iter().map(String::as_str));
        args.push("sub");
        args.extend(names[6..].iter().map(String::as_str));
        for (case, there) in ["a link", "a read-only folder"].into_iter().enumerate() {
            let d = t.folder(format!("d{case}"));
            let _ = std::fs::remove_file(t.path().join("pack.tar"));
            bsdtar(&src, &args);
            std::fs::rename(t.path().join("pack.tar"), d.join("pack.tar")).unwrap();
            match case {
                0 => std::os::unix::fs::symlink(&away, d.join("sub")).unwrap(),
                _ => {
                    std::fs::create_dir(d.join("sub")).unwrap();
                    std::fs::set_permissions(d.join("sub"), std::fs::Permissions::from_mode(0o555))
                        .unwrap();
                }
            }
            let got = only(&d.join("pack.tar"), true);
            writable(&d, &["sub"]);
            assert!(
                matches!(&got[..], [ArchiveEvent::Failed { .. }, ArchiveEvent::Finished]),
                "{there}: {got:?}"
            );
            assert_eq!(names_in(&d), ["pack.tar", "sub"], "{there}: nothing moved stays");
            assert_eq!(std::fs::read_dir(&away).unwrap().count(), 0, "{there}");
        }
    }

    #[test]
    fn a_failed_merge_names_the_entry_by_its_path_in_the_archive() {
        let t = tempfile::tempdir().unwrap();
        let (src, d) = (t.path().join("src"), t.path().join("d"));
        std::fs::create_dir_all(src.join("sub/deep")).unwrap();
        std::fs::create_dir_all(d.join("sub/deep")).unwrap();
        src.file("sub/x.txt", "x");
        src.file("sub/deep/y.txt", "y");
        let (one, two) = (d.join("one.tar"), d.join("two.tar"));
        bsdtar(&src, &["-cf", one.to_str().unwrap(), "sub/x.txt"]);
        bsdtar(&src, &["-cf", two.to_str().unwrap(), "sub/deep/y.txt"]);
        let shut = |p: &Path, mode| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap()
        };
        let failed = |archive: &Path| match &only(archive, true)[..] {
            [ArchiveEvent::Failed { text, .. }, ArchiveEvent::Finished] => text.clone(),
            got => panic!("{}: {got:?}", archive.display()),
        };
        let denied = "Access is denied";

        shut(&d.join("sub"), 0o555);
        let got = failed(&one);
        shut(&d.join("sub"), 0o755);
        assert_eq!(got, format!("Cannot extract one.tar: sub/x.txt: {denied}"));

        shut(&d.join("sub/deep"), 0o555);
        let got = failed(&two);
        shut(&d.join("sub/deep"), 0o755);
        assert_eq!(got, format!("Cannot extract two.tar: sub/deep/y.txt: {denied}"));

        shut(&d, 0o555);
        let got = failed(&one);
        shut(&d, 0o755);
        assert_eq!(got, "Cannot extract one.tar: Access is denied");
        assert_eq!(names_in(&d), ["one.tar", "sub", "two.tar"]);
    }

    #[test]
    fn an_item_whose_name_a_later_one_took_is_named_as_left_out() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        d.file("src/sub/a.txt", "two");
        let item = |text: &'static [u8]| (&b"sub/a.txt"[..], 0, &b""[..], (text, text));
        crate::archive::tests::raw_zip((d, "both.zip"), &[item(b"one"), item(b"two")]);
        // A later one in a tar is a newer copy.
        bsdtar(&d.join("src"), &["-cf", "../both.tar", "sub/a.txt", "sub/a.txt"]);
        let why = Why::Failed(tr!("extract-same-name"));
        let twice = crate::ops::Left { path: "sub/a.txt".into(), why };
        for (pack, named) in [("both.zip", vec![twice]), ("both.tar", vec![])] {
            for (here, made, file) in [(true, "sub", "a.txt"), (false, "both", "sub/a.txt")] {
                let left: Vec<_> = (only(&d.join(pack), here).into_iter())
                    .filter_map(|ev| match ev {
                        ArchiveEvent::Left { left, .. } => Some(left.named),
                        _ => None,
                    })
                    .flatten()
                    .collect();
                assert_eq!(left, named, "{pack}, here={here}");
                let made = d.join(made);
                assert_eq!(std::fs::read_to_string(made.join(file)).unwrap(), "two");
                std::fs::remove_dir_all(made).unwrap();
            }
        }
    }

    #[test]
    fn extract_here_keeps_a_file_already_there() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        d.file("src/a.txt", "new");
        d.file("src/b.txt", "b");
        bsdtar(&d.join("src"), &["-cf", "../pack.tar", "a.txt", "b.txt"]);
        d.file("a.txt", "old");
        let got = run_job(
            vec![Archive { src: d.join("pack.tar"), here: true, to: None }],
            Decision::Abort,
        );
        assert!(
            matches!(&got[..], [ArchiveEvent::Left { left, .. }, ArchiveEvent::Landed { into, .. }, ArchiveEvent::Finished]
                if into == d && left.named.len() == 1 && left.named[0].path == Path::new("a.txt")),
            "{got:?}"
        );
        assert_eq!(std::fs::read_to_string(d.join("a.txt")).unwrap(), "old");
        assert_eq!(std::fs::read_to_string(d.join("b.txt")).unwrap(), "b");
    }

    /// The verdicts once `answer` was given to each question; None for a Cancel.
    fn verdicts(taken: Taken, mut answer: impl FnMut() -> Answer) -> Option<Vec<Verdict>> {
        let mut asker = crate::replace::Asker::new(taken.found).losing(taken.gone);
        loop {
            match asker.step() {
                Step::Ask { .. } => _ = asker.answer(answer()),
                Step::Done(verdicts) => return Some(verdicts),
                Step::Cancelled => return None,
            }
        }
    }

    #[test]
    fn extract_here_replaces_only_the_file_a_yes_was_about_and_undo_takes_that_back() {
        // The questions come for docs, docs/.hidden, docs/a.txt, link and top.txt.
        let old = ["docs/.hidden=old", "docs/a.txt=old", "link=old", "top.txt=old"];
        let new = ["docs/.hidden=a.txt", "docs/a.txt=new", "docs/new.txt=new", "link>top.txt"];
        /// The answers, a file edited after them, what is there then, what is named, and a file
        /// edited before the Undo.
        type Row<'a> =
            (&'a [Answer], Option<&'a str>, Vec<&'a str>, &'a [&'a str], Option<&'a str>);
        let rows: [Row; 6] = [
            (&[Yes; 5], None, [&new[..], &["top.txt=new"]].concat(), &[], None),
            (&[Yes, Yes, Yes, Yes, Cancel], None, old.to_vec(), &[], None),
            (&[No; 3], None, old.to_vec(), &[], None),
            (&[No, No, Yes], None, [&old[..3], &["top.txt=new"]].concat(), &[], Some("top.txt")),
            (
                &[Yes, No, KeepBoth, No, KeepBoth],
                None,
                vec![
                    "docs/.hidden=old",
                    "docs/a (2).txt=new",
                    "docs/a.txt=old",
                    "docs/new.txt=new",
                    "link=old",
                    "top (2).txt=new",
                    "top.txt=old",
                ],
                &[],
                None,
            ),
            (
                &[Yes; 5],
                Some("docs/a.txt"),
                vec![new[0], "docs/a.txt=edited", new[2], new[3], "top.txt=new"],
                &["docs/a.txt"],
                None,
            ),
        ];
        for (answers, edited, there, named, late) in rows {
            let t = tempfile::tempdir().unwrap();
            let _bin = crate::trash::TempBin::at(t.path());
            let (d, src) = (t.path().join("d"), t.path().join("src"));
            for file in ["docs/a.txt", "docs/new.txt", "top.txt"] {
                src.file(file, "new");
            }
            src.file("docs/.hidden", "a.txt");
            // As in the copy of a CD.
            let shut = std::fs::Permissions::from_mode(0o555);
            std::fs::set_permissions(src.folder("docs/new/shut"), shut).unwrap();
            std::os::unix::fs::symlink("top.txt", src.join("link")).unwrap();
            for file in ["docs/a.txt", "docs/.hidden", "link", "top.txt"] {
                d.file(file, "old");
            }
            let pack = t.path().join("pack.tar");
            bsdtar(&src, &["-cf", pack.to_str().unwrap(), "docs", "link", "top.txt"]);
            let answer = |taken: Taken| {
                let mut answers = answers.iter();
                let verdicts =
                    verdicts(taken, || *answers.next().expect("an answer for each question"));
                if let Some(file) = edited {
                    d.file(file, "edited");
                }
                verdicts
            };
            let to = Some(d.clone());
            let items = vec![Archive { src: pack, here: true, to }];
            let (got, _) = run_over(Listings::default(), items, Decision::Abort, &[], &answer);
            assert_eq!(tree(&d), there, "{answers:?}, {got:?}");
            let shut = d.join("docs/new");
            assert_eq!(shut.exists(), there.contains(&"docs/new.txt=new"), "{answers:?}");
            let named: Vec<_> = named.iter().map(|file| (file.to_string(), Why::Kept)).collect();
            assert_eq!(left_in(&got), named, "{answers:?}");
            let undos: Vec<_> = (got.into_iter())
                .filter_map(|ev| match ev {
                    ArchiveEvent::Landed { undo: ForUndo::Entry(u), .. } => Some(*u),
                    _ => None,
                })
                .collect();
            assert_eq!(undos.len(), usize::from(there != old), "{answers:?}");
            if let Some(file) = late {
                d.file(file, "edited");
            }
            let bins = crate::trash::Bins::system();
            for undo in undos {
                let mut stack = crate::undo::UndoStack::default();
                stack.push(undo);
                let (_, stopped, out) = stack.take().unwrap().reverse(bins.as_ref(), false);
                assert!(stopped.is_none(), "{answers:?}: {stopped:?}");
                assert_eq!(out.passed.len(), usize::from(late.is_some()), "{answers:?}: {out:?}");
            }
            let back = old.map(|line| match edited.or(late) {
                Some(file) if line.starts_with(file) => format!("{file}=edited"),
                _ => line.to_string(),
            });
            assert_eq!(tree(&d), back, "{answers:?}, undone");
            assert!(!shut.exists(), "{answers:?}, undone");
        }
    }

    #[test]
    fn undo_and_redo_of_an_archive_job_touch_nothing_where_a_link_in_place_of_its_folder_leads() {
        // Into the folder there over a file, into one that it makes, and a zip made there.
        for (job, linked) in ["here", "all", "compress"].map(|j| [(j, false), (j, true)]).concat() {
            let t = tempfile::tempdir().unwrap();
            let _bin = crate::trash::TempBin::at(t.path());
            let src = t.folder("src");
            src.file("docs/a.txt", "new");
            // As in the copy of a CD.
            let shut = std::fs::Permissions::from_mode(0o500);
            std::fs::set_permissions(src.folder("shut"), shut).unwrap();
            t.file("real/docs/a.txt", "old");
            let pack = t.path().join("pack.tar");
            bsdtar(&src, &["-cf", pack.to_str().unwrap(), "docs", "shut"]);
            let d = t.path().join("d");
            match linked {
                true => std::os::unix::fs::symlink(t.path().join("real"), &d).unwrap(),
                false => std::fs::rename(t.path().join("real"), &d).unwrap(),
            }
            let got = match job {
                "compress" => {
                    let (tx, rx) = mpsc::channel();
                    let send = |ev| tx.send(ev).is_ok();
                    crate::compress::tests::compressed(&d.join("docs"), &Meter::default(), &send);
                    rx.try_iter().collect()
                }
                _ => {
                    let items =
                        vec![Archive { src: pack, here: job == "here", to: Some(d.clone()) }];
                    let yes = |taken| verdicts(taken, || Yes);
                    run_over(Listings::default(), items, Decision::Abort, &[], &yes).0
                }
            };
            let undo = got.into_iter().find_map(|ev| match ev {
                ArchiveEvent::Landed { undo: ForUndo::Entry(u), .. } => Some(*u),
                _ => None,
            });
            let there = || (names_in(&d), std::fs::read_to_string(d.join("docs/a.txt")).unwrap());
            let (undone, done) = ((vec!["docs".to_string()], "old".to_string()), there());
            assert_ne!(done, undone, "{job}");
            let undos = crate::undo::SharedUndo::at(t.path().join("history"));
            undos.push(undo.expect("an entry"));
            let bins = crate::trash::Bins::system().unwrap();
            let away = t.folder("away");
            away.folder("docs");
            for (redo, now) in [(false, undone), (true, done)] {
                crate::undo::tests::turned_past_a_link((&undos, redo), &bins, (&d, &away));
                assert_eq!(there(), now, "{job}, linked {linked}, redo {redo}");
            }
        }
    }

    fn left_in(got: &[ArchiveEvent]) -> Vec<(String, Why)> {
        (got.iter())
            .filter_map(|ev| match ev {
                ArchiveEvent::Left { left, .. } => Some(&left.named),
                _ => None,
            })
            .flatten()
            .map(|left| (left.path.to_str().unwrap().to_string(), left.why.clone()))
            .collect()
    }

    /// Extracts `pack` into `to` on this thread, for its hooks: a Yes to each folder and `file` to
    /// each file, then calls `answered`.
    fn run_here(
        (pack, to): (&Path, &Path),
        file: Answer,
        answered: &dyn Fn(),
    ) -> Vec<ArchiveEvent> {
        let _bin = crate::trash::TempBin::at(to.parent().unwrap());
        let (m, given) = (Meter::default(), Given::default());
        m.ask_on_failure();
        let got = std::cell::RefCell::new(Vec::new());
        let send = |ev| {
            match ev {
                ArchiveEvent::Taken(taken) => {
                    let mut asked = 0;
                    let verdicts = verdicts(taken, || {
                        asked += 1;
                        if asked == 1 { Yes } else { file }
                    });
                    lock(&given).verdicts = verdicts.unwrap();
                    answered();
                    m.decide(Decision::Retry);
                }
                ev => {
                    if matches!(ev, ArchiveEvent::Failed { .. }) {
                        m.decide(Decision::Skip);
                    }
                    got.borrow_mut().push(ev);
                }
            }
            true
        };
        let archive = Archive { src: pack.into(), here: true, to: Some(to.into()) };
        run(&[archive], (&Listings::default(), &given), Limits::of, &m, &send);
        got.into_inner()
    }

    /// `t/pack.tar` of `docs/a.txt`, `docs/b.txt` and `top.txt`, and folder `t/d` with the same.
    fn packed_over(t: &Path) -> (PathBuf, PathBuf) {
        let (d, src, pack) = (t.join("d"), t.join("src"), t.join("pack.tar"));
        for file in ["docs/a.txt", "docs/b.txt", "top.txt"] {
            src.file(file, "new");
            d.file(file, "old");
        }
        bsdtar(&src, &["-cf", pack.to_str().unwrap(), "docs", "top.txt"]);
        (pack, d)
    }

    #[test]
    fn a_link_put_in_the_place_of_a_folder_leads_no_file_out_or_in() {
        for file in [KeepBoth, Yes] {
            for (swapped, when) in [
                ("d/docs", "answered"),
                ("d/docs", "merging"),
                ("d/docs", "merged"),
                ("d/.pack.extracting", "answered"),
                ("d", "answered"),
                ("d", "looked"),
                ("d", "opened"),
            ] {
                let t = tempfile::tempdir().unwrap();
                let (pack, d) = packed_over(t.path());
                let away = t.path().join("away");
                away.file("docs/mine.txt", "mine");
                let mine = ["a.txt", "top.txt"].map(|file| away.file(file, "mine"));
                let before = tree(&away);
                let (at, aside) = (t.path().join(swapped), t.path().join("aside"));
                let to = away.clone();
                let swap = move || {
                    if !aside.exists() {
                        std::fs::rename(&at, &aside).unwrap();
                        std::os::unix::fs::symlink(&to, &at).unwrap();
                    }
                };
                if when == "merging" {
                    let hook = swap.clone();
                    crate::ops::BEFORE_ENTRY.set(Some(Box::new(move |_: &Path| hook())));
                }
                let swapping = std::cell::Cell::new(None);
                let got = run_here((&pack, &d), file, &|| match when {
                    "answered" => swap(),
                    "looked" | "opened" | "merged" => {
                        swapping.set(Some(dead::during(when, &d, swap.clone())));
                    }
                    _ => {}
                });
                crate::ops::BEFORE_ENTRY.set(None);
                if let Some(on) = swapping.take() {
                    on.join().unwrap();
                }
                assert!(d.with_file_name("aside").exists(), "{swapped} was swapped");
                assert_eq!(tree(&away), before, "{file:?}, {swapped}, {when}: {got:?}");
                let steps = got.iter().filter_map(|ev| match ev {
                    ArchiveEvent::Landed { undo: ForUndo::Entry(undo), .. } => Some(undo),
                    _ => None,
                });
                let steps = steps.flat_map(|undo| match &**undo {
                    Undoable::Batch(_, steps) => &steps[..],
                    _ => &[],
                });
                for step in steps {
                    let read = match step {
                        Undoable::Landed(_, read, _) => read.map(|l| l.id),
                        _ => None,
                    };
                    let of_mine = mine.iter().any(|at| read == crate::undo::file_id(at));
                    assert!(!of_mine, "{file:?}, {swapped}, {when}: {step:?}");
                }
            }
        }
    }

    #[test]
    fn a_link_put_in_the_place_of_the_folder_or_of_the_fresh_one_in_it_gets_nothing() {
        for (name, here) in [("docs.tar", false), ("a.txt.gz", false), ("a.txt.gz", true)] {
            for (swapped, when) in
                [("", "asked"), ("", "filling"), ("fresh", "filling"), ("fresh", "made")]
            {
                let case = format!("{name} {here} {swapped} {when}");
                let t = tempfile::tempdir().unwrap();
                t.path().file("src/docs/a.txt", "new");
                std::fs::set_permissions(
                    t.path().join("src/docs"),
                    PermissionsExt::from_mode(0o750),
                )
                .unwrap();
                bsdtar(&t.path().join("src"), &["-cf", "../docs.tar", "docs"]);
                lone(t.path(), "a.txt.gz", "gzip", b"new");
                let (d, away) = (t.path().folder("d"), t.path().join("away"));
                let own = folder_name(OsStr::new(name));
                away.join(&own).file("docs/mine.txt", "mine");
                away.file("docs/mine.txt", "mine");
                let mode = |p: &str| std::fs::metadata(away.join(p)).unwrap().permissions().mode();
                let (before, modes) = (tree(&away), [mode("docs"), mode(own.to_str().unwrap())]);
                let queued =
                    Archive { src: t.path().join(name), here, to: Some(d.clone()) }.target();
                let fresh = d.join(if here { staging(&own) } else { own.clone() });
                let at = if swapped.is_empty() { d.clone() } else { fresh.clone() };
                let (aside, to) = (t.path().join("aside"), away.clone());
                // Another folder of mine takes the name of the one just made.
                let mine = when == "made";
                let away = if mine { fresh.clone() } else { away };
                let swap = move || {
                    std::fs::rename(&at, &aside).unwrap();
                    match mine {
                        true => std::fs::rename(&to, &at).unwrap(),
                        false => std::os::unix::fs::symlink(&to, &at).unwrap(),
                    }
                };
                let swapping = (when != "asked").then(|| dead::during(when, &fresh, swap.clone()));
                if swapping.is_none() {
                    swap();
                }
                let (wake, woke) = crate::testfs::waker();
                let mut job = ArchiveJob::extract(vec![queued], Listings::default(), wake);
                let mut got = Vec::new();
                while !job.is_finished() {
                    woke.recv_timeout(Duration::from_secs(30)).expect("a wake");
                    job.meter().decide(Decision::Skip);
                    got.extend(job.poll());
                }
                if let Some(on) = swapping {
                    on.join().unwrap();
                }
                assert_eq!(tree(&away), before, "{case}: {got:?}");
                let mode = |p: &str| std::fs::metadata(away.join(p)).unwrap().permissions().mode();
                assert_eq!([mode("docs"), mode(own.to_str().unwrap())], modes, "{case}");
                let landed = got.iter().find_map(|ev| match ev {
                    ArchiveEvent::Landed { undo: ForUndo::Entry(undo), .. } => Some(undo),
                    _ => None,
                });
                assert_eq!(landed.is_some(), when == "filling", "{case}: {got:?}");
                if let (Some(undo), "") = (landed, swapped) {
                    let out = crate::undo::landed(&t.path().join("aside").join(&own));
                    let Undoable::Batch(_, steps) = &**undo else { panic!("{case}: {undo:?}") };
                    assert!(
                        matches!(&steps[..], [Undoable::Landed(at, l, _)] if *at == d.join(&own) && *l == out),
                        "{case}: {undo:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_folder_renamed_and_made_anew_during_the_question_gets_what_comes_out() {
        let t = tempfile::tempdir().unwrap();
        let (pack, d) = packed_over(t.path());
        let (aside, old) = (t.path().join("aside"), tree(&d));
        let got = run_here((&pack, &d), Yes, &|| {
            std::fs::rename(&d, &aside).unwrap();
            std::fs::create_dir(&d).unwrap();
        });
        assert_eq!(tree(&d), ["docs/a.txt=new", "docs/b.txt=new", "top.txt=new"], "{got:?}");
        assert_eq!(tree(&aside), old);
    }

    #[test]
    fn what_cannot_be_put_over_its_file_is_named_with_the_reason_and_the_rest_lands() {
        let t = tempfile::tempdir().unwrap();
        let (pack, d) = packed_over(t.path());
        t.path().file("src/docs/shut/x.txt", "new");
        bsdtar(&t.path().join("src"), &["-rf", "../pack.tar", "docs/shut"]);
        d.file("docs/shut/x.txt", "old");
        std::fs::set_permissions(d.join("docs/shut"), std::fs::Permissions::from_mode(0o555))
            .unwrap();
        let got = run_here((&pack, &d), Yes, &|| {});
        writable(&d, &["docs/shut"]);
        let denied = Why::Failed("Access is denied".into());
        assert_eq!(left_in(&got), [("docs/shut/x.txt".to_string(), denied)]);
        let landed = ["docs/a.txt=new", "docs/b.txt=new", "docs/shut/x.txt=old", "top.txt=new"];
        assert_eq!(tree(&d), landed);
    }

    #[test]
    fn a_drive_pulled_out_during_the_puts_is_the_reason_and_the_hidden_folder_is_named() {
        let t = tempfile::tempdir().unwrap();
        let (pack, d) = packed_over(t.path());
        let stick = d.clone();
        // FAT then finds nothing where it cannot read.
        crate::ops::BEFORE_ENTRY.set(Some(Box::new(move |_: &Path| {
            crate::places::PULLED.set(Some(stick.clone()));
            let _ = std::fs::remove_file(stick.join("top.txt"));
        })));
        let got = run_here((&pack, &d), Yes, &|| {});
        crate::ops::BEFORE_ENTRY.set(None);
        crate::places::PULLED.set(None);
        let away = Why::Failed("the drive d is not connected".into());
        assert!(left_in(&got).contains(&("top.txt".to_string(), away)), "{got:?}");
        let half = d.join(".pack.extracting");
        assert!(
            (got.iter()).any(
                |ev| matches!(ev, ArchiveEvent::Unfinished { paths, .. } if *paths == [&*half])
            ),
            "{got:?}"
        );
    }

    /// Each file below `dir` with its text, and each link with its own.
    fn tree(dir: &Path) -> Vec<String> {
        let mut found = Vec::new();
        for name in names_in(dir) {
            let at = dir.join(&name);
            match std::fs::read_link(&at) {
                Ok(says) => found.push(format!("{name}>{}", says.display())),
                Err(_) if at.is_dir() => {
                    found.extend(tree(&at).into_iter().map(|below| format!("{name}/{below}")));
                }
                Err(_) => {
                    found.push(format!("{name}={}", std::fs::read_to_string(&at).unwrap()));
                }
            }
        }
        found
    }
}
