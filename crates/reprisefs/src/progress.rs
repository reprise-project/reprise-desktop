//! How far a put or a removal has got: totals from a walk of its sources, bytes and items done,
//! pause and cancel. The job's thread writes a [`Meter`]; the host reads a [`Snapshot`].

use crate::ops::Why;
use reprisebus::mutex::lock;
pub use reprisekit::controls::copyprogress::Phase;
use reprisekit::tr;
use std::cell::RefCell;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// What the host picked for an item that failed in a job that asks ([`Meter::ask_on_failure`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Decision {
    /// Not answered yet; the job holds as in a pause.
    Pending = 1,
    Skip,
    Retry,
    Abort,
}

/// What stopped an item, for Skip All, which passes over a failure only of a cause it was picked at
/// or one of the item's own ([`Meter::skips_all`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Cause {
    /// The item itself; the next one may land.
    Item = 1,
    Full = 2,
    ReadOnly = 4,
    /// A drive or server that is gone or no longer answers.
    Gone = 8,
}

impl Cause {
    pub(crate) fn of(e: &std::io::Error) -> Cause {
        fn errno(e: &std::io::Error) -> Option<i32> {
            e.raw_os_error().or_else(|| {
                let inner = e.get_ref()?;
                (inner.downcast_ref().or_else(|| inner.source()?.downcast_ref())).and_then(errno)
            })
        }
        match errno(e) {
            Some(libc::ENOSPC | libc::EDQUOT) => Cause::Full,
            Some(libc::EROFS) => Cause::ReadOnly,
            Some(libc::EIO | libc::ENODEV | libc::ENXIO | libc::ENOMEDIUM) => Cause::Gone,
            Some(errno) if reprisekit::ioerr::no_answer(errno) => Cause::Gone,
            _ => Cause::Item,
        }
    }

    /// [`Cause::of`] for `src` failing to go into or out of `dir`, on `drive` when the job began: a
    /// folder that takes no change is read-only, one whose drive was unmounted is gone.
    pub(crate) fn at(e: &std::io::Error, src: &Path, dir: &Path, drive: Option<u64>) -> Cause {
        use std::io::ErrorKind as K;
        let away = |p: &Path| std::fs::symlink_metadata(p).is_err();
        let refused = matches!(e.kind(), K::PermissionDenied | K::ReadOnlyFilesystem);
        match Cause::of(e) {
            Cause::Item if drive.is_some() && drive_of(dir) != drive => Cause::Gone,
            Cause::Item if e.kind() == K::NotFound && src.parent().is_some_and(away) => Cause::Gone,
            Cause::Item if refused && !crate::ops::can_write(dir) => Cause::ReadOnly,
            cause => cause,
        }
    }
}

/// The drive `dir` is on, None when it is not there.
pub(crate) fn drive_of(dir: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(dir).ok().map(|m| m.dev())
}

/// The host's hold on the question a failed item asks: [`Asked::answer`] decides it, and dropping
/// it unanswered decides [`Decision::Abort`], so a box lost on the way ends its job.
#[derive(Debug)]
pub struct Asked(Option<Arc<Meter>>);

impl Asked {
    pub fn new(meter: Arc<Meter>) -> Self {
        Asked(Some(meter))
    }

    pub fn answer(mut self, d: Decision) {
        if let Some(m) = self.0.take() {
            m.decide(d);
        }
    }

    /// Skip this item and every later one that fails in this job ([`Meter::skips_all`]).
    pub fn skip_all(self) {
        if let Some(m) = &self.0 {
            let causes = m.failing.load(Ordering::Relaxed) | Cause::Item as u8;
            m.skip_all.fetch_or(causes, Ordering::Relaxed);
        }
        self.answer(Decision::Skip);
    }

    pub fn is_for(&self, meter: &Arc<Meter>) -> bool {
        self.0.as_ref().is_some_and(|m| Arc::ptr_eq(m, meter))
    }
}

impl Drop for Asked {
    fn drop(&mut self) {
        if let Some(m) = self.0.take() {
            m.decide(Decision::Abort);
        }
    }
}

/// The counts a [`Meter`] held at one moment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub phase: Phase,
    pub paused: bool,
    /// A failed item waits for the host's [`Decision`] ([`Meter::asking`]).
    pub asking: bool,
    /// [`Meter::cancelled`].
    pub cancelled: bool,
    pub bytes: u64,
    pub total_bytes: u64,
    pub items: u64,
    pub total_items: u64,
    /// The name of the file being written.
    pub current: String,
}

#[derive(Debug, Default)]
pub struct Meter {
    /// Set only through [`Meter::cancel`] and [`Meter::cut`], which wake a parked job.
    pub(crate) cancel: AtomicBool,
    /// Whether a cancel waits for the job ([`Meter::put_off_cancel`]), and whether one does.
    put_off: AtomicBool,
    waiting: AtomicBool,
    /// The job was given up: its cancel waits for nothing ([`Meter::cut`]).
    cut: AtomicBool,
    paused: AtomicBool,
    phase: AtomicU8,
    bytes: AtomicU64,
    total_bytes: AtomicU64,
    items: AtomicU64,
    total_items: AtomicU64,
    current: Mutex<String>,
    /// Bytes of small files written since their drive's last flush started ([`Meter::wrote_file`]).
    unflushed: AtomicU64,
    flushing: Mutex<Option<BackgroundFlush>>,
    /// The first error a flush of the job's writes met ([`Meter::flushed`]).
    flush_error: Mutex<Option<std::io::Error>>,
    /// Bumped by every step the job takes; a job whose count stands still is stuck in a call.
    stir: AtomicU64,
    /// Waits on a drive's flush under way: a slow disk, not a stuck job.
    flush_waits: AtomicU32,
    /// The index of the item the job is on.
    at: AtomicUsize,
    /// Trees [`walk`] found holding no other device, which
    /// [`crate::ops::refuse_holding_mount`] need not walk again.
    clear: Mutex<Vec<PathBuf>>,
    /// A failed item waits for a [`Decision`] instead of ending the job.
    asks: AtomicBool,
    /// The [`Cause`]s the host picked Skip All for, as bits ([`Asked::skip_all`]).
    skip_all: AtomicU8,
    /// The [`Cause`] of the failure the job holds on.
    failing: AtomicU8,
    /// The [`Decision`] on the failed item, 0 when none is asked for.
    decision: AtomicU8,
    /// Set by the job's thread as it goes to sleep in a wait ([`Meter::park`]), cleared by the
    /// store that wakes it ([`Meter::wake`]), so a reader never sees a woken job as parked.
    parked: Mutex<bool>,
    /// Wakes a parked job; every store to `cancel`, `paused` or `decision` notifies it.
    unpark: Condvar,
}

/// A file this large is flushed in windows as it is written ([`Writeback`]).
pub(crate) const WINDOW: u64 = 4 << 20;
/// Smaller files start a flush of their drive once this much of them is written...
const KICK_EVERY: u64 = 2 << 20;
/// ...and wait for it once this much is.
const FLUSH_EVERY: u64 = 8 << 20;

impl Meter {
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            phase: match self.phase.load(Ordering::Relaxed) {
                0 => Phase::Preparing,
                1 => Phase::Copying,
                3 => Phase::Waiting,
                _ => Phase::Finishing,
            },
            paused: self.paused.load(Ordering::Relaxed),
            asking: self.asking(),
            cancelled: self.cancelled(),
            bytes: self.bytes.load(Ordering::Relaxed),
            total_bytes: self.total_bytes.load(Ordering::Relaxed),
            items: self.items.load(Ordering::Relaxed),
            total_items: self.total_items.load(Ordering::Relaxed),
            current: self.current.lock().map(|s| s.clone()).unwrap_or_default(),
        }
    }

    pub fn set_paused(&self, on: bool) {
        self.wake(|| self.paused.store(on, Ordering::Relaxed));
    }

    pub(crate) fn paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    /// Whether the job was cancelled, also while it finishes what it put the cancel off for.
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire) || self.waiting.load(Ordering::Relaxed)
    }

    /// Ends a pause in the same step, so the job never goes on to another file in between.
    pub fn cancel(&self) {
        self.wake(|| {
            let stop = match self.put_off.load(Ordering::Relaxed) {
                true => &self.waiting,
                false => &self.cancel,
            };
            stop.store(true, Ordering::Relaxed);
            self.paused.store(false, Ordering::Relaxed);
        });
    }

    /// [`Meter::cancel`] of a job given up as not responding, which nothing puts off.
    fn cut(&self) {
        self.wake(|| {
            self.cut.store(true, Ordering::Relaxed);
            self.cancel.store(true, Ordering::Relaxed);
            self.paused.store(false, Ordering::Relaxed);
        });
    }

    /// While `on`, a cancel leaves the job running, also one that came since its last step: it is
    /// amid files that go together. It stops the job once this is off again.
    pub(crate) fn put_off_cancel(&self, on: bool) {
        self.wake(|| {
            if self.cut.load(Ordering::Relaxed) {
                return;
            }
            self.put_off.store(on, Ordering::Relaxed);
            let waits = self.cancelled();
            self.waiting.store(waits, Ordering::Relaxed);
            // Last, as `cancelled` reads it first: it stays true throughout.
            self.cancel.store(waits && !on, Ordering::Release);
        });
    }

    /// Whether the job's thread sleeps in a pause or a wait for a [`Decision`]. Read before a
    /// [`Meter::snapshot`], true means that snapshot stands until the next pause, answer or cancel.
    pub fn parked(&self) -> bool {
        *lock(&self.parked)
    }

    /// Hold the job's thread while `wait` is true, asleep until a store [`Meter::wake`]s it.
    fn park(&self, mut wait: impl FnMut() -> bool) {
        let mut parked = lock(&self.parked);
        while wait() {
            *parked = true;
            parked = (self.unpark.wait(parked)).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Sleep while the job's thread is parked; true when it was.
    fn sleep_while_parked(&self) -> bool {
        let parked = lock(&self.parked);
        let was = *parked;
        drop((self.unpark.wait_while(parked, |p| *p)).unwrap_or_else(PoisonError::into_inner));
        was
    }

    /// Run `store` and wake a parked job and [`watch`] to read it. The store runs under the lock
    /// the wait checks under, so the check sees all of it or none, and no store goes unseen.
    fn wake(&self, store: impl FnOnce()) {
        let mut parked = lock(&self.parked);
        store();
        *parked = false;
        self.unpark.notify_all();
    }

    pub(crate) fn removed(&self) {
        self.items.fetch_add(1, Ordering::Relaxed);
    }

    /// One step of the job that no count shows, so [`watch`] sees it moving.
    pub(crate) fn stir(&self) {
        self.stir.fetch_add(1, Ordering::Relaxed);
    }

    /// Has a failed item wait for the host's [`Decision`] instead of ending the job.
    pub fn ask_on_failure(&self) {
        self.asks.store(true, Ordering::Relaxed);
    }

    pub(crate) fn asks(&self) -> bool {
        self.asks.load(Ordering::Relaxed)
    }

    /// Whether an earlier Skip All covers the failure the job holds on, so the host answers Skip
    /// without asking. A full, read-only or gone drive asks again until Skip All is picked at it
    /// too.
    pub fn skips_all(&self) -> bool {
        self.skip_all.load(Ordering::Relaxed) & self.failing.load(Ordering::Relaxed) != 0
    }

    pub(crate) fn skips(&self, cause: Cause) -> bool {
        self.skip_all.load(Ordering::Relaxed) & cause as u8 != 0
    }

    pub fn decide(&self, d: Decision) {
        self.wake(|| self.decision.store(d as u8, Ordering::Relaxed));
    }

    pub fn asking(&self) -> bool {
        self.decision.load(Ordering::Relaxed) == Decision::Pending as u8
    }

    /// Marks the item that failed of `cause` as waiting, before the host hears of it.
    pub(crate) fn ask(&self, cause: Cause) {
        self.failing.store(cause as u8, Ordering::Relaxed);
        if self.asks.load(Ordering::Relaxed) {
            self.decide(Decision::Pending);
        }
    }

    /// Holds for the host's answer; [`Decision::Abort`] when the job does not ask or is cancelled.
    pub(crate) fn decision(&self) -> Decision {
        if !self.asks.load(Ordering::Relaxed) {
            return Decision::Abort;
        }
        let mut d = Decision::Pending;
        self.park(|| {
            d = match self.decision.load(Ordering::Relaxed) {
                _ if self.cancelled() => Decision::Abort,
                2 => Decision::Skip,
                3 => Decision::Retry,
                4 => Decision::Abort,
                _ => Decision::Pending,
            };
            d == Decision::Pending
        });
        self.decision.store(0, Ordering::Relaxed);
        crate::ops::at::remove_own_left();
        self.stir();
        d
    }

    /// The step count and whether the job is paused or waiting on a flush, for [`watch`].
    pub(crate) fn stirring(&self) -> (u64, Rest) {
        let rest = if self.paused.load(Ordering::Relaxed) || self.asking() {
            Rest::Paused
        } else if self.flush_waits.load(Ordering::Relaxed) > 0 {
            Rest::Flushing
        } else {
            Rest::No
        };
        (self.stir.load(Ordering::Relaxed), rest)
    }

    /// Run `f`, a wait on a drive's flush, under [`watch`]'s longer flush bound.
    pub(crate) fn flush_wait<T>(&self, f: impl FnOnce() -> T) -> T {
        self.flush_waits.fetch_add(1, Ordering::Relaxed);
        let out = f();
        self.flush_waits.fetch_sub(1, Ordering::Relaxed);
        self.stir();
        out
    }

    pub(crate) fn set_at(&self, index: usize) {
        self.at.store(index, Ordering::Relaxed);
        self.stir();
    }

    pub(crate) fn at(&self) -> usize {
        self.at.load(Ordering::Relaxed)
    }

    pub(crate) fn phase(&self) -> Phase {
        self.snapshot().phase
    }

    pub(crate) fn set_phase(&self, p: Phase) {
        self.stir();
        let v = match p {
            Phase::Preparing => 0,
            Phase::Copying => 1,
            Phase::Finishing => 2,
            Phase::Waiting => 3,
        };
        self.phase.store(v, Ordering::Relaxed);
    }

    pub(crate) fn add_totals(&self, t: Totals) {
        self.stir();
        self.total_bytes.fetch_add(t.bytes, Ordering::Relaxed);
        self.total_items.fetch_add(t.items, Ordering::Relaxed);
    }

    fn counted(&self) -> Totals {
        let read = |n: &AtomicU64| n.load(Ordering::Relaxed);
        Totals { bytes: read(&self.bytes), items: read(&self.items) }
    }

    /// The walk's totals stay the bar's one measure, whatever the copy counted on the way.
    pub(crate) fn settle(&self, done: Totals) {
        self.stir();
        self.bytes.store(done.bytes, Ordering::Relaxed);
        self.items.store(done.items, Ordering::Relaxed);
    }

    pub(crate) fn set_current(&self, name: &OsStr) {
        self.stir();
        if let Ok(mut s) = self.current.lock() {
            *s = name.to_string_lossy().into_owned();
        }
    }

    /// Counts `n` more bytes, then holds while paused. `Interrupted` once cancelled.
    pub(crate) fn wrote(&self, n: u64) -> std::io::Result<()> {
        self.bytes.fetch_add(n, Ordering::Relaxed);
        self.hold()
    }

    /// Whether [`walk`] went through `root` and met no folder on another device.
    pub(crate) fn walked_clear(&self, root: &Path) -> bool {
        self.clear.lock().is_ok_and(|c| c.iter().any(|p| p == root))
    }

    /// Wait out a pause; `Interrupted` once cancelled, unless that is put off.
    pub(crate) fn hold(&self) -> std::io::Result<()> {
        self.park(|| self.paused() && !self.cancelled());
        self.stir();
        if self.cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                tr!("operation-cancelled"),
            ));
        }
        Ok(())
    }

    /// `file` is written whole, `len` bytes; `windowed` when [`Writeback`] flushed it as it went.
    /// Other files on a drive start a background flush every [`KICK_EVERY`] and wait for it past
    /// [`FLUSH_EVERY`]; an internal disk is left to writeback (btrfs commits a whole transaction).
    pub(crate) fn wrote_file(&self, file: &std::fs::File, len: u64, windowed: bool) {
        self.wrote_file_on(file, len, windowed, crate::ops::on_a_drive);
    }

    /// [`Meter::wrote_file`], `on_drive` saying whether a file is on a drive.
    fn wrote_file_on(
        &self,
        file: &std::fs::File,
        len: u64,
        windowed: bool,
        on_drive: impl FnOnce(&std::fs::File) -> bool,
    ) {
        self.items.fetch_add(1, Ordering::Relaxed);
        self.stir();
        if windowed {
            return;
        }
        let piled = self.unflushed.fetch_add(len, Ordering::Relaxed) + len;
        if piled < KICK_EVERY {
            return;
        }
        if !on_drive(file) {
            self.unflushed.store(0, Ordering::Relaxed);
            return;
        }
        let Ok(mut flushing) = self.flushing.lock() else {
            return;
        };
        if let Some(h) = flushing.take() {
            if !h.is_finished() && piled < FLUSH_EVERY {
                *flushing = Some(h);
                return;
            }
            self.join(h);
        }
        self.unflushed.store(0, Ordering::Relaxed);
        #[cfg(test)]
        let fault = FLUSH_FAULT.get();
        if let Ok(f) = file.try_clone() {
            *flushing = Some(std::thread::spawn(move || {
                #[cfg(test)]
                FLUSH_FAULT.set(fault);
                (sync_fs(&f), FAILED.take())
            }));
        }
    }

    fn join(&self, h: BackgroundFlush) {
        if let Ok((r, failed)) = self.flush_wait(|| h.join()) {
            FAILED.with_borrow_mut(|all| all.extend(failed));
            self.flushed(r);
        }
    }

    /// Keep `r`, a flush's result, when it is the job's first failed one ([`Meter::flush_error`]).
    pub(crate) fn flushed(&self, r: std::io::Result<()>) {
        if let Err(e) = r {
            let mut first = lock(&self.flush_error);
            if first.is_none() {
                log::warn!("reprisefs: flushing a job's writes: {e}");
                *first = Some(e);
            }
        }
    }

    /// Wait for the background flush [`Meter::wrote_file`] started, and keep its result.
    pub(crate) fn join_flush(&self) {
        let h = lock(&self.flushing).take();
        if let Some(h) = h {
            self.join(h);
        }
    }

    /// [`Meter::join_flush`], then take the first error any of the job's flushes met.
    pub(crate) fn flush_error(&self) -> Option<std::io::Error> {
        self.join_flush();
        lock(&self.flush_error).take()
    }
}

/// Why a job's step count may stand still without the job being stuck.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rest {
    No,
    /// Held by the user, or waiting for a [`Decision`]: never a give-up.
    Paused,
    /// In a wait on a drive's flush: given [`FLUSH_ALLOWANCE`] deadlines.
    Flushing,
}

/// In deadlines: 5 min at [`crate::deadline::ACTION_DEADLINE`]. A drive's flush also writes what
/// other programs left dirty: a 10 MB/s stick flushes 3 GB in that time. A soft NFS mount fails its
/// call within it; a hard one, or a pulled stick, never answers.
const FLUSH_ALLOWANCE: u32 = 20;

/// Where [`watch`] reads the time.
#[derive(Clone)]
pub(crate) enum Clock {
    Real,
    /// A test's clock, still until [`Clock::advance`] moves it on.
    #[cfg(test)]
    Held(Arc<Mutex<Instant>>),
}

impl Clock {
    fn now(&self) -> Instant {
        match self {
            Clock::Real => Instant::now(),
            #[cfg(test)]
            Clock::Held(at) => *lock(at),
        }
    }

    #[cfg(test)]
    pub(crate) fn held() -> Clock {
        Clock::Held(Arc::new(Mutex::new(Instant::now())))
    }

    #[cfg(test)]
    pub(crate) fn advance(&self, by: Duration) {
        if let Clock::Held(at) = self {
            *lock(at) += by;
        }
    }
}

/// Cancels the job and runs `give_up` once `meter` stands still for `deadline` outside a pause, or
/// one flush lasts [`FLUSH_ALLOWANCE`] deadlines. Whichever ends the job first, it or the watch,
/// sets `ended`, so only one reports. While the job is parked the watch sleeps, and its deadline
/// starts at the wake.
pub(crate) fn watch(
    meter: &Arc<Meter>,
    ended: &Arc<AtomicBool>,
    deadline: Duration,
    clock: Clock,
    job: &'static str,
    give_up: impl FnOnce(&Meter) + Send + 'static,
) {
    let (m, ended) = (meter.clone(), ended.clone());
    let every = (deadline / 4).min(Duration::from_secs(1));
    let flush_deadline = deadline * FLUSH_ALLOWANCE;
    reprisebus::thread::start(&format!("reprisefs-{job}-watch"), move || {
        let mut headway = Headway::new(m.stirring().0, clock.now());
        while !ended.load(Ordering::Acquire) {
            std::thread::sleep(every);
            if m.sleep_while_parked() {
                headway = Headway::new(m.stirring().0, clock.now());
                continue;
            }
            if !headway.stalled(m.stirring(), clock.now(), deadline, flush_deadline)
                || ended.swap(true, Ordering::AcqRel)
            {
                continue;
            }
            #[cfg(test)]
            crate::testfs::dead::at("give up", &give_up_key(&m));
            m.cut();
            log::warn!("reprisefs: a {job} stood still past its deadline; giving up");
            give_up(&m);
            return;
        }
    });
}

/// Where a test holds [`watch`]: after it claimed the job's end, before it cancels the job.
#[cfg(test)]
pub(crate) fn give_up_key(m: &Arc<Meter>) -> PathBuf {
    PathBuf::from(format!("meter-{:p}", Arc::as_ptr(m)))
}

/// [`watch`]'s memory of the last step it saw and when, and when the flush it is in began.
struct Headway {
    stir: u64,
    at: Instant,
    flush_from: Option<Instant>,
}

impl Headway {
    fn new(stir: u64, at: Instant) -> Self {
        Headway { stir, at, flush_from: None }
    }

    /// Whether the job stood still for `deadline`, or one flush lasted `flush_deadline`.
    fn stalled(
        &mut self,
        (stir, rest): (u64, Rest),
        now: Instant,
        deadline: Duration,
        flush_deadline: Duration,
    ) -> bool {
        if rest == Rest::Paused || stir != self.stir {
            *self = Headway::new(stir, now);
        }
        match rest {
            Rest::Paused => false,
            Rest::Flushing => {
                self.at = now;
                now.duration_since(*self.flush_from.get_or_insert(now)) >= flush_deadline
            }
            Rest::No => {
                self.flush_from = None;
                now.duration_since(self.at) >= deadline
            }
        }
    }
}

/// What a put's sources add up to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub bytes: u64,
    pub items: u64,
}

impl std::ops::Add for Totals {
    type Output = Totals;
    fn add(self, o: Totals) -> Totals {
        Totals { bytes: self.bytes + o.bytes, items: self.items + o.items }
    }
}

/// The bytes and files under `src` a copy writes: a link is one item of no bytes, but a top-level
/// one is read through with `follow`; devices and sockets are left out. None once cancelled. A tree
/// on one device is noted on `m` ([`Meter::walked_clear`]).
pub(crate) fn walk(src: &Path, follow: bool, m: &Meter) -> Option<Totals> {
    let mut mount = false;
    let t = walk_in(src, follow, None, m, &mut mount)?;
    if !mount && let Ok(mut c) = m.clear.lock() {
        c.push(src.to_path_buf());
    }
    Some(t)
}

/// [`walk`] of `src`, inside a folder on `parent_dev`; sets `mount` on meeting a mount root.
fn walk_in(
    src: &Path,
    follow: bool,
    parent_dev: Option<u64>,
    m: &Meter,
    mount: &mut bool,
) -> Option<Totals> {
    use std::os::unix::fs::MetadataExt;
    if m.cancelled() {
        return None;
    }
    let meta = if follow { std::fs::metadata(src) } else { std::fs::symlink_metadata(src) };
    let Ok(meta) = meta else {
        return Some(Totals::default());
    };
    if meta.is_file() {
        return Some(Totals { bytes: meta.len(), items: 1 });
    }
    if !meta.is_dir() {
        let link = meta.file_type().is_symlink();
        return Some(Totals { bytes: 0, items: u64::from(link) });
    }
    *mount |= parent_dev.is_some_and(|d| crate::ops::mount_root(meta.dev(), d));
    let mut sum = Totals::default();
    for entry in std::fs::read_dir(src).into_iter().flatten().flatten() {
        m.stir();
        sum = sum + walk_in(&entry.path(), false, Some(meta.dev()), m, mount)?;
    }
    Some(sum)
}

// Found here by the copy routines under a put, not through every caller's arguments.
thread_local! {
    static METER: RefCell<Option<Arc<Meter>>> = const { RefCell::new(None) };
}

/// Run `f` with `meter` counting what the copy routines write on this thread.
pub(crate) fn metered<T>(meter: &Arc<Meter>, f: impl FnOnce() -> T) -> T {
    METER.with(|m| *m.borrow_mut() = Some(meter.clone()));
    let out = f();
    METER.with(|m| *m.borrow_mut() = None);
    out
}

pub(crate) fn current() -> Option<Arc<Meter>> {
    METER.with(|m| m.borrow().clone())
}

/// [`Meter::join_flush`] of this thread's job, for [`failed_since`].
pub(crate) fn join_flush() {
    if let Some(m) = current() {
        m.join_flush();
    }
}

/// Asks the host about an entry of a folder copy that failed: the entry's source path and the
/// error. Returns the host's [`Decision`] and, for a Skip or a Cancel, how the put names the entry.
pub(crate) type EntryAsk = Box<dyn Fn(&Path, std::io::Error) -> (Decision, Why)>;

thread_local! {
    static ASK_ENTRY: RefCell<Option<EntryAsk>> = const { RefCell::new(None) };
    /// The path a copy reaches entries by, and the path [`entry_failed`] names them by instead.
    static SHOWN: RefCell<Option<(PathBuf, PathBuf)>> = const { RefCell::new(None) };
}

/// Run `f` with each entry a folder copy on this thread fails at put to `ask` ([`entry_failed`]).
pub(crate) fn asking_entries<T>(ask: Option<EntryAsk>, f: impl FnOnce() -> T) -> T {
    ASK_ENTRY.with(|a| *a.borrow_mut() = ask);
    let out = f();
    ASK_ENTRY.with(|a| *a.borrow_mut() = None);
    out
}

/// Run `f` with each entry under `access` that [`entry_failed`] puts to the host named under
/// `shown`: a merge copies a folder by its `/proc/self/fd/N` path but names it by its own.
pub(crate) fn shown_as<T>(access: &Path, shown: &Path, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<(PathBuf, PathBuf)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            SHOWN.set(self.0.take());
        }
    }
    let _restore = Restore(SHOWN.replace(Some((access.to_path_buf(), shown.to_path_buf()))));
    f()
}

/// What this thread's job counted so far, for [`entry_failed`].
pub(crate) fn counted() -> Totals {
    current().map(|m| m.counted()).unwrap_or_default()
}

/// The host's answer about `from`, an entry of a folder copy that failed with `e`; `Err(e)` when
/// this thread asks no one, and the copy fails whole. A Retry counts the entry from `before` again.
pub(crate) fn entry_failed(
    from: &Path,
    e: std::io::Error,
    before: Totals,
) -> std::io::Result<(Decision, Why)> {
    let shown = SHOWN.with_borrow(|s| {
        let (access, shown) = s.as_ref()?;
        Some(shown.join(from.strip_prefix(access).ok()?))
    });
    let from = shown.as_deref().unwrap_or(from);
    let answer = ASK_ENTRY.with(|a| match a.borrow().as_ref() {
        Some(ask) => Ok(ask(from, e)),
        None => Err(e),
    })?;
    if let (Decision::Retry, Some(m)) = (answer.0, current()) {
        m.settle(before);
    }
    Ok(answer)
}

/// One step of an uncounted walk or remove under this thread's job, so [`watch`] sees it moving.
pub(crate) fn step() {
    METER.with(|m| {
        if let Some(m) = m.borrow().as_ref() {
            m.stir();
        }
    });
}

/// One [`step`] of a [`Look`], which waits out a pause, and whether it goes on: false once it was
/// given up or dropped.
pub fn go_on() -> bool {
    current().is_none_or(|m| m.hold().is_ok())
}

/// The steps ([`go_on`]) of a read, for a host whose own timer gives it up.
#[derive(Clone, Default)]
pub struct Steps(Arc<Meter>);

impl Steps {
    pub fn over<T>(&self, read: impl FnOnce() -> T) -> T {
        metered(&self.0, read)
    }

    pub fn taken(&self) -> u64 {
        self.0.stirring().0
    }
}

/// A read on a thread of the host's that goes through a tree, given up once its steps
/// ([`go_on`]) stand still, as [`watch`] gives up on a job. Dropping it stops the read.
#[derive(Default)]
pub struct Look {
    meter: Arc<Meter>,
    ended: Arc<AtomicBool>,
    gave_up: Arc<AtomicBool>,
}

impl Look {
    /// `read`, for its thread: None when the look was given up or dropped before it ended, as
    /// what it read is cut short then.
    pub fn over<T, F: FnOnce() -> T>(&self, read: F) -> impl FnOnce() -> Option<T> + use<T, F> {
        let (meter, ended) = (self.meter.clone(), self.ended.clone());
        move || {
            if meter.cancelled() {
                return None;
            }
            let out = metered(&meter, read);
            (!ended.swap(true, Ordering::AcqRel)).then_some(out)
        }
    }

    /// [`Look::over`] for a `change`, whose answer is heard however it ended: it says what was
    /// done.
    pub fn over_change<T, F: FnOnce() -> T>(
        &self,
        change: F,
    ) -> impl FnOnce() -> Option<T> + use<T, F> {
        let meter = self.meter.clone();
        move || Some(metered(&meter, change))
    }

    pub fn meter(&self) -> &Arc<Meter> {
        &self.meter
    }

    /// Gives it up, then runs `wake`, once it stands still for `deadline` from now on.
    pub fn give_up_after(&self, deadline: Duration, wake: impl FnOnce() + Send + 'static) {
        let gave_up = self.gave_up.clone();
        let (meter, ended) = (&self.meter, &self.ended);
        watch(meter, ended, deadline, Clock::Real, "look", move |_| {
            gave_up.store(true, Ordering::Release);
            wake();
        });
    }

    pub fn gave_up(&self) -> bool {
        self.gave_up.load(Ordering::Acquire)
    }
}

impl Drop for Look {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::Release);
        self.meter.cancel();
    }
}

/// Run `f`, a flush, outside this thread's job's [`watch`] ([`Meter::flush_wait`]).
pub(crate) fn flushing<T>(f: impl FnOnce() -> T) -> T {
    match current() {
        Some(m) => m.flush_wait(f),
        None => f(),
    }
}

/// Keeps a large file's dirty pages to about two windows: each full window is sent to the disk
/// and the one before it waited for. A window over a hole is as long as the hole.
#[derive(Default)]
pub(crate) struct Writeback {
    waited: u64,
    sent: u64,
}

impl Writeback {
    /// `file` holds `len` bytes so far. An error is told only here: the kernel counts it as seen, so
    /// a later fsync of the file, opened anew, says that all is on the disk.
    pub(crate) fn advance(
        &mut self,
        file: &std::fs::File,
        len: u64,
        meter: &Meter,
    ) -> std::io::Result<()> {
        let full = len - len % WINDOW;
        if full <= self.sent {
            return Ok(());
        }
        sync_range(file, self.sent, full, libc::SYNC_FILE_RANGE_WRITE)?;
        if self.waited < self.sent {
            meter.flush_wait(|| sync_range(file, self.waited, self.sent, WRITTEN))?;
        }
        (self.waited, self.sent) = (self.sent, full);
        Ok(())
    }

    /// Waits for the last of the `len` bytes of `file`: two windows at most.
    pub(crate) fn finish(
        self,
        file: &std::fs::File,
        len: u64,
        meter: &Meter,
    ) -> std::io::Result<()> {
        #[cfg(test)]
        if let Some(FlushFault::Eio) = FLUSH_FAULT.get() {
            return Err(std::io::Error::from_raw_os_error(libc::EIO));
        }
        meter.flush_wait(|| sync_range(file, self.waited, len, WRITTEN))
    }

    /// Whether any window was sent: the file was large enough to be flushed as it went.
    pub(crate) fn used(&self) -> bool {
        self.sent > 0
    }
}

/// [`sync_range`] sends the bytes and returns once they are on the disk.
const WRITTEN: libc::c_uint = libc::SYNC_FILE_RANGE_WAIT_BEFORE
    | libc::SYNC_FILE_RANGE_WRITE
    | libc::SYNC_FILE_RANGE_WAIT_AFTER;

fn sync_range(
    file: &std::fs::File,
    from: u64,
    to: u64,
    flags: libc::c_uint,
) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    // SAFETY: `file` is open; sync_file_range reads no memory.
    let sent = os_result(unsafe {
        libc::sync_file_range(file.as_raw_fd(), from as i64, (to - from) as i64, flags)
    });
    told(file, sent)
}

/// Its result, and what it adds to [`FAILED`].
type BackgroundFlush = std::thread::JoinHandle<(std::io::Result<()>, Vec<Option<u64>>)>;

thread_local! {
    /// The device number of the drive of each flush of this thread that failed, None where the
    /// drive did not say it.
    static FAILED: RefCell<Vec<Option<u64>>> = const { RefCell::new(Vec::new()) };
}

fn device_of(file: &std::fs::File) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    file.metadata().ok().map(|m| m.dev())
}

/// Has [`failed_since`] know that the flush `done` of `file` failed. The kernel tells a lost write
/// of a drive's own tables once, and the next flush says that all is on the disk.
fn told(file: &std::fs::File, done: std::io::Result<()>) -> std::io::Result<()> {
    #[cfg(test)]
    let done = match FLUSH_FAULT.get() {
        Some(FlushFault::After(0)) => {
            FLUSH_FAULT.set(None);
            Err(std::io::Error::from_raw_os_error(libc::EIO))
        }
        Some(FlushFault::After(n)) => {
            FLUSH_FAULT.set(Some(FlushFault::After(n - 1)));
            done
        }
        _ => done,
    };
    done.inspect_err(|_| FAILED.with_borrow_mut(|failed| failed.push(device_of(file))))
}

/// How many flushes of this thread failed, for a later [`failed_since`].
pub(crate) fn failed_flushes() -> usize {
    FAILED.with_borrow(Vec::len)
}

/// Whether a flush of this thread on the drive of `file` failed after the first `before`.
pub(crate) fn failed_since(before: usize, file: &std::fs::File) -> bool {
    let drive = device_of(file);
    FAILED
        .with_borrow(|all| all[before..].iter().any(|failed| failed.is_none() || *failed == drive))
}

/// Flushes the file or folder `file`.
pub(crate) fn sync_file(file: &std::fs::File) -> std::io::Result<()> {
    told(file, file.sync_all())
}

/// Tests: how a flush misbehaves on a thread ([`FLUSH_FAULT`]).
#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) enum FlushFault {
    /// Fails with EIO, as on a drive that cannot write.
    Eio,
    /// Only the flush after this many others fails with EIO.
    After(u32),
    /// The flush of one file fails with EPERM, as sshfs answers whatever its server could not do.
    Denied,
    /// A write that failed shows only as the file is closed, as on sshfs.
    AtClose,
    /// A FUSE program's drive with `left` bytes free, which tells no write and no close what it
    /// could not write.
    ByHandle { hidden: Hidden, left: u64 },
    /// Waits at this barrier before flushing, as on a drive that stops answering.
    Hang(&'static std::sync::Barrier),
}

/// Tests: what the drive of [`FlushFault::ByHandle`] hides.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hidden {
    Nothing,
    /// An error, told to an fsync of the handle that wrote.
    Error,
    /// A cut end, which shows once the file is closed.
    Cut,
    /// A part cut out of the middle, room for the rest coming free after the first look.
    Middle,
    /// Whether anything was cut, as another program has the file open.
    Open,
}

#[cfg(test)]
thread_local! {
    pub(crate) static FLUSH_FAULT: std::cell::Cell<Option<FlushFault>> =
        const { std::cell::Cell::new(None) };
}

/// Fails with a write error the file system met since `file` was opened, whoever wrote.
pub(crate) fn sync_fs(file: &std::fs::File) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    #[cfg(test)]
    match FLUSH_FAULT.get() {
        Some(FlushFault::Eio) => {
            return told(file, Err(std::io::Error::from_raw_os_error(libc::EIO)));
        }
        Some(FlushFault::Hang(b)) => {
            b.wait();
        }
        Some(_) | None => {}
    }
    // SAFETY: the fd is open for the call.
    told(file, os_result(unsafe { libc::syncfs(file.as_raw_fd()) }))
}

fn os_result(r: libc::c_int) -> std::io::Result<()> {
    match r {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testbus::{CEILING, until};
    use std::sync::mpsc::RecvTimeoutError;

    #[test]
    fn skip_all_covers_a_full_drive_only_once_picked_at_one() {
        let asked = |m: &Arc<Meter>, errno| {
            m.ask(Cause::of(&std::io::Error::from_raw_os_error(errno)));
            m.skips_all()
        };
        let m = Arc::new(Meter::default());
        m.ask_on_failure();
        assert!(!asked(&m, libc::ENOENT));
        Asked::new(m.clone()).skip_all();
        assert!(asked(&m, libc::EACCES) && asked(&m, libc::ENOENT));
        for errno in [libc::ENOSPC, libc::EDQUOT, libc::EROFS, libc::EIO, libc::ENODEV] {
            assert!(!asked(&m, errno), "{errno}");
        }
        asked(&m, libc::ENOSPC);
        Asked::new(m.clone()).skip_all();
        assert!(asked(&m, libc::EDQUOT) && asked(&m, libc::ENOENT));
        assert!(!asked(&m, libc::EROFS));
    }

    #[test]
    fn a_cause_is_read_through_the_name_of_an_entry() {
        let full = || std::io::Error::from_raw_os_error(libc::ENOSPC);
        let named = crate::ops::in_tree(Path::new("sub/a"), full());
        assert_eq!(Cause::of(&named), Cause::Full);
        assert_eq!(Cause::of(&std::io::Error::other(full())), Cause::Full);
        assert_eq!(Cause::of(&std::io::Error::other("x")), Cause::Item);
        let cut = crate::ops::in_tree(
            Path::new("a"),
            std::io::Error::from_raw_os_error(libc::ECONNABORTED),
        );
        assert_eq!(Cause::of(&cut), Cause::Gone);
    }

    #[test]
    fn a_walk_counts_files_and_links_and_their_bytes() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("d");
        std::fs::create_dir_all(d.join("sub")).unwrap();
        std::fs::write(d.join("a"), vec![0; 300]).unwrap();
        std::fs::write(d.join("sub/b"), vec![0; 700]).unwrap();
        std::os::unix::fs::symlink("a", d.join("link")).unwrap();
        let got = walk(&d, true, &Meter::default()).unwrap();
        assert_eq!(got, Totals { bytes: 1000, items: 3 });
        let cancelled = Meter::default();
        cancelled.cancel();
        assert_eq!([&d, &d.join("a")].map(|p| walk(p, true, &cancelled)), [None; 2]);
    }

    #[test]
    fn small_files_start_a_flush_only_on_a_drive() {
        let t = tempfile::tempdir().unwrap();
        let file = std::fs::File::create(t.path().join("f")).unwrap();
        let flushes = |drive: bool| {
            let m = Meter::default();
            m.wrote_file_on(&file, KICK_EVERY - 1, false, |_| drive);
            assert!(m.flushing.lock().unwrap().is_none(), "under {KICK_EVERY} bytes");
            m.wrote_file_on(&file, 1, false, |_| drive);
            let started = m.flushing.lock().unwrap().take().map(|h| h.join().unwrap());
            assert_eq!(m.unflushed.load(Ordering::Relaxed), 0);
            assert_eq!(m.items.load(Ordering::Relaxed), 2);
            started.is_some()
        };
        assert!(flushes(true));
        assert!(!flushes(false), "an internal disk is left to the kernel's writeback");
    }

    #[test]
    fn a_failed_background_flush_is_kept_for_the_jobs_end() {
        FLUSH_FAULT.set(Some(FlushFault::Eio));
        let t = tempfile::tempdir().unwrap();
        let file = std::fs::File::create(t.path().join("f")).unwrap();
        let m = Meter::default();
        let before = failed_flushes();
        m.wrote_file_on(&file, KICK_EVERY, false, |_| true);
        let got = m.flush_error().and_then(|e| e.raw_os_error());
        assert_eq!(got, Some(libc::EIO));
        assert!(failed_since(before, &file) && !failed_since(failed_flushes(), &file));
        let other = std::fs::File::open("/dev/shm").unwrap();
        assert!(!failed_since(before, &other), "another drive");
    }

    #[test]
    fn a_snapshot_says_when_a_failed_item_waits_for_its_answer() {
        let m = Arc::new(Meter::default());
        m.ask_on_failure();
        assert!(!m.snapshot().asking);
        m.ask(Cause::Item);
        assert!(m.snapshot().asking);
        Asked::new(m.clone()).answer(Decision::Skip);
        assert!(!m.snapshot().asking);
        assert_eq!(m.decision(), Decision::Skip);
        assert!(!m.snapshot().asking);
    }

    #[test]
    fn a_paused_meter_holds_until_resumed_or_cancelled() {
        let m = Arc::new(Meter::default());
        m.set_paused(true);
        let held = m.clone();
        let t = std::thread::spawn(move || held.wrote(10));
        std::thread::sleep(Duration::from_millis(120));
        assert!(!t.is_finished());
        m.set_paused(false);
        assert!(t.join().unwrap().is_ok());
        assert_eq!(m.snapshot().bytes, 10);

        m.set_paused(true);
        let held = m.clone();
        let t = std::thread::spawn(move || held.wrote(1));
        m.cancel();
        assert!(!m.snapshot().paused);
        let e = t.join().unwrap().unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::Interrupted);
    }

    #[test]
    fn a_cancel_put_off_stops_the_job_once_it_is_not_and_one_that_gave_up_at_once() {
        let m = Meter::default();
        m.cancel();
        m.put_off_cancel(true);
        assert!(m.cancelled() && m.wrote(1).is_ok(), "it came just before");
        m.put_off_cancel(false);
        assert!(m.cancelled() && m.wrote(1).is_err());

        let m = Meter::default();
        m.put_off_cancel(true);
        assert!(!m.cancelled() && m.wrote(1).is_ok());
        m.set_paused(true);
        m.cancel();
        assert!(m.cancelled() && m.wrote(1).is_ok(), "the pause ends");
        m.cut();
        assert!(m.wrote(1).is_err());
        m.put_off_cancel(true);
        assert!(m.wrote(1).is_err());
    }

    /// Runs `wait` on a thread of its own: the thread's `/proc` task folder, and what `wait`
    /// returns once it does.
    fn held<T: Send + 'static>(
        m: &Arc<Meter>,
        wait: fn(&Meter) -> T,
    ) -> (PathBuf, std::sync::mpsc::Receiver<T>) {
        let (task_tx, task) = std::sync::mpsc::channel();
        let (done_tx, done) = std::sync::mpsc::channel();
        let m = m.clone();
        std::thread::spawn(move || {
            let task = std::fs::read_link("/proc/thread-self").expect("a task link");
            task_tx.send(task).expect("the test waits");
            let _ = done_tx.send(wait(&m));
        });
        let task = task.recv().expect("the thread starts");
        (Path::new("/proc").join(task), done)
    }

    fn switches(task: &Path) -> u64 {
        std::fs::read_to_string(task.join("status"))
            .expect("the thread's status")
            .lines()
            .filter(|l| l.contains("ctxt_switches"))
            .filter_map(|l| l.split_whitespace().last()?.parse::<u64>().ok())
            .sum()
    }

    /// The context switches the thread of `task` makes over 500 ms, once settled into its wait.
    fn switches_while_held(task: &Path) -> u64 {
        std::thread::sleep(Duration::from_millis(100));
        let before = switches(task);
        std::thread::sleep(Duration::from_millis(500));
        switches(task) - before
    }

    #[test]
    fn a_paused_job_or_one_waiting_on_its_answer_sleeps_until_woken() {
        let m = Arc::new(Meter::default());
        m.set_paused(true);
        let (task, done) = held(&m, |m| m.hold().is_ok());
        let n = switches_while_held(&task);
        assert!(n <= 1, "a paused job's thread sleeps, not {n} switches in 500 ms");
        assert!(m.parked(), "a paused job says it is parked");
        m.set_paused(false);
        assert_eq!(done.recv_timeout(CEILING), Ok(true));
        assert!(!m.parked());

        m.ask_on_failure();
        m.ask(Cause::Item);
        let (task, done) = held(&m, Meter::decision);
        let n = switches_while_held(&task);
        assert!(n <= 1, "a job waiting on its answer sleeps, not {n} switches in 500 ms");
        assert!(m.parked(), "a job waiting on its answer says it is parked");
        m.decide(Decision::Skip);
        assert_eq!(done.recv_timeout(CEILING), Ok(Decision::Skip));
    }

    fn parks(m: &Meter) {
        while !m.parked() {
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_job_reads_unparked_from_the_store_that_wakes_it_until_it_parks_again() {
        let m = Arc::new(Meter::default());
        m.ask_on_failure();
        m.ask(Cause::Item);
        let (_, done) = held(&m, Meter::decision);
        parks(&m);
        m.set_paused(true);
        parks(&m);
        m.decide(Decision::Skip);
        assert!(!m.parked());
        assert_eq!(done.recv_timeout(CEILING), Ok(Decision::Skip));

        let (_, done) = held(&m, |m| m.hold().is_ok());
        parks(&m);
        m.set_paused(false);
        assert!(!m.parked());
        assert_eq!(done.recv_timeout(CEILING), Ok(true));
    }

    #[test]
    fn a_wait_on_an_answer_ends_at_once_on_the_answer_a_dropped_question_or_a_cancel() {
        let answered = |m: &Arc<Meter>| Asked::new(m.clone()).answer(Decision::Retry);
        assert_eq!(wait_ended_by(answered), Ok(Decision::Retry));
        assert_eq!(wait_ended_by(|m| drop(Asked::new(m.clone()))), Ok(Decision::Abort));
        assert_eq!(wait_ended_by(|m| m.cancel()), Ok(Decision::Abort));
    }

    /// What a job held on its answer picks once `end` runs.
    fn wait_ended_by(end: impl FnOnce(&Arc<Meter>)) -> Result<Decision, RecvTimeoutError> {
        let m = Arc::new(Meter::default());
        m.ask_on_failure();
        m.ask(Cause::Item);
        let (_, done) = held(&m, Meter::decision);
        std::thread::sleep(Duration::from_millis(100));
        end(&m);
        done.recv_timeout(CEILING)
    }

    #[test]
    fn a_look_goes_on_while_it_steps_and_ends_once_it_is_given_up_or_dropped() {
        let deadline = Duration::from_millis(400);
        let look = Look::default();
        look.give_up_after(deadline, || {});
        let read = look.over(|| {
            for _ in 0..10 {
                std::thread::sleep(deadline / 8);
                assert!(go_on());
            }
            7
        });
        assert_eq!((read(), look.gave_up()), (Some(7), false));

        let look = Look::default();
        let (woke, woken) = std::sync::mpsc::channel();
        look.give_up_after(Duration::from_millis(20), move || woke.send(()).unwrap());
        let read = look.over(|| {
            woken.recv_timeout(CEILING).unwrap();
            go_on()
        });
        assert_eq!((read(), look.gave_up()), (None, true));

        let look = Look::default();
        let read = look.over(|| panic!("it never starts"));
        drop(look);
        assert_eq!(read(), None::<()>);
    }

    /// Polls a [`Headway`] every 25 ms of a made-up clock for 400 ms while `stirring` gives the
    /// meter at each poll; true when it stalled at a 100 ms deadline and a `flush_ms` flush bound.
    fn stalls_by(flush_ms: u64, mut stirring: impl FnMut(u32) -> (u64, Rest)) -> bool {
        let start = Instant::now();
        let mut h = Headway::new(0, start);
        (1..=16).any(|n| {
            let now = start + Duration::from_millis(25) * n;
            let (deadline, flush) = (Duration::from_millis(100), Duration::from_millis(flush_ms));
            h.stalled(stirring(n), now, deadline, flush)
        })
    }

    fn stalls(stirring: impl FnMut(u32) -> (u64, Rest)) -> bool {
        stalls_by(1000, stirring)
    }

    #[test]
    fn a_slow_step_that_keeps_stepping_or_flushes_outlives_the_deadline() {
        assert!(!stalls(|n| (u64::from(n * 25 / 40), Rest::No)), "400 ms of steps 40 ms apart");
        assert!(!stalls(|_| (0, Rest::Flushing)), "a 400 ms flush");
        assert!(!stalls(|_| (0, Rest::Paused)), "a 400 ms pause");
        assert!(stalls(|_| (0, Rest::No)), "400 ms without a step gives up");
    }

    #[test]
    fn a_flush_past_its_own_bound_gives_up_and_a_pause_never_does() {
        assert!(stalls_by(300, |_| (0, Rest::Flushing)), "a 400 ms flush with a 300 ms bound");
        assert!(
            !stalls_by(300, |n| (u64::from(n / 8), Rest::Flushing)),
            "two 200 ms flushes, each under the bound"
        );
        assert!(
            !stalls_by(300, |n| (0, if n % 4 == 0 { Rest::Paused } else { Rest::Flushing })),
            "a flush paused every 100 ms starts its bound again"
        );
        assert!(
            stalls_by(300, |n| (0, if n <= 10 { Rest::Flushing } else { Rest::No })),
            "a flush that ends without a step still owes the step deadline"
        );
    }

    #[test]
    fn a_step_stirs_and_a_flush_rests_the_meter_it_runs_under() {
        let m = Arc::new(Meter::default());
        metered(&m, || {
            step();
            assert_eq!(m.stirring(), (1, Rest::No));
            flushing(|| assert_eq!(m.stirring(), (1, Rest::Flushing)));
            m.set_paused(true);
            flushing(|| assert_eq!(m.stirring(), (2, Rest::Paused)));
            m.set_paused(false);
        });
        assert_eq!(m.stirring(), (3, Rest::No), "a flush's end is a step");
    }

    #[test]
    fn a_large_file_is_waited_for_a_window_at_a_time_and_a_hole_in_it_at_once() {
        let file = tempfile::tempfile().unwrap();
        let (m, mut back) = (Meter::default(), Writeback::default());
        let mut waits = |len: u64| {
            back.advance(&file, len, &m).unwrap();
            m.stirring().0
        };
        let past = 1 << 40;
        let lens = [WINDOW - 1, WINDOW, 2 * WINDOW, past, past + WINDOW];
        assert_eq!(lens.map(&mut waits), [0, 0, 1, 2, 3]);
        assert_eq!(back.waited, past);
        back.finish(&file, past + WINDOW, &m).unwrap();
        assert_eq!(m.stirring().0, 4);
        // A pipe has no windows to flush.
        let (_end, pipe) = std::io::pipe().unwrap();
        let pipe = std::fs::File::from(std::os::fd::OwnedFd::from(pipe));
        assert!(Writeback::default().advance(&pipe, WINDOW, &m).is_err());
    }

    #[test]
    fn a_watch_gives_up_on_a_meter_that_stands_still() {
        let m = Arc::new(Meter::default());
        let ended = Arc::new(AtomicBool::new(false));
        let (gave_up, given) = std::sync::mpsc::channel();
        watch(&m, &ended, Duration::from_millis(20), Clock::Real, "test", move |_| {
            gave_up.send(()).expect("the test waits")
        });
        assert_eq!(given.recv_timeout(CEILING), Ok(()));
        assert!(m.cancelled());
        assert!(ended.load(Ordering::Acquire), "the watch ended the job");
    }

    /// Starts a [`watch`] on `m` with a 200 ms deadline of `clock`, its thread named for `job`:
    /// its `/proc` task folder, the job's end flag, and when the watch gave up, if it does.
    fn watched(
        m: &Arc<Meter>,
        job: &'static str,
        clock: Clock,
    ) -> (PathBuf, Arc<AtomicBool>, std::sync::mpsc::Receiver<Instant>) {
        let ended = Arc::new(AtomicBool::new(false));
        let (gave_up, given) = std::sync::mpsc::channel();
        watch(m, &ended, Duration::from_millis(200), clock, job, move |_| {
            let _ = gave_up.send(Instant::now());
        });
        let comm: String = format!("reprisefs-{job}-watch").chars().take(15).collect();
        let named = |t: &std::fs::DirEntry| {
            std::fs::read_to_string(t.path().join("comm")).is_ok_and(|c| c.trim_end() == comm)
        };
        let task = (0..100)
            .find_map(|_| {
                let found = std::fs::read_dir("/proc/self/task")
                    .expect("the task list")
                    .flatten()
                    .find(named);
                if found.is_none() {
                    std::thread::sleep(Duration::from_millis(10));
                }
                found
            })
            .expect("the watch thread starts");
        (task.path(), ended, given)
    }

    #[test]
    fn a_held_jobs_watch_sleeps_until_the_hold_ends_and_ends_with_the_job() {
        let m = Arc::new(Meter::default());
        m.set_paused(true);
        let (watch_task, ended, _given) = watched(&m, "held", Clock::held());
        let (_, done) = held(&m, |m| m.hold().is_ok());
        let n = switches_while_held(&watch_task);
        assert!(n <= 1, "a paused job's watch sleeps, not {n} switches in 500 ms");
        m.set_paused(false);
        assert_eq!(done.recv_timeout(CEILING), Ok(true));

        m.ask_on_failure();
        m.ask(Cause::Item);
        let (_, done) = held(&m, Meter::decision);
        let n = switches_while_held(&watch_task);
        assert!(
            n <= 1,
            "the watch of a job waiting on its answer sleeps, not {n} switches in 500 ms"
        );
        m.cancel();
        assert_eq!(done.recv_timeout(CEILING), Ok(Decision::Abort));
        ended.store(true, Ordering::Release);
        until("the watch ends with its job", || !watch_task.exists());
    }

    #[test]
    fn the_time_a_job_is_held_counts_nothing_towards_its_give_up() {
        let m = Arc::new(Meter::default());
        m.set_paused(true);
        let (_, _, given) = watched(&m, "rest", Clock::Real);
        let (_, done) = held(&m, |m| m.hold().is_ok());
        assert!(
            given.recv_timeout(Duration::from_millis(600)).is_err(),
            "no give-up over three deadlines paused"
        );
        let resumed = Instant::now();
        m.set_paused(false);
        assert_eq!(done.recv_timeout(CEILING), Ok(true));
        let gave_up = given
            .recv_timeout(CEILING)
            .expect("a job that stands still once resumed is given up on");
        assert!(
            gave_up - resumed >= Duration::from_millis(200),
            "the give-up comes a deadline after Resume, not {:?}",
            gave_up - resumed
        );
    }

    #[test]
    fn a_measure_and_an_uncounted_erase_step_per_entry() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("d");
        std::fs::create_dir_all(d.join("sub")).unwrap();
        for i in 0..40 {
            std::fs::write(d.join(if i % 2 == 0 { "sub" } else { "." }).join(format!("f{i}")), "x")
                .unwrap();
        }
        let m = Arc::new(Meter::default());
        let before = m.stirring().0;
        metered(&m, || crate::bincap::item_size(&d, u64::MAX)).unwrap();
        let measured = m.stirring().0;
        assert!(measured - before >= 40, "one step per entry measured");
        let made = crate::ops::build_dir(
            &d,
            crate::ops::Top::Follow,
            &t.path().join("copy"),
            &AtomicBool::new(false),
        );
        metered(&m, || crate::ops::erase_made(&d, &made.unwrap())).unwrap();
        assert!(m.stirring().0 - measured >= 40, "one step per entry erased");
        assert!(!d.exists());
        assert_eq!(m.snapshot().items, 0, "nothing counts on the bar");
    }
}
