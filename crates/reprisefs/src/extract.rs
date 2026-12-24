//! Extracting archives with `bsdtar` (zip, 7z, tar), never with `-P`, each into a fresh folder;
//! docs/security.md "Extracting archives" has the rules.

use crate::archive::Key;
use crate::names;
use crate::ops::{LeftOut, Why};
use crate::progress::{Asked, Cause, Decision, Meter, Phase, Totals};
use crate::undo::Undoable;
use reprisekit::controls::msgbox::Message;
use reprisekit::tr;
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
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
        tr!(
            "left-out-extract",
            name = name,
            count = count,
            items = items
        )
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

const SLICE_MS: i32 = 50;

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
    let tools: std::collections::BTreeSet<&str> = (names.into_iter())
        .map(|name| unpacker(name).unwrap_or("bsdtar"))
        .collect();
    tools.into_iter().all(installed)
}

/// An archive menu's extract rows, the same in Explorer and on the desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtractAt {
    All,
    Here,
    Folder,
}

impl ExtractAt {
    /// Its word on Explorer's `--extract` command line.
    pub fn arg(self) -> &'static str {
        match self {
            ExtractAt::All => "all",
            ExtractAt::Here => "here",
            ExtractAt::Folder => "to",
        }
    }

    pub fn from_arg(arg: &str) -> Option<ExtractAt> {
        [ExtractAt::All, ExtractAt::Here, ExtractAt::Folder]
            .into_iter()
            .find(|a| a.arg() == arg)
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

/// What an archive's listing holds.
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

#[derive(Debug)]
pub enum ArchiveEvent {
    /// Archive `index` is out, into `into`; a compression's zip landed at `into`.
    Landed {
        index: usize,
        into: PathBuf,
        undo: ForUndo,
    },
    /// Entries Extract Here left out, as the folder holds their names, or those a compression did,
    /// by their paths in its items' folder. Comes just before the [`ArchiveEvent::Landed`], if one
    /// comes.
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
    /// An encrypted zip: the job waits for a password ([`ArchiveJob::unlock`]).
    Locked {
        index: usize,
        ask: Ask,
    },
    /// A Delete inside a zip deleted nothing, as Undo could not take it back: the host may ask to
    /// delete for good ([`crate::zipwrite::Keep::ForGood`]).
    Unkept {
        no_undo: crate::zipwrite::NoUndo,
    },
    Finished,
}

/// What an archive or a write into a zip that landed leaves for Undo ([`ArchiveEvent::Landed`]).
#[derive(Debug)]
pub enum ForUndo {
    /// A zip made, a copy, a save into a zip, or a folder made that could not be read back.
    Nothing,
    /// The entry that takes back the folder it made or what it put into a zip.
    Entry(Box<Undoable>),
    /// No entry, though it rewrote the zip: the host explains that to the Deletes there
    /// ([`crate::undo::SharedUndo::explain`]).
    Rewrote(std::path::PathBuf, crate::undo::Rewrote),
    /// It merged or replaced what was there, or changed a zip's password: Undo must not pass it.
    Barrier,
}

/// The folders a job lands things in, each opened before its first write there for the flush at the
/// end ([`crate::jobs::flush_at_end`]).
#[derive(Default)]
pub(crate) struct Flushes(Vec<(PathBuf, std::io::Result<std::fs::File>, bool)>);

impl Flushes {
    pub(crate) fn before(&mut self, dir: &Path) {
        if !self.0.iter().any(|(d, _, _)| d == dir) {
            let opened = crate::jobs::open_for_flush(dir);
            self.0.push((dir.to_path_buf(), opened, false));
        }
    }

    pub(crate) fn landed(&mut self, dir: &Path) {
        (self.0.iter_mut())
            .filter(|(d, _, _)| d == dir)
            .for_each(|(_, _, landed)| *landed = true);
    }

    /// Waits until each drive something landed on holds it, and sends the first failure
    /// ([`ArchiveEvent::Unflushed`]). A cancelled job waits for none.
    pub(crate) fn end(self, m: &Meter, send: &dyn Fn(ArchiveEvent) -> bool) {
        let mut unflushed = None;
        for (dir, opened, _) in self.0.into_iter().filter(|(_, _, landed)| *landed) {
            if m.cancelled() {
                break;
            }
            let failed = crate::jobs::flush_at_end(m, &dir, opened, &|| {});
            unflushed = unflushed.or(failed);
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

/// A password on its way from the host to the job's thread.
type Given = Arc<Mutex<Option<Key>>>;

/// Why an archive did not come out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    Climbs(String),
    /// Why Reprise will not extract it.
    Refused(String),
    /// An encrypted zip, read with no password.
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
    /// Lists every archive first (the totals; an entry landing outside refuses its archive), then
    /// extracts each in order on a thread. A failed archive holds the job for a [`Decision`].
    pub fn extract(items: Vec<Archive>, wake: impl Fn() + Send + 'static) -> ArchiveJob {
        ArchiveJob::extract_within(items, Limits::of, wake)
    }

    /// [`ArchiveJob::extract`], `limits` saying how much each folder takes.
    pub(crate) fn extract_within(
        items: Vec<Archive>,
        limits: fn(&Path) -> Limits,
        wake: impl Fn() + Send + 'static,
    ) -> ArchiveJob {
        let meter = Arc::new(Meter::default());
        meter.ask_on_failure();
        let given = Given::default();
        let to_take = given.clone();
        let mut job = ArchiveJob::on_thread("reprisefs-extract", meter, wake, move |m, send| {
            run(&items, &to_take, limits, m, send)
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
        let spawned = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                body(&m, &|ev| {
                    let sent = tx.send(ev).is_ok();
                    wake();
                    sent
                })
            });
        // A job with no thread ends with a failure, read at the host's next wake.
        if let Err(e) = spawned {
            log::error!("reprisefs: cannot spawn {name}: {e}");
            let text = tr!("job-no-thread", why = e.to_string());
            let _ = failed.send(ArchiveEvent::Failed {
                index: 0,
                text,
                why: None,
            });
        }
        ArchiveJob {
            events,
            meter,
            finished: false,
            given: Given::default(),
        }
    }

    /// Answers `asked`'s [`ArchiveEvent::Locked`]; None, for a cancelled box, refuses the archive.
    pub fn unlock(&self, key: Option<Key>, asked: Asked) {
        *self.given.lock().unwrap_or_else(PoisonError::into_inner) = key;
        asked.answer(Decision::Retry);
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
    items: &[Archive],
    given: &Given,
    limits: fn(&Path) -> Limits,
    m: &Meter,
    send: &dyn Fn(ArchiveEvent) -> bool,
) {
    let name = |a: &Archive| a.src.file_name().unwrap_or_default().to_owned();
    let mut lists: Vec<Result<Listed, Failure>> = Vec::new();
    let mut keys: Vec<Vec<Key>> = vec![Vec::new(); items.len()];
    let mut apart: Vec<Vec<Apart>> = vec![Vec::new(); items.len()];
    for (index, a) in items.iter().enumerate() {
        m.set_current(&name(a));
        let listed = list_unlocked((index, &a.src), &mut keys[index], given, m, send);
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
    while let Some(a) = items.get(index) {
        if m.hold().is_err() {
            break;
        }
        m.set_at(index);
        m.set_current(&name(a));
        if std::mem::take(&mut again) && lists[index].is_err() {
            lists[index] = list_unlocked((index, &a.src), &mut keys[index], given, m, send);
            if let Ok(l) = &lists[index] {
                m.add_totals(measure(a, l));
            }
        }
        let dir = a.to.as_deref().or(a.src.parent()).unwrap_or(Path::new("/"));
        flushes.before(dir);
        let r = match &lists[index] {
            Ok(l) => loop {
                let mut failed = Vec::new();
                let on = (a, keys[index].as_slice(), apart[index].as_slice());
                match extract(on, &mut failed, m, done, *l, limits) {
                    Err(Failure::WrongKey) if keys[index].len() < MOST_KEYS => {
                        match ask_key(index, Ask::Another, given, m, send) {
                            Ok(typed) => {
                                keys[index].push(typed);
                                go_apart(&mut apart[index], failed, keys[index].len() - 1);
                            }
                            Err(Failure::Locked) => break Err(Failure::WrongKey),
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
        let ev = match r {
            Ok(Extracted { into, made, left }) => {
                flushes.landed(dir);
                if !left.is_empty() && !send(ArchiveEvent::Left { index, left }) {
                    return;
                }
                ArchiveEvent::Landed {
                    undo: match made {
                        true => crate::undo::landed(&into).map_or(ForUndo::Nothing, |l| {
                            ForUndo::Entry(Box::new(Undoable::Extracted(into.clone(), l)))
                        }),
                        false => ForUndo::Barrier,
                    },
                    index,
                    into,
                }
            }
            Err(_) if m.cancelled() => break,
            Err(e) => ArchiveEvent::Failed {
                index,
                text: e.text(&name(a).to_string_lossy()),
                why: Some(e.why()),
            },
        };
        let failed = matches!(ev, ArchiveEvent::Failed { .. });
        if failed {
            m.ask(why);
        }
        if !send(ev) {
            return;
        }
        if failed {
            match m.decision() {
                Decision::Retry => {
                    again = true;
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
    send(ArchiveEvent::Finished);
}

/// What `a`, listed as `l`, counts on the bar: a lone compressed file, whose size inside is not
/// known, by the bytes it takes.
fn measure(a: &Archive, l: &Listed) -> Totals {
    let lone = unpacker(a.src.file_name().unwrap_or_default()).is_some();
    Totals {
        bytes: match lone {
            true => crate::archive::archive_bytes(&a.src),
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

/// [`list`], asking the host for an encrypted zip's password ([`ArchiveEvent::Locked`]) until
/// one opens it, which `keys` keeps, or the host gives none.
fn list_unlocked(
    (index, archive): (usize, &Path),
    keys: &mut Vec<Key>,
    given: &Given,
    m: &Meter,
    send: &dyn Fn(ArchiveEvent) -> bool,
) -> Result<Listed, Failure> {
    let mut ask = Ask::First;
    loop {
        match list(archive, !keys.is_empty(), m) {
            Err(Failure::Locked) => {}
            listed => return listed,
        }
        let typed = ask_key(index, ask, given, m, send)?;
        match crate::archive::try_key(archive, &typed, m) {
            Ok(true) => keys.push(typed),
            Ok(false) => ask = Ask::Wrong,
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
    let typed = given.lock().unwrap_or_else(PoisonError::into_inner).take();
    if decided != Decision::Retry {
        return Err(Failure::Cancelled);
    }
    typed.ok_or(Failure::Locked)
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
    let budget = crate::archive::cpu_secs(crate::archive::archive_bytes(archive));
    match listing(&list_argv(archive), budget, m) {
        Err(Failure::Tool(why)) if crate::archive::locked(why.as_bytes()) => {
            Err(Failure::Refused(tr!("archive-locked")))
        }
        listed => listed,
    }
}

/// Refuses an entry that lands outside, and drains stderr on a thread so a chatty listing cannot
/// fill that pipe and stall.
fn listing(argv: &[OsString], cpu_secs: u64, m: &Meter) -> Result<Listed, Failure> {
    let mut child = spawn_with(argv, true, |cmd| {
        // The dates in the C locale's three words.
        c_locale(cmd, "LC_TIME", std::env::var_os("LC_ALL"));
        crate::archive::limit(cmd, cpu_secs, None);
    })?;
    let out = child.stdout.take().ok_or_else(no_pipe)?;
    let mut err = child.stderr.take().ok_or_else(no_pipe)?;
    let drain = std::thread::spawn(move || tail(&mut err, STDERR_TAIL));
    let mut got = Listed::default();
    let mut climbs = None;
    let mut unread = false;
    let read = lines(&mut child, out, m, |line| {
        let Some((kind, size, rest)) = listed_line(line) else {
            unread = true;
            return true;
        };
        let cut = |sep: &[u8]| {
            (rest.windows(sep.len()))
                .position(|w| w == sep)
                .map_or(rest, |at| &rest[..at])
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
    let mut rest = line;
    let mut words = [&line[..0]; 8];
    for w in &mut words {
        rest = &rest[rest.iter().position(|&b| b != b' ')?..];
        (*w, rest) = rest.split_at(rest.iter().position(|&b| b == b' ')?);
    }
    let kind = *words[0].first()?;
    let size = match kind {
        b'c' | b'b' if words[4].contains(&b',') => 0,
        _ => std::str::from_utf8(words[4]).ok()?.parse().ok()?,
    };
    Some((kind, size, rest.strip_prefix(b" ")?))
}

fn top_name(entry: &[u8]) -> Option<&[u8]> {
    Path::new(OsStr::from_bytes(entry))
        .components()
        .find_map(|c| match c {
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

#[derive(Debug, PartialEq, Eq)]
struct Extracted {
    into: PathBuf,
    /// Whether it made `into`.
    made: bool,
    /// The entries whose names Extract Here found taken.
    left: LeftOut,
}

impl Extracted {
    fn made(into: PathBuf) -> Extracted {
        Extracted {
            into,
            made: true,
            left: LeftOut::default(),
        }
    }
}

/// Extracts `a`, the bar standing at `before`, into a fresh folder that Extract to keeps
/// and Extract Here merges into place. The entries of `apart` come out in runs of their own, each
/// with only the key it names; on [`Failure::WrongKey`], `failed` holds those to try alone with the
/// next key. docs/security.md "Extracting archives" has the rules.
fn extract(
    (a, keys, apart): (&Archive, &[Key], &[Apart]),
    failed: &mut Vec<Vec<u8>>,
    m: &Meter,
    before: Totals,
    listed: Listed,
    limits: fn(&Path) -> Limits,
) -> Result<Extracted, Failure> {
    let dir = (a.to.as_deref())
        .or(a.src.parent())
        .ok_or_else(|| Failure::Tool(tr!("extract-no-folder")))?;
    limits(dir).admit(listed)?;
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let here = a.here && !kept_apart(listed, dir, home.as_deref());
    let name = folder_name(a.src.file_name().unwrap_or_default());
    let (into, made) = make_folder(dir, &if here { staging(&name) } else { name.clone() })?;
    let remove = || discard(&into, made);
    let undo = |e: Failure| {
        remove();
        e
    };
    // The walks after bsdtar go by full path; a listed path that cannot fit in one is refused here.
    if into.as_os_str().len() + 1 + listed.longest >= libc::PATH_MAX as usize {
        return Err(undo(Failure::Refused(tr!("extract-path-too-long"))));
    }
    if let Some(tool) = unpacker(a.src.file_name().unwrap_or_default()) {
        let file = into.join(&name);
        unpack(tool, &a.src, &file, limits(dir), (m, before)).map_err(undo)?;
        if !here {
            return Ok(Extracted::made(into));
        }
        let landed = set_apart(dir, &file, &name).map_err(undo)?;
        remove();
        return Ok(Extracted::made(landed));
    }
    let runs = runs(&extract_argv(&a.src, &into), keys, apart);
    let encrypted = match keys.is_empty() {
        true => Vec::new(),
        false => crate::archive::zip_locked_names(&a.src).unwrap_or_default(),
    };
    let budget = crate::archive::archive_bytes(&a.src).saturating_add(listed.bytes);
    // The runs share one CPU limit.
    let cpu = crate::archive::cpu_secs(budget);
    let mut cpu_spent = 0u64;
    let io = |e: std::io::Error| Failure::of(&e);
    let into_fd = crate::ops::at::c_path(&into)
        .and_then(|p| crate::ops::at::open_dir(crate::ops::at::cwd(), &p, true))
        .map_err(io)
        .map_err(undo)?;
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
    for (argv, keys, alone) in &runs {
        let mut child = spawn_keyed(argv, false, keys, |cmd| {
            english_errors(cmd);
            crate::archive::limit(
                cmd,
                cpu.saturating_sub(cpu_spent).max(1),
                Some(listed.bytes),
            );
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
            let allowed = (listed.bytes)
                .saturating_add(said_bytes.get())
                .saturating_add(WRITE_SLACK);
            spent.get().saturating_add(w) > allowed
        };
        // Without a write count (no /proc, or one that does not show it), each entry bsdtar
        // reports is measured once as it lands instead. A count lost mid-run starts that from
        // what landed, and the count is still read each tick, as it is cumulative should it come
        // back.
        let counted = std::cell::Cell::new(wrote().is_some());
        // A run measured by what lands starts from what the runs before it wrote.
        if !counted.get() && spent.get() > 0 {
            let mut landed = landed.borrow_mut();
            if catch_up(&into, &mut landed).is_err() || landed.bytes > listed.bytes {
                stop();
            }
        }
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
            match now.map(is_past) {
                Some(true) => stop(),
                Some(false) => {}
                None if counted.get() => {
                    counted.set(false);
                    let mut landed = landed.borrow_mut();
                    if catch_up(&into, &mut landed).is_err() || landed.bytes > listed.bytes {
                        stop();
                    }
                }
                None => {}
            }
            let bytes = match now {
                Some(w) => (spent.get().saturating_add(w)).saturating_sub(said_bytes.get()),
                None => landed.borrow().bytes,
            };
            count(Totals {
                bytes: bytes.min(listed.bytes),
                ..out.get()
            });
        };
        let read = lines_ticking(
            &mut child,
            err,
            m,
            |line| {
                said_bytes.set(said_bytes.get() + line.len() as u64 + 1);
                match line.strip_prefix(b"x ") {
                    Some(entry) => {
                        m.set_current(OsStr::from_bytes(without_asks(entry)));
                        let done = out.get();
                        count(Totals {
                            items: done.items + 1,
                            ..done
                        });
                        // bsdtar ends an entry's line once it is written, with `: why` when that
                        // failed. A name holding `: ` is told apart by having landed.
                        let fails = entry.windows(2).any(|w| w == b": ");
                        let measured = !counted.get() && !past.get();
                        let stat = (fails || measured)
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
        let why = and_others(
            said(&first.unwrap_or_default(), &tr!("archive-unread")),
            others,
        );
        return Err(undo(Failure::Tool(why)));
    }
    let modes = open_up(&into).map_err(io).map_err(undo)?;
    // What landed holds whatever the write count or the reported entries missed.
    if landed_bytes(&into).map_err(io).map_err(undo)? > listed.bytes {
        return Err(undo(Failure::Refused(tr!("archive-more-than-listed"))));
    }
    let reach = leads_out(&into).map_err(io).map_err(undo)?;
    if let Some(entry) = reach.out {
        return Err(undo(Failure::Refused(tr!(
            "extract-link-out",
            entry = entry
        ))));
    }
    // Merged into `dir`, a link to nothing in the archive could name what `dir` already holds.
    if !here || reach.dangles {
        let into = match here {
            true => set_apart(dir, &into, &name).map_err(undo)?,
            false => into.clone(),
        };
        if let Err(e) = set_modes(&into, &modes, |_| true) {
            discard(&into, made);
            return Err(io(e));
        }
        return Ok(Extracted::made(into));
    }
    let merged = merge_into(&into, dir);
    if let Ok((moved, _)) = &merged {
        let landed = |rel: &Path| moved.iter().any(|m| rel.starts_with(m));
        if let Err(e) = set_modes(dir, &modes, landed) {
            log::warn!(
                "reprisefs: cannot set the folder modes of {}: {e}",
                a.src.display()
            );
        }
    }
    if !matches!(merged, Err(Failure::Kept(_))) {
        remove();
    }
    merged.map(|(_, left)| Extracted {
        into: dir.to_path_buf(),
        made: false,
        left,
    })
}

/// `to` takes `src`'s date and at most the bytes `limits` allows. Only its owner reads it until it
/// is whole and takes `src`'s permissions, less execute and what its folder denies: that one was
/// made under the umask, and a drive without modes shows every file as open to all. The bar, at
/// `before`, moves with what the tool has read of `src`.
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
    let cpu =
        crate::archive::cpu_secs(crate::archive::archive_bytes(src).saturating_add(limits.bytes));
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
    let mut child = spawn_io(&argv, (from.into(), stdout.into()), |cmd| {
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
        out.set_modified(date).map_err(io)?;
        // Refused where the file system holds no modes (FAT); the file is no more open than it was.
        let mode = meta.mode() & folder.mode() & 0o666;
        let _ = out.set_permissions(PermissionsExt::from_mode(mode));
        return Ok(());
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
    Err(Failure::Tool(said(
        &last,
        &tr!("extract-tool-failed", tool = tool),
    )))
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
        all.extend([
            "--exclude".into(),
            crate::archive::excluding(path.as_bytes()),
        ]);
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
fn set_apart(dir: &Path, from: &Path, name: &OsStr) -> Result<PathBuf, Failure> {
    use crate::ops::at::{c_name, c_path, cwd, open_dir, rename_free};
    let io = |e: std::io::Error| Failure::of(&e);
    let at = open_dir(cwd(), &c_path(dir).map_err(io)?, true).map_err(io)?;
    let held = c_path(from.parent().unwrap_or(dir)).map_err(io)?;
    let held = open_dir(cwd(), &held, true).map_err(io)?;
    let from = c_name(from.file_name().unwrap_or_default()).map_err(io)?;
    loop {
        let free = names::first_free(name, |c| dir.join(c).symlink_metadata().is_ok());
        match rename_free(held.as_fd(), &from, at.as_fd(), &c_name(&free).map_err(io)?) {
            Ok(()) => return Ok(dir.join(free)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io(e)),
        }
    }
}

/// The hidden folder Extract Here fills before moving its entries into place.
fn staging(name: &OsStr) -> OsString {
    let mut s = OsString::from(".");
    s.push(name);
    s.push(".extracting");
    s
}

/// Where the entries under a folder just extracted into lead.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Reach {
    /// The first link that does not resolve beneath it, or file with a hard link from elsewhere.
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
            } else if let Ok(meta) = e.metadata()
                && meta.nlink() > 1
            {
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
    let e = match open_resolved(
        base.as_fd(),
        &c_path(rel)?,
        libc::O_PATH,
        libc::RESOLVE_BENEATH,
    ) {
        Ok(_) => return Ok(Resolves::Beneath),
        Err(e) => e,
    };
    match e.raw_os_error() {
        Some(libc::EXDEV | libc::EACCES) => Ok(Resolves::Outside),
        Some(libc::ENOENT | libc::ELOOP | libc::ENOTDIR) => Ok(Resolves::Nothing),
        _ => Err(e),
    }
}

/// Move `from`'s entries into `to`, merging folders (never through a link) and refusing over a
/// non-folder; returns the moved paths and the entries whose names `to` holds, which stay. A failure
/// moves them back, or `Kept` says some stayed.
fn merge_into(from: &Path, to: &Path) -> Result<(Vec<PathBuf>, LeftOut), Failure> {
    use crate::ops::at::{c_path, cwd, open_dir, rename_free};
    let io = |e: std::io::Error| Failure::of(&e);
    let from_fd = open_dir(cwd(), &c_path(from).map_err(io)?, true).map_err(io)?;
    let to_fd = open_dir(cwd(), &c_path(to).map_err(io)?, true).map_err(io)?;
    let (mut moved, mut left) = (Vec::new(), LeftOut::default());
    let top = Path::new("");
    let merged = merge_at(from_fd.as_fd(), to_fd.as_fd(), top, &mut moved, &mut left);
    let Err(why) = merged else {
        return Ok((moved, left));
    };
    let back = |rel: &Path| -> std::io::Result<()> {
        let parent = rel.parent().unwrap_or(Path::new(""));
        let name = crate::ops::at::c_name(rel.file_name().unwrap_or_default())?;
        let there = steps(to_fd.as_fd(), parent)?;
        let here = steps(from_fd.as_fd(), parent)?;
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

/// Folder `rel` under `base`, each step opened without following a link.
fn steps(base: std::os::fd::BorrowedFd, rel: &Path) -> std::io::Result<std::os::fd::OwnedFd> {
    use crate::ops::at::{c_name, open_dir};
    let mut at = open_dir(base, c".", false)?;
    for part in rel.components() {
        at = open_dir(at.as_fd(), &c_name(part.as_os_str())?, false)?;
    }
    Ok(at)
}

/// [`merge_into`] of the folder open as `from`, `rel` under the archive's top, into `to`; an entry
/// that fails is named by its path under the top ([`crate::ops::in_tree`]).
fn merge_at(
    from: std::os::fd::BorrowedFd,
    to: std::os::fd::BorrowedFd,
    rel: &Path,
    moved: &mut Vec<PathBuf>,
    left: &mut LeftOut,
) -> Result<(), Failure> {
    use crate::ops::at::{open_dir, rename_free};
    let io = |rel: &Path, e| Failure::of(&crate::ops::in_tree(rel, e));
    for (name, is_dir) in crate::ops::entries_at(from).map_err(|e| io(rel, e))? {
        let rel = rel.join(OsStr::from_bytes(name.to_bytes()));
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
            Failure::Refused(tr!(
                "extract-not-a-folder",
                folder = rel.display().to_string()
            ))
        })?;
        let here = open_dir(from, &name, false).map_err(|e| io(&rel, e))?;
        merge_at(here.as_fd(), there.as_fd(), &rel, moved, left)?;
    }
    Ok(())
}

/// The first free folder `name`, `name (2)`... made in `dir`, with its device and inode.
fn make_folder(dir: &Path, name: &OsStr) -> Result<(PathBuf, crate::undo::FileId), Failure> {
    use std::os::unix::fs::MetadataExt;
    loop {
        let free = names::first_free(name, |c| dir.join(c).symlink_metadata().is_ok());
        let path = dir.join(free);
        match std::fs::create_dir(&path).and_then(|()| std::fs::symlink_metadata(&path)) {
            Ok(m) => return Ok((path, (m.dev(), m.ino()))),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Failure::of(&e)),
        }
    }
}

pub(crate) fn no_pipe() -> Failure {
    Failure::Tool(tr!("extract-no-output"))
}

/// The bytes of a tool's stderr kept for [`said`], which reads only its last line.
pub(crate) const STDERR_TAIL: usize = 4096;

/// Reads `r` to its end, keeping only its last `cap` bytes.
pub(crate) fn tail(r: &mut impl Read, cap: usize) -> Vec<u8> {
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
        if kept.len() > 2 * cap {
            kept.drain(..kept.len() - cap);
        }
    }
    kept.drain(..kept.len().saturating_sub(cap));
    kept
}

/// The line bsdtar ends on after an error it went past, which says nothing of the error.
pub(crate) const DELAYED: &str = "Error exit delayed from previous errors";

/// How bsdtar says that a file is no archive. It takes a text of one word for a list of files.
const UNKNOWN: [&str; 2] = ["Unrecognized archive format", "in mtree specification"];

/// Without its own name, or `fallback` when it said nothing. An unknown format is worded here.
pub(crate) fn said(stderr: &[u8], fallback: &str) -> String {
    let text = String::from_utf8_lossy(stderr);
    let line = text
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty() && !l.contains(DELAYED))
        .unwrap_or("");
    let line = line.strip_prefix("bsdtar: ").unwrap_or(line).trim();
    match line {
        "" => fallback.into(),
        l if UNKNOWN.iter().any(|u| l.contains(u)) => tr!("archive-unknown"),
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

/// `path` replaces the `PATH` `argv` is looked up in.
pub(crate) fn spawn(
    argv: &[OsString],
    stdout: bool,
    path: Option<&OsStr>,
) -> Result<Child, Failure> {
    spawn_with(argv, stdout, |cmd| {
        if let Some(path) = path {
            cmd.env("PATH", path);
        }
    })
}

/// The child has no terminal, a stdin it cannot read, and dies with the thread that started it.
pub(crate) fn spawn_with(
    argv: &[OsString],
    stdout: bool,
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
    spawn_io(argv, (stdin, stdout), env)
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
    env: impl FnOnce(&mut Command),
) -> Result<Child, Failure> {
    if keys.is_empty() {
        return spawn_with(argv, stdout, env);
    }
    let stdout = match stdout {
        true => Stdio::piped(),
        false => Stdio::null(),
    };
    spawn_keyed_io(argv, stdout, keys, env)
}

/// [`spawn_keyed`] writing to `stdout`, with at least one key.
pub(crate) fn spawn_keyed_io(
    argv: &[OsString],
    stdout: Stdio,
    keys: &[Key],
    env: impl FnOnce(&mut Command),
) -> Result<Child, Failure> {
    use std::io::Write;
    use std::os::unix::process::CommandExt;
    let tool = |e: std::io::Error| Failure::of(&e);
    let (read, mut write) = std::io::pipe().map_err(tool)?;
    // [`MOST_KEYS`] lines take up to 8 KiB. A pipe gets 64 KiB, or one page once the user's pipes
    // pass `pipe-user-pages-soft`: it asks for room, and the writes never block, failing
    // instead when the room is not given.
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
    spawn_io(argv, (Stdio::from(read), stdout), |cmd| {
        env(cmd);
        // SAFETY: fcntl is async-signal-safe, and `held` stays open until the spawn returns.
        unsafe {
            cmd.pre_exec(move || match libc::fcntl(fd, libc::F_SETFD, 0) {
                -1 => Err(std::io::Error::last_os_error()),
                _ => Ok(()),
            });
        }
    })
}

/// [`spawn_with`] reading and writing the `(stdin, stdout)` given, stderr piped.
pub(crate) fn spawn_io(
    argv: &[OsString],
    (stdin, stdout): (Stdio, Stdio),
    env: impl FnOnce(&mut Command),
) -> Result<Child, Failure> {
    use std::os::unix::process::CommandExt;
    let mut cmd = Command::new(&argv[0]);
    env(&mut cmd);
    // No terminal also means no terminal's signals, so the child dies with the thread that
    // started it instead. SAFETY: setsid and prctl are async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            Ok(())
        });
    }
    cmd.args(&argv[1..]).stdin(stdin).stdout(stdout);
    cmd.stderr(Stdio::piped());
    cmd.spawn().map_err(|e| {
        let package = crate::sysinfo::family().pick("libarchive", "libarchive-tools");
        Failure::Tool(tr!(
            "extract-no-bsdtar",
            why = e.to_string(),
            package = package
        ))
    })
}

/// The longest line [`lines`] takes: an output with a longer one is no listing.
const MAX_LINE: usize = 1 << 20;

/// Feeds each line of `out` to `each` until it ends, `each` says stop or `m` is cancelled
/// (`Ok(false)`). The child is stopped while `m` is paused.
pub(crate) fn lines(
    child: &mut Child,
    out: impl Read + AsRawFd,
    m: &Meter,
    each: impl FnMut(&[u8]) -> bool,
) -> std::io::Result<bool> {
    lines_ticking(child, out, m, each, |_| {})
}

/// [`lines`], calling `tick` with the start of the next line at least every [`SLICE_MS`] while the
/// child is unreaped. A line past [`MAX_LINE`] is an error.
pub(crate) fn lines_ticking(
    child: &mut Child,
    out: impl Read + AsRawFd,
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
    Written {
        from,
        total,
        packed,
    }: Written,
) -> (std::io::Result<bool>, Vec<u8>) {
    let pid = child.id();
    let items = std::cell::Cell::new(0u64);
    let read = std::cell::Cell::new(io_count(pid, "rchar"));
    let settle = || {
        let done = u128::from(total.bytes) * u128::from(items.get());
        let share = (done / u128::from(total.items.max(1))) as u64;
        let bytes = match read.get() {
            Some(read) if packed => read.max(share),
            Some(read) => read,
            None => share,
        };
        m.settle(Totals {
            items: items.get(),
            bytes: from + bytes.min(total.bytes),
        });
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

/// Ends with `out` (`Ok(true)`), or when `each` says stop or `m` is cancelled (`Ok(false)`). Calls
/// `tick` at least every [`SLICE_MS`] while the child is unreaped; the child is stopped while `m`
/// is paused.
pub(crate) fn chunks(
    child: &mut Child,
    mut out: impl Read + AsRawFd,
    m: &Meter,
    mut each: impl FnMut(&[u8]) -> bool,
    mut tick: impl FnMut(),
) -> std::io::Result<bool> {
    let fd = out.as_raw_fd();
    let pid = child.id() as libc::pid_t;
    let mut stopped = false;
    let mut buf = vec![0u8; 64 * 1024];
    let read = loop {
        if m.cancelled() {
            break Ok(false);
        }
        if m.paused() != stopped {
            stopped = !stopped;
            let sig = if stopped {
                libc::SIGSTOP
            } else {
                libc::SIGCONT
            };
            // SAFETY: `pid` is our own unreaped child, so the id names no other process.
            unsafe { libc::kill(pid, sig) };
        }
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `pfd` is one valid pollfd for the duration of the call.
        let ready = unsafe { libc::poll(&mut pfd, 1, SLICE_MS) };
        tick();
        if ready == 0 {
            continue;
        }
        if ready < 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            break Err(e);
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
        let _ = child.wait();
        return match read {
            Err(e) => Err(Failure::of(e)),
            _ => Err(Failure::Cancelled),
        };
    }
    child.wait().map_err(|e| Failure::of(&e))
}

/// Each file counts once however many links it has. No link is followed.
fn landed_bytes(root: &Path) -> std::io::Result<u64> {
    let mut bytes = 0u64;
    landed_files(root, false, |st| {
        bytes = bytes.saturating_add(st.st_size as u64)
    })?;
    Ok(bytes)
}

/// For a write count that goes mid-run. Passes over a folder it may not list: bsdtar sets a
/// folder's mode only as it closes the archive, so such a folder takes no more writes, and the
/// check after `open_up` measures what it holds.
fn catch_up(into: &Path, landed: &mut Landed) -> std::io::Result<()> {
    landed_files(into, true, |st| {
        landed.add(st);
    })
}

/// Walks as [`landed_bytes`]. With `skip_unreadable`, a folder it may not list or whose entries it
/// may not stat is passed over whole.
fn landed_files(
    root: &Path,
    skip_unreadable: bool,
    mut each: impl FnMut(&libc::stat),
) -> std::io::Result<()> {
    use crate::ops::at::{c_path, cwd, open_dir, stat_at};
    let gone = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    let shut =
        |e: &std::io::Error| skip_unreadable && e.kind() == std::io::ErrorKind::PermissionDenied;
    let mut seen = std::collections::HashSet::new();
    // A folder still to list holds its parent's descriptor, so about one is open per level.
    let mut pending = Vec::new();
    let mut next = Some(std::rc::Rc::new(open_dir(cwd(), &c_path(root)?, true)?));
    while let Some(fd) = next.take() {
        let read = || -> std::io::Result<_> {
            let (mut files, mut folders) = (Vec::new(), Vec::new());
            for (name, _) in crate::ops::entries_at(fd.as_fd())? {
                let st = match stat_at(fd.as_fd(), &name) {
                    Err(e) if gone(&e) => continue,
                    st => st?,
                };
                match st.st_mode & libc::S_IFMT {
                    libc::S_IFDIR => folders.push(name),
                    libc::S_IFREG => files.push(st),
                    _ => {}
                }
            }
            Ok((files, folders))
        };
        match read() {
            Err(e) if shut(&e) => {}
            read => {
                let (files, folders) = read?;
                for st in files {
                    if st.st_nlink == 1 || seen.insert((st.st_dev, st.st_ino)) {
                        each(&st);
                    }
                }
                pending.extend(folders.into_iter().map(|name| (fd.clone(), name)));
            }
        }
        while let Some((parent, name)) = pending.pop() {
            match open_dir(parent.as_fd(), &name, false) {
                Err(e) if gone(&e) || shut(&e) => {}
                fd => {
                    next = Some(fd?.into());
                    break;
                }
            }
        }
    }
    Ok(())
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
    let mut fields = stat
        .get(stat.rfind(')')? + 1..)?
        .split_whitespace()
        .skip(11);
    let user: u64 = fields.next()?.parse().ok()?;
    let system: u64 = fields.next()?.parse().ok()?;
    // SAFETY: sysconf only reads a limit.
    let tick = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) })
        .ok()?
        .max(1);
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
    io.lines()
        .find_map(|l| l.strip_prefix(field)?.strip_prefix(':'))?
        .trim()
        .parse()
        .ok()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    type Look = Box<dyn FnMut(bool)>;

    thread_local! {
        /// Hears each look of this thread's [`writing`], and whether it stepped the meter.
        pub(crate) static LOOKED: std::cell::RefCell<Option<Look>> =
            const { std::cell::RefCell::new(None) };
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
        let mut child = spawn_io(&argv, (Stdio::piped(), Stdio::null()), |_| {}).unwrap();
        let (err, go) = (child.stderr.take().unwrap(), child.stdin.take());
        let m = Arc::new(Meter::default());
        let waits = {
            let m = m.clone();
            std::thread::spawn(move || {
                let until = Instant::now() + Duration::from_secs(60);
                while m.snapshot().current != "big.bin" && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(5));
                }
                drop(go);
                m.snapshot()
            })
        };
        let bar = Written {
            from: 0,
            total: Totals { bytes: 0, items: 9 },
            packed: false,
        };
        let (read, first) = writing(&mut child, err, &m, bar);
        assert!(finish(child, &read).is_ok());
        let at = waits.join().unwrap();
        assert_eq!((at.current.as_str(), at.items), ("big.bin", 1));
        assert_eq!(first, b"bsdtar: Write error");
        assert_eq!(m.snapshot().items, 2);
    }

    #[test]
    fn the_bar_of_an_extraction_moves_and_names_a_file_while_it_comes_out() {
        use std::io::Write;
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        std::fs::write(d.join("big.bin"), vec![7; 4 << 20]).unwrap();
        bsdtar(d, &["-cf", "whole.tar", "big.bin"]);
        let whole = std::fs::read(d.join("whole.tar")).unwrap();
        let src = d.join("a.tar");
        let pipe = crate::ops::at::c_path(&src).unwrap();
        // SAFETY: the name is NUL-terminated.
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
        let m = Arc::new(Meter::default());
        let half = {
            let (m, src) = (m.clone(), src.clone());
            std::thread::spawn(move || {
                let mut to = std::fs::OpenOptions::new().write(true).open(src).unwrap();
                let (first, rest) = whole.split_at(whole.len() / 2);
                to.write_all(first).unwrap();
                let until = Instant::now() + Duration::from_secs(60);
                while m.snapshot().bytes < 100 + (1 << 20) && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(5));
                }
                let half = m.snapshot();
                to.write_all(rest).unwrap();
                half
            })
        };
        let a = Archive {
            src,
            here: false,
            to: None,
        };
        let listed = Listed {
            entries: 1,
            bytes: 4 << 20,
            longest: 7,
            ..Listed::default()
        };
        let before = Totals {
            bytes: 100,
            items: 5,
        };
        let on = (&a, &[][..], &[][..]);
        let out = extract(on, &mut Vec::new(), &m, before, listed, Limits::of);
        assert!(out.is_ok(), "{out:?}");
        let half = half.join().unwrap();
        assert_eq!((half.current.as_str(), half.items), ("big.bin", 5));
        assert!(
            (100 + (1 << 20)..100 + (3 << 20)).contains(&half.bytes),
            "{half:?}"
        );
        assert_eq!(m.snapshot().items, 6);
    }

    #[test]
    fn an_extraction_and_a_compression_end_once_the_drive_holds_what_landed() {
        use crate::progress::{FLUSH_FAULT, FlushFault};
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        std::fs::write(d.join("a.txt"), "a").unwrap();
        bsdtar(d, &["-cf", "a.tar", "a.txt"]);
        let finished = |onto_a_drive, fault| {
            crate::jobs::ONTO_A_DRIVE.set(Some(onto_a_drive));
            FLUSH_FAULT.set(fault);
            let mut ended = Vec::new();
            let archives = [false, true].map(|here| Archive {
                src: d.join("a.tar"),
                here,
                to: None,
            });
            for zips in [false, true] {
                let m = Meter::default();
                let got = std::cell::RefCell::new(Vec::new());
                let send = |ev| {
                    got.borrow_mut().push(ev);
                    true
                };
                match zips {
                    false => run(&archives, &Given::default(), Limits::of, &m, &send),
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
    fn a_file_bsdtar_knows_no_archive_in_is_said_so_in_plain_words() {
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
        assert_eq!(
            said(b"bsdtar: a.txt: Not found\n", "nothing"),
            "a.txt: Not found"
        );
        assert_eq!(said(b"", "nothing"), "nothing");
    }

    #[test]
    fn an_archive_refused_by_its_drive_is_told_from_a_broken_one() {
        let t = tempfile::tempdir().unwrap();
        let a = Archive {
            src: t.path().join("a.zip"),
            here: false,
            to: Some(t.path().join("to")),
        };
        let tool = |why: &str| Failure::Tool(why.into());
        let of = |e: &Failure, listed: Option<&Listed>| {
            cause(e, &a, listed, |_| Limits::from_free(1000, None))
        };
        assert_eq!(of(&tool("broken"), None), Cause::Gone);
        std::fs::create_dir(t.path().join("to")).unwrap();
        assert_eq!(of(&tool("broken"), None), Cause::Item);
        let big = Listed {
            bytes: 2000,
            ..Listed::default()
        };
        assert_eq!(
            of(&Failure::Refused("no room".into()), Some(&big)),
            Cause::Full
        );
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
            [
                ("LC_ALL".into(), None),
                ("LC_CTYPE".into(), Some("de_DE.UTF-8".into())),
                messages
            ]
        );
    }

    #[test]
    fn the_walk_after_a_lost_write_count_passes_over_a_folder_it_may_not_list_or_look_into() {
        use std::os::unix::fs::PermissionsExt;
        if !crate::testfs::modes_bind() {
            return;
        }
        for mode in [0o300, 0o600] {
            let t = tempfile::tempdir().unwrap();
            let shut = t.path().join("shut");
            std::fs::create_dir(&shut).unwrap();
            std::fs::write(t.path().join("a.txt"), "ab").unwrap();
            std::fs::write(shut.join("b.txt"), "xyz").unwrap();
            std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(mode)).unwrap();
            let mut landed = Landed::default();
            let walked = catch_up(t.path(), &mut landed);
            let strict = landed_bytes(t.path());
            std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o700)).unwrap();
            assert!(walked.is_ok(), "{mode:o}: {walked:?}");
            assert_eq!(landed.bytes, 2, "{mode:o}: only a.txt is counted");
            assert_eq!(
                strict.map_err(|e| e.kind()),
                Err(std::io::ErrorKind::PermissionDenied),
                "{mode:o}: the check after open_up refuses a folder it may not read"
            );
        }
    }

    #[test]
    fn an_entry_landing_in_a_folder_the_walk_passed_over_still_counts_toward_the_listing() {
        use crate::ops::at::{c_path, cwd, open_dir};
        use std::os::unix::fs::PermissionsExt;
        if !crate::testfs::modes_bind() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let shut = t.path().join("shut");
        std::fs::create_dir(&shut).unwrap();
        std::fs::write(shut.join("b.txt"), "xyz").unwrap();
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o300)).unwrap();
        let mut landed = Landed::default();
        let walked = catch_up(t.path(), &mut landed);
        let into = open_dir(cwd(), &c_path(t.path()).unwrap(), true).unwrap();
        let st = landed_at(into.as_fd(), b"./shut/b.txt");
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(walked.is_ok(), "{walked:?}");
        assert_eq!(landed.bytes, 0, "the walk passes over the folder");
        let listed = 2;
        assert!(
            landed.add(&st.unwrap()) > listed,
            "the reported entry is measured and passes a 2-byte listing"
        );
    }

    fn bsdtar(dir: &Path, args: &[&str]) {
        let st = Command::new("bsdtar")
            .current_dir(dir)
            .args(args)
            .status()
            .expect("bsdtar runs");
        assert!(st.success(), "bsdtar {args:?}");
    }

    fn run_job(items: Vec<Archive>, pick: Decision) -> Vec<ArchiveEvent> {
        run_keyed(items, pick, &[])
    }

    /// [`run_job`], answering each [`ArchiveEvent::Locked`] with the next of `keys`, None for
    /// a box cancelled.
    fn run_keyed(items: Vec<Archive>, pick: Decision, keys: &[Option<&str>]) -> Vec<ArchiveEvent> {
        run_keyed_on(items, pick, keys).0
    }

    /// [`run_keyed`], with the job's meter as it ended.
    fn run_keyed_on(
        items: Vec<Archive>,
        pick: Decision,
        keys: &[Option<&str>],
    ) -> (Vec<ArchiveEvent>, Arc<Meter>) {
        let (wtx, woke) = mpsc::channel();
        let mut job = ArchiveJob::extract(items, move || {
            let _ = wtx.send(());
        });
        let mut keys = keys.iter();
        let mut all = Vec::new();
        while !job.is_finished() {
            woke.recv_timeout(std::time::Duration::from_secs(30))
                .expect("a wake");
            for ev in job.poll() {
                match ev {
                    ArchiveEvent::Failed { .. } => job.meter().decide(pick),
                    ArchiveEvent::Locked { .. } => {
                        let typed = keys.next().expect("a password for each ask");
                        let key = typed.map(|k| Key::new(zeroize::Zeroizing::new(k.into())).ok());
                        let asked = Asked::new(job.meter().clone());
                        job.unlock(key.map(|k| k.expect("a key")), asked);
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
            std::fs::write(d.join("a.txt"), "secret").unwrap();
            let options = format!("zip:encryption={how}");
            let args = [
                "--options",
                &options,
                "--passphrase",
                "pw",
                "-a",
                "-cf",
                "locked.zip",
            ];
            bsdtar(d, &[&args[..], &["a.txt"]].concat());
            std::fs::create_dir(d.join("out")).unwrap();
            let got = run_keyed(
                vec![Archive {
                    src: d.join("locked.zip"),
                    here: false,
                    to: Some(d.join("out")),
                }],
                Decision::Abort,
                &[Some("nope"), Some("pw")],
            );
            assert!(
                matches!(
                    &got[..],
                    [
                        ArchiveEvent::Locked {
                            index: 0,
                            ask: Ask::First
                        },
                        ArchiveEvent::Locked {
                            index: 0,
                            ask: Ask::Wrong
                        },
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
    fn a_name_loses_the_asks_for_a_password_bsdtar_wrote_after_it() {
        assert_eq!(
            without_asks(b"a.txtEnter passphrase:Enter passphrase:"),
            b"a.txt"
        );
        assert_eq!(without_asks(b"a.txt"), b"a.txt");
    }

    #[test]
    fn extract_names_an_encrypted_file_without_the_ask_for_its_password() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        std::fs::write(d.join("a.txt"), "secret").unwrap();
        let args = ["--options", "zip:encryption=aes256", "--passphrase", "pw"];
        bsdtar(
            d,
            &[&args[..], &["-a", "-cf", "locked.zip", "a.txt"]].concat(),
        );
        std::fs::create_dir(d.join("out")).unwrap();
        let (got, m) = run_keyed_on(
            vec![Archive {
                src: d.join("locked.zip"),
                here: false,
                to: Some(d.join("out")),
            }],
            Decision::Abort,
            &[Some("pw")],
        );
        assert!(
            matches!(got.last(), Some(ArchiveEvent::Finished)),
            "{got:?}"
        );
        assert_eq!(m.snapshot().current, "a.txt");
    }

    #[test]
    fn a_file_garbled_by_the_first_password_comes_out_with_the_one_typed_for_it() {
        for (b, lands) in [
            ("b.txt", "b.txt"),
            ("./b.txt", "b.txt"),
            ("a//b.txt", "a/b.txt"),
        ] {
            let t = tempfile::tempdir().unwrap();
            let zip = crate::archive::tests::garbling_zip(t.path(), b);
            std::fs::create_dir(t.path().join("out")).unwrap();
            let got = run_keyed(
                vec![Archive {
                    src: zip,
                    here: false,
                    to: Some(t.path().join("out")),
                }],
                Decision::Abort,
                &[Some("pw1"), Some("pw2"), None],
            );
            assert!(
                matches!(
                    &got[..],
                    [
                        ArchiveEvent::Locked {
                            index: 0,
                            ask: Ask::First
                        },
                        ArchiveEvent::Locked {
                            index: 0,
                            ask: Ask::Another
                        },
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
            .args([
                "-c",
                "i=0; while [ $i -lt 400000 ]; do i=$((i+1)); done; sleep 30",
            ])
            .spawn()
            .unwrap();
        let until = Instant::now() + std::time::Duration::from_secs(20);
        while cpu_used(child.id()) == Some(0) {
            assert!(Instant::now() < until, "the loop takes some CPU time");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(cpu_used(child.id()).is_some_and(|s| s >= 1));
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(cpu_used(u32::MAX), None);
    }

    #[test]
    fn a_name_that_is_no_plain_path_or_too_long_stays_with_the_rest() {
        let mut apart = Vec::new();
        let long = vec![b'a'; 4000];
        go_apart(
            &mut apart,
            vec![b"../x".to_vec(), long, b"./b.txt".to_vec()],
            1,
        );
        assert_eq!(apart, [(b"./b.txt".to_vec(), 1)]);
    }

    #[test]
    fn a_failed_line_names_the_encrypted_entry_it_reports() {
        let names = [b"a".to_vec(), b"a: b".to_vec(), b"c d".to_vec()];
        let name = |line: &[u8]| failed_name(line, &names);
        assert_eq!(name(b"a: ZIP bad CRC"), Some(&b"a"[..]));
        assert_eq!(
            name(b"a: bEnter passphrase:: ZIP bad CRC"),
            Some(&b"a: b"[..])
        );
        assert_eq!(name(b"c\\040d: Incorrect passphrase"), Some(&b"c d"[..]));
        assert_eq!(name(b"c d: Incorrect passphrase"), Some(&b"c d"[..]));
        assert_eq!(name(b"e: ZIP bad CRC"), None);
    }

    #[test]
    fn extract_asks_for_another_password_when_the_first_opens_only_some_files() {
        let t = tempfile::tempdir().unwrap();
        let zip = crate::archive::tests::two_password_zip(t.path());
        std::fs::create_dir(t.path().join("out")).unwrap();
        let got = run_keyed(
            vec![Archive {
                src: zip,
                here: false,
                to: Some(t.path().join("out")),
            }],
            Decision::Abort,
            &[Some("pw1"), Some("pw2")],
        );
        assert!(
            matches!(
                &got[..],
                [
                    ArchiveEvent::Locked {
                        index: 0,
                        ask: Ask::First
                    },
                    ArchiveEvent::Locked {
                        index: 0,
                        ask: Ask::Another
                    },
                    ArchiveEvent::Landed { index: 0, .. },
                    ArchiveEvent::Finished,
                ]
            ),
            "{got:?}"
        );
        let read = |n: &str| std::fs::read_to_string(t.path().join("out/two").join(n)).unwrap();
        assert_eq!(
            (read("a.txt"), read("b.txt")),
            ("first".into(), "second".into())
        );
    }

    #[test]
    fn a_garbled_unencrypted_file_with_the_right_password_is_a_read_error() {
        let t = tempfile::tempdir().unwrap();
        let parts = [
            (OsStr::new("plain.txt"), "plain text first", None),
            (OsStr::new("secret.txt"), "secret", Some("pw")),
        ];
        let zip = crate::archive::tests::joined_zip(t.path(), &parts, "mixed.zip");
        let mut bytes = std::fs::read(&zip).unwrap();
        let le = |at: usize| usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
        // One bit of plain.txt's deflated data, so it reads back with a bad CRC.
        let data = 30 + le(26) + le(28);
        bytes[data + 1] ^= 1;
        std::fs::write(&zip, bytes).unwrap();
        std::fs::create_dir(t.path().join("out")).unwrap();
        let got = run_keyed(
            vec![Archive {
                src: zip,
                here: false,
                to: Some(t.path().join("out")),
            }],
            Decision::Abort,
            &[Some("pw"), None],
        );
        assert!(
            matches!(
                &got[..],
                [
                    ArchiveEvent::Locked {
                        index: 0,
                        ask: Ask::First
                    },
                    ArchiveEvent::Failed { index: 0, .. },
                    ArchiveEvent::Finished,
                ]
            ),
            "{got:?}"
        );
    }

    #[test]
    fn a_key_reaches_the_child_on_stdin_and_a_second_read_finds_it_empty() {
        let key = Key::new(zeroize::Zeroizing::new("pw".into())).unwrap();
        let argv = ["sh", "-c", "head -n 1; cat; echo \"cat $?\""].map(OsString::from);
        let mut child = spawn_keyed(&argv, true, std::slice::from_ref(&key), |_| {}).unwrap();
        let mut out = String::new();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut out)
            .unwrap();
        child.wait().unwrap();
        assert_eq!(
            out, "pw\ncat 1\n",
            "the line, then a read that fails, not an end"
        );
    }

    #[test]
    fn the_argv_lists_and_extracts_with_bsdtar_and_never_passes_p() {
        let (a, d) = (Path::new("/d/-x.zip"), Path::new("/d/-x"));
        assert_eq!(
            list_argv(a),
            ["bsdtar", "-tv", "--numeric-owner", "-f", "/d/-x.zip"]
        );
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
        for mime in [
            "application/gzip",
            "application/x-xz",
            "application/zstd",
            "text/plain",
        ] {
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
        use std::io::Write;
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
            for out in ["notes.txt", "notes (2).txt/notes.txt"] {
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
        std::fs::write(t.path().join("notes.txt"), "old").unwrap();
        let events = only(&src, true);
        let landed = t.path().join("notes (2).txt");
        let [
            ArchiveEvent::Landed {
                into,
                undo: ForUndo::Entry(u),
                ..
            },
            ArchiveEvent::Finished,
        ] = events.as_slice()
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
        use std::os::unix::fs::PermissionsExt;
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
        use std::os::unix::fs::PermissionsExt;
        for (folder, out) in [(0o755, 0o644), (0o700, 0o600)] {
            let t = tempfile::tempdir().unwrap();
            let src = lone(t.path(), "dump.sql.gz", "gzip", b"hello");
            std::fs::set_permissions(&src, PermissionsExt::from_mode(0o777)).unwrap();
            let into = t.path().join("into");
            std::fs::create_dir(&into).unwrap();
            std::fs::set_permissions(&into, PermissionsExt::from_mode(folder)).unwrap();
            let to = into.join("dump.sql");
            let limits = Limits::from_free(1 << 20, None);
            unpack(
                "gzip",
                &src,
                &to,
                limits,
                (&Meter::default(), Totals::default()),
            )
            .unwrap();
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
        let src = t.path().join("bad.gz");
        std::fs::write(&src, "not compressed").unwrap();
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
            let limits = Limits {
                bytes: 1 << 20,
                entries: 1,
            };
            let r = unpack(
                tool,
                &src,
                &to,
                limits,
                (&Meter::default(), Totals::default()),
            );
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
        // the write count read and without it.
        let cases = [(1u64, 8usize << 20, 1000u64), (8, 1 << 20, 3 << 20)];
        for (counted, (files, size, listed)) in [true, false]
            .into_iter()
            .flat_map(|c| cases.map(|case| (c, case)))
        {
            IO_COUNTS_LEFT.with(|c| c.set(if counted { u32::MAX } else { 0 }));
            let t = tempfile::tempdir().unwrap();
            let src = t.path().join("src");
            std::fs::create_dir_all(&src).unwrap();
            let names: Vec<String> = (0..files).map(|i| format!("f{i}")).collect();
            for n in &names {
                std::fs::write(src.join(n), vec![b'x'; size]).unwrap();
            }
            let tar = t.path().join("p.tar.gz");
            let mut args = vec!["-czf", tar.to_str().unwrap()];
            args.extend(names.iter().map(String::as_str));
            bsdtar(&src, &args);
            let out = t.path().join("out");
            std::fs::create_dir(&out).unwrap();
            let a = Archive {
                src: tar,
                here: false,
                to: Some(out.clone()),
            };
            let lying = Listed {
                entries: files,
                bytes: listed,
                ..Listed::default()
            };
            assert_eq!(
                extract(
                    (&a, &[], &[]),
                    &mut Vec::new(),
                    &Meter::default(),
                    Totals::default(),
                    lying,
                    room
                ),
                Err(Failure::Refused(
                    "it holds more than its listing says.".into()
                )),
                "{files} files, write count read: {counted}"
            );
            assert_eq!(
                std::fs::read_dir(&out).unwrap().count(),
                0,
                "nothing is left"
            );
        }
        IO_COUNTS_LEFT.with(|c| c.set(u32::MAX));
    }

    #[test]
    fn without_a_write_count_an_extraction_past_its_listing_is_stopped_part_way() {
        stopped_part_way_with_write_counts(0);
    }

    #[test]
    fn a_write_count_lost_mid_run_still_stops_an_extraction_part_way() {
        stopped_part_way_with_write_counts(1);
    }

    /// Extracts an archive past its listing with `counts` write counts readable, the first at
    /// spawn.
    fn stopped_part_way_with_write_counts(counts: u32) {
        IO_COUNTS_LEFT.with(|c| c.set(counts));
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        // Long names fill bsdtar's stderr pipe in a few hundred lines, so it cannot run ahead of
        // the reader to the last entry.
        let files = 2000;
        let names: Vec<String> = (0..files).map(|i| format!("{i:0>200}")).collect();
        for n in &names {
            std::fs::write(src.join(n), vec![b'x'; 4096]).unwrap();
        }
        let tar = t.path().join("p.tar");
        let list = t.path().join("names");
        std::fs::write(&list, names.join("\n")).unwrap();
        bsdtar(
            &src,
            &["-cf", tar.to_str().unwrap(), "-T", list.to_str().unwrap()],
        );
        let out = t.path().join("out");
        std::fs::create_dir(&out).unwrap();
        let a = Archive {
            src: tar,
            here: false,
            to: Some(out.clone()),
        };
        let lying = Listed {
            entries: files as u64,
            bytes: 100 << 10,
            ..Listed::default()
        };
        let m = Meter::default();
        assert_eq!(
            extract(
                (&a, &[], &[]),
                &mut Vec::new(),
                &m,
                Totals::default(),
                lying,
                |_| { Limits::from_free(u64::MAX, None) }
            ),
            Err(Failure::Refused(
                "it holds more than its listing says.".into()
            ))
        );
        IO_COUNTS_LEFT.with(|c| c.set(u32::MAX));
        let reported = m.snapshot().items;
        assert!(
            reported < files as u64 / 2,
            "bsdtar is stopped within a pipe's worth of entries of the 26th, not after all {files}: {reported}"
        );
        assert_eq!(
            std::fs::read_dir(&out).unwrap().count(),
            0,
            "nothing is left"
        );
    }

    #[test]
    fn a_listing_that_floods_stderr_still_ends_with_its_count() {
        let script = "head -c 300000 /dev/zero | tr '\\0' w >&2; echo a; echo b; exit 1";
        let argv: Vec<OsString> = ["sh", "-c", script].map(OsString::from).to_vec();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(listing(&argv, 60, &Meter::default()));
        });
        let res = rx
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("the listing ends while stderr holds more than a pipe buffer");
        match res {
            Err(Failure::Tool(said)) => {
                assert_eq!(said.len(), STDERR_TAIL, "only the tail is kept")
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
    fn an_archive_that_climbs_out_is_refused_and_extracts_nothing() {
        let t = tempfile::tempdir().unwrap();
        let work = t.path().join("work");
        std::fs::create_dir(&work).unwrap();
        std::fs::write(work.join("evil"), "x").unwrap();
        bsdtar(&work, &["-cf", "../evil.tar", "-s", ",^,../,", "evil"]);
        let got = run_job(
            vec![Archive {
                src: t.path().join("evil.tar"),
                here: false,
                to: None,
            }],
            Decision::Abort,
        );
        assert!(
            matches!(&got[..], [ArchiveEvent::Failed { index: 0, text, .. }, ArchiveEvent::Finished]
                if text.contains("../evil")),
            "{got:?}"
        );
        assert!(!t.path().join("evil").exists());
        assert!(!t.path().join("evil (2)").exists(), "no folder is made");
    }

    #[test]
    fn a_cancelled_password_or_a_self_extracting_zip_is_refused_as_password_protected() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        std::fs::write(d.join("a.txt"), "secret").unwrap();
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
        std::fs::write(d.join("sfx.zip"), [b"MZ-stub-".as_slice(), &zip].concat()).unwrap();
        std::fs::create_dir(d.join("out")).unwrap();
        for name in ["locked.zip", "sfx.zip"] {
            let got = run_keyed(
                vec![Archive {
                    src: d.join(name),
                    here: false,
                    to: Some(d.join("out")),
                }],
                Decision::Abort,
                &[None],
            );
            let failed = match &got[..] {
                [
                    ArchiveEvent::Locked {
                        index: 0,
                        ask: Ask::First,
                    },
                    rest @ ..,
                ] if name == "locked.zip" => rest,
                rest => rest,
            };
            assert!(
                matches!(failed, [ArchiveEvent::Failed { index: 0, text, .. }, ArchiveEvent::Finished]
                    if text.ends_with("it is password-protected.")),
                "{name}: {got:?}"
            );
        }
        assert!(!d.join("out/locked").exists() && !d.join("out/sfx").exists());
    }

    #[test]
    fn a_batch_extracts_into_free_folders_and_skips_a_broken_archive() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        std::fs::create_dir_all(d.join("src/sub")).unwrap();
        std::fs::write(d.join("src/a.txt"), "a").unwrap();
        std::fs::write(d.join("src/sub/b.txt"), "b").unwrap();
        bsdtar(
            &d.join("src"),
            &["-a", "-cf", "../pack.zip", "a.txt", "sub"],
        );
        std::fs::write(d.join("broken.zip"), "not an archive").unwrap();
        std::fs::create_dir(d.join("pack")).unwrap();
        let got = run_job(
            vec![
                Archive {
                    src: d.join("broken.zip"),
                    here: false,
                    to: None,
                },
                Archive {
                    src: d.join("pack.zip"),
                    here: false,
                    to: None,
                },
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
        assert_eq!(
            std::fs::read_to_string(d.join("pack (2)/sub/b.txt")).unwrap(),
            "b"
        );
        assert!(!d.join("broken").exists(), "a failure leaves no folder");
    }

    #[test]
    fn a_paused_extract_let_go_is_cancelled_and_its_thread_ends() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        std::fs::create_dir_all(d.join("src/d")).unwrap();
        std::fs::write(d.join("src/d/a"), "a").unwrap();
        bsdtar(&d.join("src"), &["-cf", "../pack.tar", "d"]);
        std::fs::remove_dir_all(d.join("src")).unwrap();
        let (wtx, woke) = mpsc::channel();
        let meter = Arc::new(Meter::default());
        meter.set_paused(true);
        let items = vec![Archive {
            src: d.join("pack.tar"),
            here: false,
            to: None,
        }];
        let job = ArchiveJob::on_thread(
            "reprisefs-extract",
            meter.clone(),
            move || {
                let _ = wtx.send(());
            },
            move |m, send| run(&items, &Given::default(), Limits::of, m, send),
        );
        drop(job);
        assert!(
            crate::testfs::released(&woke, std::time::Duration::from_secs(5)),
            "the extraction's thread ends within 5 s"
        );
        assert!(meter.cancelled(), "the extraction is cancelled");
        let left: Vec<_> = std::fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, ["pack.tar"], "nothing is extracted");
    }

    #[test]
    fn a_failed_extract_of_a_read_only_folder_leaves_nothing() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        for dir in ["src/d", "more/e"] {
            std::fs::create_dir_all(d.join(dir)).unwrap();
        }
        std::fs::write(d.join("src/d/a"), "a").unwrap();
        std::fs::write(d.join("src/e"), "e").unwrap();
        std::fs::write(d.join("more/e/f"), "f").unwrap();
        let mode = |m| std::fs::Permissions::from_mode(m);
        std::fs::set_permissions(d.join("src/d"), mode(0o555)).unwrap();
        bsdtar(&d.join("src"), &["-cf", "../pack.tar", "d", "e"]);
        bsdtar(&d.join("more"), &["-rf", "../pack.tar", "e/f"]);
        std::fs::set_permissions(d.join("src/d"), mode(0o755)).unwrap();
        for dir in ["src", "more"] {
            std::fs::remove_dir_all(d.join(dir)).unwrap();
        }
        let got = run_job(
            vec![Archive {
                src: d.join("pack.tar"),
                here: false,
                to: None,
            }],
            Decision::Skip,
        );
        assert!(
            matches!(
                &got[..],
                [
                    ArchiveEvent::Failed { index: 0, .. },
                    ArchiveEvent::Finished
                ]
            ),
            "{got:?}"
        );
        let left: Vec<_> = std::fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, ["pack.tar"], "the half folder is removed");
    }

    fn only(src: &Path, here: bool) -> Vec<ArchiveEvent> {
        run_job(
            vec![Archive {
                src: src.to_path_buf(),
                here,
                to: None,
            }],
            Decision::Abort,
        )
    }

    #[test]
    fn extract_all_makes_the_archives_folder_in_the_destination_numbered_past_a_taken_name() {
        let t = tempfile::tempdir().unwrap();
        let (d, to) = (t.path().join("d"), t.path().join("to"));
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::create_dir_all(to.join("pack")).unwrap();
        std::fs::write(d.join("src/a.txt"), "a").unwrap();
        bsdtar(&d.join("src"), &["-cf", "../pack.tar", "a.txt"]);
        let got = run_job(
            vec![Archive {
                src: d.join("pack.tar"),
                here: false,
                to: Some(to.clone()),
            }],
            Decision::Abort,
        );
        assert!(
            matches!(&got[..], [ArchiveEvent::Landed { into, .. }, ArchiveEvent::Finished]
                if *into == to.join("pack (2)")),
            "{got:?}"
        );
        assert_eq!(names_in(&to.join("pack (2)")), ["a.txt"]);
        assert_eq!(names_in(&d), ["pack.tar", "src"], "nothing lands beside it");
    }

    #[test]
    fn a_made_folder_that_cannot_be_read_back_leaves_no_undo_entry() {
        use std::os::unix::fs::PermissionsExt;
        if !crate::testfs::modes_bind() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::write(d.join("src/a.txt"), "a").unwrap();
        let spec = "#mtree\n./a.txt type=file mode=0644\n./locked type=dir mode=0300\n";
        std::fs::write(d.join("src/spec"), spec).unwrap();
        bsdtar(&d.join("src"), &["-cf", "../pack.tar", "@spec"]);
        let got = run_job(
            vec![Archive {
                src: d.join("pack.tar"),
                here: false,
                to: None,
            }],
            Decision::Abort,
        );
        let locked = d.join("pack/locked");
        let mode = std::fs::metadata(&locked).unwrap().permissions().mode() & 0o777;
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(mode, 0o300, "the folder keeps its unreadable mode");
        assert!(
            matches!(
                &got[..],
                [
                    ArchiveEvent::Landed {
                        undo: ForUndo::Nothing,
                        ..
                    },
                    ArchiveEvent::Finished
                ]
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
        std::fs::write(src.join(".config/autostart/x.desktop"), "x").unwrap();
        std::fs::write(src.join("a.txt"), "a").unwrap();
        std::os::unix::fs::symlink("a.txt", src.join("ln")).unwrap();
        let tar = d.join("pack.tar");
        bsdtar(
            &src,
            &["-cf", tar.to_str().unwrap(), ".config", "a.txt", "ln"],
        );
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
        std::fs::create_dir_all(d.join(".ssh")).unwrap();
        std::fs::write(d.join(".ssh/id"), "key").unwrap();
        std::fs::create_dir_all(src.join("pkg")).unwrap();
        std::fs::write(src.join("a.txt"), "a").unwrap();
        for (i, (name, target)) in [("docs", ".ssh"), ("pkg/lnk", "../.ssh")]
            .into_iter()
            .enumerate()
        {
            let _ = std::fs::remove_file(src.join(name));
            std::os::unix::fs::symlink(target, src.join(name)).unwrap();
            let tar = d.join(format!("pack{i}.tar"));
            let top = name.split('/').next().unwrap();
            let mut args = vec!["-cf", tar.to_str().unwrap(), "a.txt", "pkg"];
            args.extend((top != "pkg").then_some(top));
            bsdtar(&src, &args);
            let got = only(&tar, true);
            let into = d.join(format!("pack{i}"));
            assert!(
                matches!(&got[..], [ArchiveEvent::Landed { into: at, .. }, ArchiveEvent::Finished]
                    if *at == into),
                "{name}: {got:?}"
            );
            assert_eq!(
                std::fs::read_link(into.join(name)).unwrap(),
                Path::new(target)
            );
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
        for (i, links) in [
            &[("ln", "/etc")][..],
            &[("ln", "../../x")],
            &[("sub/b", ".."), ("ln", "sub/b/..")],
        ]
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
        let d = t.path().join("d");
        std::fs::create_dir(&d).unwrap();
        std::fs::write(t.path().join("f"), "f").unwrap();
        let long = format!("{}abcdefg", format!("{}/", "a".repeat(203)).repeat(20));
        assert_eq!(long.len(), 4087);
        let tar = d.join("pack.tar");
        let rename = format!(",^f$,{long},");
        bsdtar(
            t.path(),
            &["-cf", tar.to_str().unwrap(), "-s", &rename, "f"],
        );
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
        for dir in [
            d.clone(),
            src.join("one/d"),
            src.join("one/e"),
            src.join("two"),
        ] {
            std::fs::create_dir_all(dir).unwrap();
        }
        for f in ["one/d/f", "one/e/f", "one/a: b.txt", "two/d", "two/e"] {
            std::fs::write(src.join(f), "f").unwrap();
        }
        let (one, two) = (src.join("one.tar"), src.join("two.tar"));
        bsdtar(
            &src.join("one"),
            &["-cf", one.to_str().unwrap(), "d", "e", "a: b.txt"],
        );
        bsdtar(&src.join("two"), &["-cf", two.to_str().unwrap(), "d", "e"]);
        let both = d.join("both.tar");
        let cat = |p: &Path| format!("@{}", p.display());
        bsdtar(
            &src,
            &["-cf", both.to_str().unwrap(), &cat(&one), &cat(&two)],
        );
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
    fn an_archive_with_an_absolute_entry_is_refused_and_extracts_nothing() {
        let t = tempfile::tempdir().unwrap();
        let (d, src) = (t.path().join("d"), t.path().join("src"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir(&d).unwrap();
        std::fs::write(src.join("b"), "b").unwrap();
        let tar = d.join("abs.tar");
        bsdtar(
            &src,
            &["-cf", tar.to_str().unwrap(), "-P", "-s", ",^b,/abs/b,", "b"],
        );
        for here in [false, true] {
            let got = only(&tar, here);
            assert!(
                matches!(&got[..], [ArchiveEvent::Failed { text, .. }, ArchiveEvent::Finished]
                    if text.contains("/abs/b")),
                "here={here}: {got:?}"
            );
            assert_eq!(names_in(&d), ["abs.tar"], "here={here}");
        }
    }

    #[test]
    fn extract_here_merges_into_a_folder_there_and_never_through_a_link() {
        let t = tempfile::tempdir().unwrap();
        let (d, src, away) = (
            t.path().join("d"),
            t.path().join("src"),
            t.path().join("away"),
        );
        for dir in [
            d.join("real"),
            src.join("real"),
            src.join("linked"),
            away.clone(),
        ] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(d.join("real/old.txt"), "old").unwrap();
        std::fs::write(src.join("real/new.txt"), "new").unwrap();
        std::fs::write(src.join("linked/x"), "x").unwrap();
        std::os::unix::fs::symlink(&away, d.join("linked")).unwrap();
        let (one, two) = (d.join("one.tar"), d.join("two.tar"));
        bsdtar(&src, &["-cf", one.to_str().unwrap(), "real"]);
        bsdtar(&src, &["-cf", two.to_str().unwrap(), "linked"]);

        let got = only(&one, true);
        assert!(
            matches!(
                &got[..],
                [ArchiveEvent::Landed { .. }, ArchiveEvent::Finished]
            ),
            "{got:?}"
        );
        assert_eq!(names_in(&d.join("real")), ["new.txt", "old.txt"]);

        let got = only(&two, true);
        assert!(
            matches!(&got[..], [ArchiveEvent::Failed { text, .. }, ArchiveEvent::Finished]
                if text.contains("linked")),
            "{got:?}"
        );
        assert_eq!(
            std::fs::read_dir(&away).unwrap().count(),
            0,
            "nothing lands through the link"
        );
        assert_eq!(names_in(&d), ["linked", "one.tar", "real", "two.tar"]);
    }

    #[test]
    fn a_file_hard_linked_from_outside_the_extraction_leads_out() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("pack");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/a"), "a").unwrap();
        std::fs::hard_link(root.join("sub/a"), root.join("b")).unwrap();
        assert_eq!(
            leads_out(&root).unwrap().out,
            None,
            "links within the folder are fine"
        );
        std::fs::write(t.path().join("secret"), "s").unwrap();
        std::fs::hard_link(t.path().join("secret"), root.join("sub/c")).unwrap();
        assert_eq!(leads_out(&root).unwrap().out.as_deref(), Some("sub/c"));
    }

    #[test]
    fn the_listing_counts_entries_sums_file_sizes_and_sees_the_longest_and_hidden_ones() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("src");
        std::fs::create_dir_all(src.join("dir name")).unwrap();
        std::fs::write(src.join("dir name/a b"), "abc").unwrap();
        std::fs::write(src.join("e"), "12345").unwrap();
        std::fs::hard_link(src.join("e"), src.join("dir name/e2")).unwrap();
        std::os::unix::fs::symlink("e", src.join("l -> x")).unwrap();
        let tar = t.path().join("p.tar");
        bsdtar(
            &src,
            &["-cf", tar.to_str().unwrap(), "e", "dir name", "l -> x"],
        );
        let got = list(&tar, false, &Meter::default()).unwrap();
        assert_eq!(
            got,
            Listed {
                entries: 5,
                bytes: 8,
                longest: "dir name/a b".len(),
                ..Listed::default()
            },
            "a hard link adds no bytes"
        );
        std::fs::write(src.join(".rc"), "").unwrap();
        bsdtar(&src, &["-cf", tar.to_str().unwrap(), "e", ".rc"]);
        assert!(list(&tar, false, &Meter::default()).unwrap().hidden);
        std::fs::create_dir_all(src.join("bin")).unwrap();
        std::fs::write(src.join("bin/sudo"), "").unwrap();
        std::fs::create_dir_all(src.join("pkg/bin")).unwrap();
        bsdtar(&src, &["-cf", tar.to_str().unwrap(), "e", "pkg"]);
        assert!(
            !list(&tar, false, &Meter::default()).unwrap().bin,
            "a bin below the top"
        );
        bsdtar(&src, &["-cf", tar.to_str().unwrap(), "e", "bin"]);
        assert!(list(&tar, false, &Meter::default()).unwrap().bin);
    }

    #[test]
    fn the_longest_path_counts_raw_name_bytes_and_no_symlink_target() {
        use std::os::unix::ffi::OsStrExt;
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let raw = [[0xff_u8; 100].as_slice(), [b'\\'; 50].as_slice()].concat();
        std::fs::write(src.join(OsStr::from_bytes(&raw)), "").unwrap();
        std::os::unix::fs::symlink(format!("/{}", "x".repeat(1000)), src.join("s")).unwrap();
        let tar = t.path().join("p.tar");
        let tar_arg = tar.to_str().unwrap();
        bsdtar(&src, &["--format", "gnutar", "-cf", tar_arg, "."]);
        assert_eq!(
            list(&tar, false, &Meter::default()).unwrap().longest,
            "./".len() + 150
        );
    }

    #[test]
    fn a_link_line_counts_its_whole_name_and_only_a_hard_link_target() {
        assert_eq!(path_len(b'l', b"a -> b -> /far/away"), "a -> b".len());
        assert_eq!(path_len(b'h', b"k link to dir/longer"), "dir/longer".len());
        assert_eq!(
            path_len(b'h', b"name link to x link to y"),
            "name link to x".len()
        );
        assert_eq!(path_len(b'-', br"\377\\a"), 3);
    }

    #[test]
    fn extract_here_keeps_a_top_level_bin_apart_only_in_the_home_folder() {
        let t = tempfile::tempdir().unwrap();
        let (home, other) = (t.path().join("home"), t.path().join("other"));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let bin = Listed {
            bin: true,
            ..Listed::default()
        };
        assert!(kept_apart(bin, &home, Some(&home)));
        assert!(
            kept_apart(bin, &home.join("."), Some(&t.path().join("other/../home"))),
            "the same folder by another path"
        );
        assert!(!kept_apart(bin, &other, Some(&home)));
        assert!(!kept_apart(bin, &home, None));
        assert!(!kept_apart(Listed::default(), &home, Some(&home)));
        let hidden = Listed {
            hidden: true,
            ..Listed::default()
        };
        assert!(kept_apart(hidden, &other, None));
    }

    #[test]
    fn an_extraction_takes_ninety_percent_of_the_free_space_and_a_million_entries() {
        let at = |bytes, entries| Listed {
            entries,
            bytes,
            ..Listed::default()
        };
        let limits = Limits::from_free(1000, None);
        assert_eq!(
            limits,
            Limits {
                bytes: 900,
                entries: 1_000_000
            }
        );
        assert!(limits.admit(at(900, 1_000_000)).is_ok());
        let e = limits.admit(at(901, 1)).unwrap_err();
        assert!(
            matches!(&e, Failure::Refused(why) if why.contains("takes 901 bytes")),
            "{e:?}"
        );
        let e = limits.admit(at(1, 1_000_001)).unwrap_err();
        assert!(
            matches!(&e, Failure::Refused(why) if why.contains("1000001 entries")),
            "{e:?}"
        );
        assert_eq!(
            Limits::from_free(1000, Some(7)).entries,
            7,
            "fewer free inodes cap it lower"
        );
    }

    #[test]
    fn an_archive_past_the_folder_limits_fails_and_writes_nothing() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        std::fs::create_dir(d.join("src")).unwrap();
        std::fs::write(d.join("src/a.txt"), "a").unwrap();
        bsdtar(&d.join("src"), &["-cf", "../pack.tar", "a.txt"]);
        std::fs::remove_dir_all(d.join("src")).unwrap();
        for here in [false, true] {
            let (wtx, woke) = mpsc::channel();
            let items = vec![Archive {
                src: d.join("pack.tar"),
                here,
                to: None,
            }];
            let mut job = ArchiveJob::extract_within(
                items,
                |_| Limits::from_free(0, None),
                move || {
                    let _ = wtx.send(());
                },
            );
            let mut got = Vec::new();
            while !job.is_finished() {
                woke.recv_timeout(std::time::Duration::from_secs(30))
                    .expect("a wake");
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

    #[test]
    fn a_device_node_lists_with_no_bytes() {
        let line = b"crw-r--r--  0 0      0         1,3 Jan  1  2020 dev/null";
        assert_eq!(listed_line(line), Some((b'c', 0, &b"dev/null"[..])));
    }

    /// Makes `rel` under `root` writable again so the temp dir can go.
    fn writable(root: &Path, rel: &[&str]) {
        use std::os::unix::fs::PermissionsExt;
        for r in rel {
            let _ = std::fs::set_permissions(root.join(r), std::fs::Permissions::from_mode(0o755));
        }
    }

    #[test]
    fn read_only_folders_extract_and_keep_their_modes() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let (d, src) = (t.path().join("d"), t.path().join("src"));
        std::fs::create_dir_all(src.join("pkg/sub")).unwrap();
        std::fs::create_dir(&d).unwrap();
        std::fs::write(src.join("pkg/sub/g.txt"), "g").unwrap();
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
                matches!(
                    &got[..],
                    [ArchiveEvent::Landed { .. }, ArchiveEvent::Finished]
                ),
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
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let (src, away) = (t.path().join("src"), t.path().join("away"));
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::create_dir(&away).unwrap();
        std::fs::write(src.join("sub/x.txt"), "x").unwrap();
        let mut names = vec![];
        for i in 0..6 {
            for p in ["a", "z"] {
                std::fs::write(src.join(format!("{p}{i}.txt")), "n").unwrap();
                names.push(format!("{p}{i}.txt"));
            }
        }
        names.sort();
        let mut args: Vec<&str> = vec!["-cf", "../pack.tar"];
        args.extend(names[..6].iter().map(String::as_str));
        args.push("sub");
        args.extend(names[6..].iter().map(String::as_str));
        for (case, there) in ["a link", "a read-only folder"].into_iter().enumerate() {
            let d = t.path().join(format!("d{case}"));
            std::fs::create_dir(&d).unwrap();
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
                matches!(
                    &got[..],
                    [ArchiveEvent::Failed { .. }, ArchiveEvent::Finished]
                ),
                "{there}: {got:?}"
            );
            assert_eq!(
                names_in(&d),
                ["pack.tar", "sub"],
                "{there}: nothing moved stays"
            );
            assert_eq!(std::fs::read_dir(&away).unwrap().count(), 0, "{there}");
        }
    }

    #[test]
    fn a_failed_merge_names_the_entry_by_its_path_in_the_archive() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let (src, d) = (t.path().join("src"), t.path().join("d"));
        std::fs::create_dir_all(src.join("sub/deep")).unwrap();
        std::fs::create_dir_all(d.join("sub/deep")).unwrap();
        std::fs::write(src.join("sub/x.txt"), "x").unwrap();
        std::fs::write(src.join("sub/deep/y.txt"), "y").unwrap();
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
        assert_eq!(
            got,
            format!("Cannot extract two.tar: sub/deep/y.txt: {denied}")
        );

        shut(&d, 0o555);
        let got = failed(&one);
        shut(&d, 0o755);
        assert_eq!(got, "Cannot extract one.tar: Access is denied");
        assert_eq!(names_in(&d), ["one.tar", "sub", "two.tar"]);
    }

    #[test]
    fn extract_here_keeps_a_file_already_there() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        std::fs::create_dir(d.join("src")).unwrap();
        std::fs::write(d.join("src/a.txt"), "new").unwrap();
        std::fs::write(d.join("src/b.txt"), "b").unwrap();
        bsdtar(&d.join("src"), &["-cf", "../pack.tar", "a.txt", "b.txt"]);
        std::fs::write(d.join("a.txt"), "old").unwrap();
        let got = run_job(
            vec![Archive {
                src: d.join("pack.tar"),
                here: true,
                to: None,
            }],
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
}
