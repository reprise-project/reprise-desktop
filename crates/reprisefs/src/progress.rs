//! How far a put or a removal has got: totals from a walk of its sources, bytes and items done,
//! pause and cancel. The job's thread writes a [`Meter`]; the host reads a [`Snapshot`].

use crate::ops::Why;
use reprisekit::tr;
use std::cell::RefCell;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    /// Walking the sources for the totals.
    #[default]
    Preparing,
    /// Waiting for another job on the same file to end before it starts.
    Waiting,
    Copying,
    /// The last byte is written; the destination's drive is being flushed.
    Finishing,
}

/// What the host picked for an item that failed in a job that asks ([`Meter::ask_on_failure`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Decision {
    /// Not answered yet; the job holds as in a pause.
    Pending = 1,
    /// Go on with the next item.
    Skip,
    /// Run the same item again.
    Retry,
    /// End the job here.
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
                (inner
                    .downcast_ref()
                    .or_else(|| inner.source()?.downcast_ref()))
                .and_then(errno)
            })
        }
        match errno(e) {
            Some(libc::ENOSPC | libc::EDQUOT) => Cause::Full,
            Some(libc::EROFS) => Cause::ReadOnly,
            Some(
                libc::EIO
                | libc::ENODEV
                | libc::ENXIO
                | libc::ENOMEDIUM
                | libc::ENOTCONN
                | libc::ESTALE
                | libc::ETIMEDOUT
                | libc::ESHUTDOWN
                | libc::EHOSTDOWN
                | libc::EHOSTUNREACH
                | libc::ENETUNREACH,
            ) => Cause::Gone,
            _ => Cause::Item,
        }
    }

    /// [`Cause::of`] for `src` failing to go into, or out of, `dir`, which was on `drive` when the
    /// job began, None when it was not there: a folder that takes no change is read-only, and one
    /// whose drive was unmounted is gone.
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

    /// Whether it is the question of the job `meter` measures.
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
    pub bytes: u64,
    pub total_bytes: u64,
    pub items: u64,
    pub total_items: u64,
    /// The name of the file being written.
    pub current: String,
    pub resumed: Option<Resumed>,
}

/// When a job last began copying or came out of a pause or a failure box while copying, and its
/// counts then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Resumed {
    pub at: Instant,
    pub bytes: u64,
    pub items: u64,
}

#[derive(Debug, Default)]
pub struct Meter {
    /// Read by the job's calls; set only through [`Meter::cancel`] and [`Meter::cut`], which wake a
    /// parked job.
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
    resumed: Mutex<Option<Resumed>>,
    /// Bytes of small files written since their drive's last flush started ([`Meter::wrote_file`]).
    unflushed: AtomicU64,
    flushing: Mutex<Option<std::thread::JoinHandle<std::io::Result<()>>>>,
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
            bytes: self.bytes.load(Ordering::Relaxed),
            total_bytes: self.total_bytes.load(Ordering::Relaxed),
            items: self.items.load(Ordering::Relaxed),
            total_items: self.total_items.load(Ordering::Relaxed),
            current: self.current.lock().map(|s| s.clone()).unwrap_or_default(),
            resumed: *self.resumed.lock().unwrap_or_else(PoisonError::into_inner),
        }
    }

    /// Mark the job as copying from now on ([`Snapshot::resumed`]).
    fn resume(&self) {
        let at = Resumed {
            at: Instant::now(),
            bytes: self.bytes.load(Ordering::Relaxed),
            items: self.items.load(Ordering::Relaxed),
        };
        *self.resumed.lock().unwrap_or_else(PoisonError::into_inner) = Some(at);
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

    /// Stop the job at its next file. A paused job's pause ends with it, in one step, so the job
    /// never sees the pause gone before the cancel and goes on to another file.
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

    /// Whether the job's thread sleeps in a pause or a wait for a [`Decision`], no store having
    /// woken it since. Read before a [`Meter::snapshot`], true means that snapshot stands until
    /// the next pause, answer or cancel.
    pub fn parked(&self) -> bool {
        *self.parked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Hold the job's thread while `wait` is true, asleep until a store [`Meter::wake`]s it.
    fn park(&self, mut wait: impl FnMut() -> bool) {
        let mut parked = self.parked.lock().unwrap_or_else(PoisonError::into_inner);
        let mut waited = false;
        while wait() {
            *parked = true;
            waited = true;
            parked = (self.unpark.wait(parked)).unwrap_or_else(PoisonError::into_inner);
        }
        drop(parked);
        if waited && self.phase() == Phase::Copying {
            self.resume();
        }
    }

    /// Sleep while the job's thread is parked; true when it was.
    fn sleep_while_parked(&self) -> bool {
        let parked = self.parked.lock().unwrap_or_else(PoisonError::into_inner);
        let was = *parked;
        drop((self.unpark.wait_while(parked, |p| *p)).unwrap_or_else(PoisonError::into_inner));
        was
    }

    /// Run `store` and wake a parked job and [`watch`] to read it. The store runs under the lock
    /// the wait checks under, so the check sees all of it or none, and no store goes unseen.
    fn wake(&self, store: impl FnOnce()) {
        let mut parked = self.parked.lock().unwrap_or_else(PoisonError::into_inner);
        store();
        *parked = false;
        self.unpark.notify_all();
    }

    /// Count one more file or link removed.
    pub(crate) fn removed(&self) {
        self.items.fetch_add(1, Ordering::Relaxed);
    }

    /// One step of the job that no count shows, so [`watch`] sees it moving.
    pub(crate) fn stir(&self) {
        self.stir.fetch_add(1, Ordering::Relaxed);
    }

    /// Have a failed item wait for the host's [`Decision`] ([`Meter::decide`]) instead of
    /// ending the job.
    pub fn ask_on_failure(&self) {
        self.asks.store(true, Ordering::Relaxed);
    }

    /// Whether a failed item waits for the host's [`Decision`] ([`Meter::ask_on_failure`]).
    pub(crate) fn asks(&self) -> bool {
        self.asks.load(Ordering::Relaxed)
    }

    /// Whether an earlier Skip All covers the failure the job holds on: the host answers Skip
    /// without asking its user, and names the item at the end. A full or read-only drive and one
    /// that is gone ask again until Skip All is picked at that failure too.
    pub fn skips_all(&self) -> bool {
        self.skip_all.load(Ordering::Relaxed) & self.failing.load(Ordering::Relaxed) != 0
    }

    /// Whether Skip All covers a failure of `cause`.
    pub(crate) fn skips(&self, cause: Cause) -> bool {
        self.skip_all.load(Ordering::Relaxed) & cause as u8 != 0
    }

    /// Answer the failed item the job holds on.
    pub fn decide(&self, d: Decision) {
        self.wake(|| self.decision.store(d as u8, Ordering::Relaxed));
    }

    /// Whether a failed item waits for the host's [`Decision`].
    pub fn asking(&self) -> bool {
        self.decision.load(Ordering::Relaxed) == Decision::Pending as u8
    }

    /// Mark the item that just failed of `cause` as waiting for a [`Decision`], before the host
    /// hears of it.
    pub(crate) fn ask(&self, cause: Cause) {
        self.failing.store(cause as u8, Ordering::Relaxed);
        if self.asks.load(Ordering::Relaxed) {
            self.decide(Decision::Pending);
        }
    }

    /// The host's [`Decision`] on the item [`Meter::ask`] marked, held for like a pause:
    /// [`Decision::Abort`] when the job does not ask or is cancelled.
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
        if self.phase.swap(v, Ordering::Relaxed) != v && p == Phase::Copying {
            self.resume();
        }
    }

    pub(crate) fn add_totals(&self, t: Totals) {
        self.stir();
        self.total_bytes.fetch_add(t.bytes, Ordering::Relaxed);
        self.total_items.fetch_add(t.items, Ordering::Relaxed);
    }

    /// The counts once a put's item `done` has landed, whatever its copy counted on the way:
    /// the walk's totals stay the one measure of the bar.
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

    /// Count `n` more bytes written, then hold while paused. Fails with `Interrupted` once
    /// cancelled.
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
                sync_fs(&f)
            }));
        }
    }

    /// Wait for background flush `h` and keep its result ([`Meter::flushed`]).
    fn join(&self, h: std::thread::JoinHandle<std::io::Result<()>>) {
        if let Ok(r) = self.flush_wait(|| h.join()) {
            self.flushed(r);
        }
    }

    /// Keep `r`, a flush's result, when it is the job's first failed one ([`Meter::flush_error`]).
    pub(crate) fn flushed(&self, r: std::io::Result<()>) {
        if let Err(e) = r {
            let mut first = self
                .flush_error
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if first.is_none() {
                log::warn!("reprisefs: flushing a job's writes: {e}");
                *first = Some(e);
            }
        }
    }

    /// Wait for the background flush [`Meter::wrote_file`] started, and keep its result.
    pub(crate) fn join_flush(&self) {
        let h = (self.flushing.lock().unwrap_or_else(PoisonError::into_inner)).take();
        if let Some(h) = h {
            self.join(h);
        }
    }

    /// [`Meter::join_flush`], then take the first error any of the job's flushes met.
    pub(crate) fn flush_error(&self) -> Option<std::io::Error> {
        self.join_flush();
        (self
            .flush_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner))
        .take()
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

/// A wait on one flush gives up after this many deadlines (5 min at
/// [`crate::deadline::ACTION_DEADLINE`]). A job keeps only a few MB unflushed, but a drive's flush
/// also writes what other programs left dirty: a 10 MB/s stick flushes 3 GB in that time. A soft
/// NFS mount fails its call within it; a hard one, or a pulled stick, never answers.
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
            Clock::Held(at) => *at.lock().unwrap_or_else(PoisonError::into_inner),
        }
    }

    #[cfg(test)]
    pub(crate) fn held() -> Clock {
        Clock::Held(Arc::new(Mutex::new(Instant::now())))
    }

    #[cfg(test)]
    pub(crate) fn advance(&self, by: Duration) {
        if let Clock::Held(at) = self {
            *at.lock().unwrap_or_else(PoisonError::into_inner) += by;
        }
    }
}

/// Cancels the job and runs `give_up` (which reports it as not responding) once `meter` stands
/// still for `deadline` of `clock` outside a pause, or one flush lasts [`FLUSH_ALLOWANCE`]
/// deadlines. `ended` is set by whichever ends the job first, the job or the watch, so only one of
/// them reports its end. While the job's thread is parked the watch sleeps, and its deadline starts
/// at the wake.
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
    let spawned = std::thread::Builder::new()
        .name(format!("reprisefs-{job}-watch"))
        .spawn(move || {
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
    if let Err(e) = spawned {
        log::warn!("reprisefs: no watch on a {job}: {e}");
    }
}

/// The path a test holds [`watch`] at with `dead::hold("give up", ..)`: after it claimed the
/// job's end, before it cancels the job.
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
        Headway {
            stir,
            at,
            flush_from: None,
        }
    }

    /// Whether `stirring` ([`Meter::stirring`]) read at `now` has stood still for `deadline`, or
    /// one flush has lasted `flush_deadline`.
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
        Totals {
            bytes: self.bytes + o.bytes,
            items: self.items + o.items,
        }
    }
}

/// The bytes and files under `src` a copy writes: a link is one item of no bytes, a top-level one
/// read through with `follow`, as a program's launcher is copied, and what is neither file, folder
/// nor link is left out as the copy leaves it out. `None` once `m` is cancelled. A tree with no
/// folder on another device than its parent's is noted on `m` ([`Meter::walked_clear`]).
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
    let meta = if follow {
        std::fs::metadata(src)
    } else {
        std::fs::symlink_metadata(src)
    };
    let Ok(meta) = meta else {
        return Some(Totals::default());
    };
    if meta.is_file() {
        return Some(Totals {
            bytes: meta.len(),
            items: 1,
        });
    }
    if !meta.is_dir() {
        let link = meta.file_type().is_symlink();
        return Some(Totals {
            bytes: 0,
            items: u64::from(link),
        });
    }
    *mount |= parent_dev.is_some_and(|d| crate::ops::mount_root(meta.dev(), d));
    let mut sum = Totals::default();
    for entry in std::fs::read_dir(src).into_iter().flatten().flatten() {
        if m.cancelled() {
            return None;
        }
        m.stir();
        sum = sum + walk_in(&entry.path(), false, Some(meta.dev()), m, mount)?;
    }
    Some(sum)
}

// The copy routines under a put (a folder copy, a move to another drive through
// `trash::move_to_free`) find the meter here rather than through every caller's arguments.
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

/// The meter this thread's put counts into, if it runs under one.
pub(crate) fn current() -> Option<Arc<Meter>> {
    METER.with(|m| m.borrow().clone())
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

/// The host's answer about `from`, an entry of a folder copy that failed with `e`; `Err(e)` when
/// this thread asks no one, and the copy fails whole.
pub(crate) fn entry_failed(from: &Path, e: std::io::Error) -> std::io::Result<(Decision, Why)> {
    let shown = SHOWN.with_borrow(|s| {
        let (access, shown) = s.as_ref()?;
        Some(shown.join(from.strip_prefix(access).ok()?))
    });
    let from = shown.as_deref().unwrap_or(from);
    ASK_ENTRY.with(|a| match a.borrow().as_ref() {
        Some(ask) => Ok(ask(from, e)),
        None => Err(e),
    })
}

/// One step of an uncounted walk or remove under this thread's job, so [`watch`] sees it moving.
pub(crate) fn step() {
    METER.with(|m| {
        if let Some(m) = m.borrow().as_ref() {
            m.stir();
        }
    });
}

/// One [`step`] of a [`Look`], and whether it goes on: false once it was given up or dropped.
pub fn go_on() -> bool {
    step();
    !current().is_some_and(|m| m.cancelled())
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
/// and the one before it waited for.
pub(crate) struct Writeback {
    sent: u64,
}

impl Writeback {
    pub(crate) fn new() -> Writeback {
        Writeback { sent: 0 }
    }

    /// `file` holds `len` bytes so far.
    pub(crate) fn advance(&mut self, file: &std::fs::File, len: u64, meter: &Meter) {
        use std::os::fd::AsRawFd;
        while len >= self.sent + WINDOW {
            let fd = file.as_raw_fd();
            // SAFETY: `fd` is open for the duration of the calls; sync_file_range reads no memory.
            meter.flushed(os_result(unsafe {
                libc::sync_file_range(
                    fd,
                    self.sent as i64,
                    WINDOW as i64,
                    libc::SYNC_FILE_RANGE_WRITE,
                )
            }));
            if self.sent >= WINDOW {
                let r = meter.flush_wait(|| {
                    // SAFETY: as above.
                    os_result(unsafe {
                        libc::sync_file_range(
                            fd,
                            (self.sent - WINDOW) as i64,
                            WINDOW as i64,
                            libc::SYNC_FILE_RANGE_WAIT_BEFORE
                                | libc::SYNC_FILE_RANGE_WRITE
                                | libc::SYNC_FILE_RANGE_WAIT_AFTER,
                        )
                    })
                });
                meter.flushed(r);
            }
            self.sent += WINDOW;
        }
    }

    /// Whether any window was sent: the file was large enough to be flushed as it went.
    pub(crate) fn used(&self) -> bool {
        self.sent > 0
    }
}

/// Tests: how [`sync_fs`] misbehaves on a thread ([`FLUSH_FAULT`]).
#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) enum FlushFault {
    /// Fails with EIO, as on a drive that cannot write.
    Eio,
    /// Waits at this barrier before flushing, as on a drive that stops answering.
    Hang(&'static std::sync::Barrier),
}

#[cfg(test)]
thread_local! {
    pub(crate) static FLUSH_FAULT: std::cell::Cell<Option<FlushFault>> =
        const { std::cell::Cell::new(None) };
}

/// Flush the file system holding `file` (`syncfs`). It fails with a write error the file system
/// met since `file` was opened, whoever wrote.
pub(crate) fn sync_fs(file: &std::fs::File) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    #[cfg(test)]
    match FLUSH_FAULT.get() {
        Some(FlushFault::Eio) => return Err(std::io::Error::from_raw_os_error(libc::EIO)),
        Some(FlushFault::Hang(b)) => {
            b.wait();
        }
        None => {}
    }
    // SAFETY: the fd is open for the call.
    os_result(unsafe { libc::syncfs(file.as_raw_fd()) })
}

/// A libc call's return value as a result, its error read from `errno`.
fn os_result(r: libc::c_int) -> std::io::Result<()> {
    match r {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        for errno in [
            libc::ENOSPC,
            libc::EDQUOT,
            libc::EROFS,
            libc::EIO,
            libc::ENODEV,
        ] {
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
        assert_eq!(
            got,
            Totals {
                bytes: 1000,
                items: 3
            }
        );
        let cancelled = Meter::default();
        cancelled.cancel();
        assert_eq!(walk(&d, true, &cancelled), None);
    }

    #[test]
    fn small_files_start_a_flush_only_on_a_drive() {
        let t = tempfile::tempdir().unwrap();
        let file = std::fs::File::create(t.path().join("f")).unwrap();
        let flushes = |drive: bool| {
            let m = Meter::default();
            m.wrote_file_on(&file, KICK_EVERY - 1, false, |_| drive);
            assert!(
                m.flushing.lock().unwrap().is_none(),
                "under {KICK_EVERY} bytes"
            );
            m.wrote_file_on(&file, 1, false, |_| drive);
            let started = m.flushing.lock().unwrap().take().map(|h| h.join().unwrap());
            assert_eq!(m.unflushed.load(Ordering::Relaxed), 0);
            assert_eq!(m.items.load(Ordering::Relaxed), 2);
            started.is_some()
        };
        assert!(flushes(true));
        assert!(
            !flushes(false),
            "an internal disk is left to the kernel's writeback"
        );
    }

    #[test]
    fn a_failed_background_flush_is_kept_for_the_jobs_end() {
        FLUSH_FAULT.set(Some(FlushFault::Eio));
        let t = tempfile::tempdir().unwrap();
        let file = std::fs::File::create(t.path().join("f")).unwrap();
        let m = Meter::default();
        m.wrote_file_on(&file, KICK_EVERY, false, |_| true);
        let got = m.flush_error().and_then(|e| e.raw_os_error());
        assert_eq!(got, Some(libc::EIO), "the background flush's EIO");
    }

    #[test]
    fn an_asked_question_dropped_unanswered_aborts_and_an_answer_stands() {
        let m = Arc::new(Meter::default());
        m.ask_on_failure();
        m.ask(Cause::Item);
        drop(Asked::new(m.clone()));
        assert_eq!(m.decision(), Decision::Abort);
        m.ask(Cause::Item);
        Asked::new(m.clone()).answer(Decision::Skip);
        assert_eq!(m.decision(), Decision::Skip);
    }

    #[test]
    fn a_snapshot_says_when_a_failed_item_waits_for_its_answer() {
        let m = Arc::new(Meter::default());
        m.ask_on_failure();
        assert!(!m.snapshot().asking);
        m.ask(Cause::Item);
        assert!(m.snapshot().asking, "the failed item waits");
        Asked::new(m.clone()).answer(Decision::Skip);
        assert!(!m.snapshot().asking, "the answer lets the job go on");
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
        assert!(!t.is_finished(), "a paused write waits");
        m.set_paused(false);
        assert!(t.join().unwrap().is_ok());
        assert_eq!(m.snapshot().bytes, 10);

        m.set_paused(true);
        let held = m.clone();
        let t = std::thread::spawn(move || held.wrote(1));
        m.cancel();
        assert!(!m.snapshot().paused, "a cancel ends the pause");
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

    /// The context switches the thread of `task` has made.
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
        let soon = Duration::from_secs(2);
        let m = Arc::new(Meter::default());
        m.set_paused(true);
        let (task, done) = held(&m, |m| m.hold().is_ok());
        let n = switches_while_held(&task);
        assert!(
            n <= 1,
            "a paused job's thread sleeps, not {n} switches in 500 ms"
        );
        assert!(m.parked(), "a paused job says it is parked");
        m.set_paused(false);
        assert_eq!(done.recv_timeout(soon), Ok(true), "Resume lets it go");
        assert!(!m.parked());

        m.ask_on_failure();
        m.ask(Cause::Item);
        let (task, done) = held(&m, Meter::decision);
        let n = switches_while_held(&task);
        assert!(
            n <= 1,
            "a job waiting on its answer sleeps, not {n} switches in 500 ms"
        );
        assert!(m.parked(), "a job waiting on its answer says it is parked");
        m.decide(Decision::Skip);
        assert_eq!(
            done.recv_timeout(soon),
            Ok(Decision::Skip),
            "the answer lets it go"
        );
    }

    /// Spins until the job on `m` parks.
    fn parks(m: &Meter) {
        while !m.parked() {
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_job_marks_where_it_began_copying_and_where_an_answer_let_it_go_on() {
        let m = Arc::new(Meter::default());
        m.set_phase(Phase::Copying);
        let began = m.snapshot().resumed.expect("copying began");
        assert_eq!((began.bytes, began.items), (0, 0));
        m.wrote(5).expect("not cancelled");
        m.set_phase(Phase::Copying);
        assert_eq!(m.snapshot().resumed, Some(began), "still the same run");
        m.ask_on_failure();
        m.ask(Cause::Item);
        let (_, done) = held(&m, Meter::decision);
        parks(&m);
        m.decide(Decision::Skip);
        assert_eq!(
            done.recv_timeout(Duration::from_secs(2)),
            Ok(Decision::Skip)
        );
        let went_on = m.snapshot().resumed.expect("a mark");
        assert!(went_on.at > began.at, "marked again at the answer");
        assert_eq!(went_on.bytes, 5);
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
        assert!(!m.parked(), "Skip wakes the job and it goes on");
        assert_eq!(
            done.recv_timeout(Duration::from_secs(2)),
            Ok(Decision::Skip)
        );

        let (_, done) = held(&m, |m| m.hold().is_ok());
        parks(&m);
        m.set_paused(false);
        assert!(!m.parked(), "Resume wakes the job and it goes on");
        assert_eq!(done.recv_timeout(Duration::from_secs(2)), Ok(true));
    }

    #[test]
    fn a_wait_on_an_answer_ends_at_once_on_the_answer_a_dropped_question_or_a_cancel() {
        let answered = |m: &Arc<Meter>| Asked::new(m.clone()).answer(Decision::Retry);
        assert_eq!(wait_ended_by(answered), Ok(Decision::Retry));
        assert_eq!(
            wait_ended_by(|m| drop(Asked::new(m.clone()))),
            Ok(Decision::Abort)
        );
        assert_eq!(wait_ended_by(|m| m.cancel()), Ok(Decision::Abort));
    }

    /// What a job held on its answer picks once `end` runs, if it does within 2 s.
    fn wait_ended_by(end: impl FnOnce(&Arc<Meter>)) -> Result<Decision, RecvTimeoutError> {
        let m = Arc::new(Meter::default());
        m.ask_on_failure();
        m.ask(Cause::Item);
        let (_, done) = held(&m, Meter::decision);
        std::thread::sleep(Duration::from_millis(100));
        end(&m);
        done.recv_timeout(Duration::from_secs(2))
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
            woken.recv_timeout(Duration::from_secs(30)).unwrap();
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
        assert!(
            !stalls(|n| (u64::from(n * 25 / 40), Rest::No)),
            "400 ms of steps 40 ms apart"
        );
        assert!(!stalls(|_| (0, Rest::Flushing)), "a 400 ms flush");
        assert!(!stalls(|_| (0, Rest::Paused)), "a 400 ms pause");
        assert!(stalls(|_| (0, Rest::No)), "400 ms without a step gives up");
    }

    #[test]
    fn a_flush_past_its_own_bound_gives_up_and_a_pause_never_does() {
        assert!(
            stalls_by(300, |_| (0, Rest::Flushing)),
            "a 400 ms flush with a 300 ms bound"
        );
        assert!(
            !stalls_by(300, |n| (u64::from(n / 8), Rest::Flushing)),
            "two 200 ms flushes, each under the bound"
        );
        assert!(
            !stalls_by(300, |n| (
                0,
                if n % 4 == 0 {
                    Rest::Paused
                } else {
                    Rest::Flushing
                }
            )),
            "a flush paused every 100 ms starts its bound again"
        );
        assert!(
            stalls_by(300, |n| (
                0,
                if n <= 10 { Rest::Flushing } else { Rest::No }
            )),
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
    fn a_watch_gives_up_on_a_meter_that_stands_still() {
        let m = Arc::new(Meter::default());
        let ended = Arc::new(AtomicBool::new(false));
        let (gave_up, given) = std::sync::mpsc::channel();
        watch(
            &m,
            &ended,
            Duration::from_millis(20),
            Clock::Real,
            "test",
            move |_| gave_up.send(()).expect("the test waits"),
        );
        assert_eq!(given.recv_timeout(Duration::from_secs(30)), Ok(()));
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
        watch(
            m,
            &ended,
            Duration::from_millis(200),
            clock,
            job,
            move |_| {
                let _ = gave_up.send(Instant::now());
            },
        );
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
        let soon = Duration::from_secs(2);
        let m = Arc::new(Meter::default());
        m.set_paused(true);
        let (watch_task, ended, _given) = watched(&m, "held", Clock::held());
        let (_, done) = held(&m, |m| m.hold().is_ok());
        let n = switches_while_held(&watch_task);
        assert!(
            n <= 1,
            "a paused job's watch sleeps, not {n} switches in 500 ms"
        );
        m.set_paused(false);
        assert_eq!(done.recv_timeout(soon), Ok(true), "Resume lets it go");

        m.ask_on_failure();
        m.ask(Cause::Item);
        let (_, done) = held(&m, Meter::decision);
        let n = switches_while_held(&watch_task);
        assert!(
            n <= 1,
            "the watch of a job waiting on its answer sleeps, not {n} switches in 500 ms"
        );
        m.cancel();
        assert_eq!(done.recv_timeout(soon), Ok(Decision::Abort));
        ended.store(true, Ordering::Release);
        let start = Instant::now();
        while watch_task.exists() && start.elapsed() < soon {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!watch_task.exists(), "the watch ends with its job");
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
        assert_eq!(done.recv_timeout(Duration::from_secs(2)), Ok(true));
        let gave_up = given
            .recv_timeout(Duration::from_secs(5))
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
            std::fs::write(
                d.join(if i % 2 == 0 { "sub" } else { "." })
                    .join(format!("f{i}")),
                "x",
            )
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
