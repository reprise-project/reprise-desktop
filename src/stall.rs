//! Logs a main-loop turn that runs past 2 s, with the main thread's backtrace and kernel state. It
//! only writes to the journal.

use smithay::reexports::calloop::{
    self, EventIterator, EventSource, LoopHandle, Poll, PostAction, Readiness, Token, TokenFactory,
};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::thread::Thread;
use std::time::Duration;

/// Before a turn's first report.
pub const FIRST: Duration = Duration::from_secs(2);
/// A turn still running this long gets a second.
pub const SECOND: Duration = Duration::from_secs(10);
/// Between the later ones.
pub const REPEAT: Duration = Duration::from_secs(30);
/// Tests wait out multiples of it.
const POLL: Duration = Duration::from_millis(if cfg!(test) { 100 } else { 500 });

/// CLOCK_MONOTONIC in ns: it stands still in suspend, so a turn that spans one counts only its
/// waking time.
fn now() -> u64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `t` is writable.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

/// By the loop and the watcher.
#[derive(Default)]
struct Shared {
    /// `(start << 1) | 1` in a turn, `end << 1` between turns, so a loop blocked in epoll reads as
    /// idle however long it waits.
    turn: AtomicU64,
    /// The watcher waits for the next turn to begin.
    parked: AtomicBool,
    gone: AtomicBool,
    watcher: OnceLock<Thread>,
}

impl Shared {
    fn begin(&self) {
        self.turn.store((now() << 1) | 1, Ordering::SeqCst);
        self.wake();
    }

    fn end(&self) {
        self.turn.store(now() << 1, Ordering::Relaxed);
    }

    /// One atomic swap per turn; a syscall only on the first turn after an idle spell.
    fn wake(&self) {
        if self.parked.swap(false, Ordering::SeqCst)
            && let Some(t) = self.watcher.get()
        {
            t.unpark();
        }
    }

    /// Either side stores its flag before reading the other's, so a turn that begins meanwhile
    /// finds `parked` set and unparks.
    fn park_after(&self, turn: u64) {
        self.parked.store(true, Ordering::SeqCst);
        if self.turn.load(Ordering::SeqCst) == turn && !self.gone.load(Ordering::SeqCst) {
            std::thread::park();
        }
    }
}

/// The loop's side: a source with no fd that marks each turn's start and end in [`Shared::turn`].
pub struct Beacon(Arc<Shared>);

impl Drop for Beacon {
    fn drop(&mut self) {
        self.0.gone.store(true, Ordering::SeqCst);
        self.0.wake();
    }
}

impl EventSource for Beacon {
    type Event = ();
    type Metadata = ();
    type Ret = ();
    type Error = std::io::Error;

    const NEEDS_EXTRA_LIFECYCLE_EVENTS: bool = true;

    fn process_events<F>(&mut self, _: Readiness, _: Token, _: F) -> std::io::Result<PostAction>
    where
        F: FnMut((), &mut ()),
    {
        Ok(PostAction::Continue)
    }

    fn register(&mut self, _: &mut Poll, _: &mut TokenFactory) -> calloop::Result<()> {
        Ok(())
    }

    fn reregister(&mut self, _: &mut Poll, _: &mut TokenFactory) -> calloop::Result<()> {
        Ok(())
    }

    fn unregister(&mut self, _: &mut Poll) -> calloop::Result<()> {
        Ok(())
    }

    fn before_sleep(&mut self) -> calloop::Result<Option<(Readiness, Token)>> {
        self.0.end();
        Ok(None)
    }

    fn before_handle_events(&mut self, _: EventIterator<'_>) {
        self.0.begin();
    }
}

/// Watches the calling thread, which must run the loop; the watcher ends with the loop.
pub fn start<D>(handle: &LoopHandle<'static, D>) {
    let beacon = Arc::new(Shared::default());
    if let Err(e) = handle.insert_source(Beacon(beacon.clone()), |_, _, _| {}) {
        return log::warn!("stall watch: {}", e.error);
    }
    let target = Target::this_thread();
    if let Err(e) = capture::install() {
        log::warn!("stall watch: no backtraces: {e}");
    }
    let weak = Arc::downgrade(&beacon);
    let spawned = std::thread::Builder::new()
        .name("stall-watch".into())
        .spawn(move || watch(weak, target, |level, line| log::log!(level, "{line}")));
    if let Err(e) = spawned {
        log::warn!("stall watch: {e}");
    }
}

#[derive(Clone, Copy)]
struct Target {
    pthread: libc::pthread_t,
    tid: libc::pid_t,
}

impl Target {
    fn this_thread() -> Target {
        // SAFETY: both only read the calling thread's ids.
        unsafe {
            Target {
                pthread: libc::pthread_self(),
                tid: libc::gettid(),
            }
        }
    }
}

/// Runs until the beacon is gone; parked while the loop sleeps.
fn watch(beacon: Weak<Shared>, target: Target, mut log: impl FnMut(log::Level, String)) {
    let Some(b) = beacon.upgrade() else { return };
    let _ = b.watcher.set(std::thread::current());
    drop(b);
    let mut w = Watch::default();
    loop {
        std::thread::sleep(POLL);
        let Some(b) = beacon.upgrade() else { return };
        let turn = b.turn.load(Ordering::SeqCst);
        let step = w.step(turn, now());
        drop(b);
        match step {
            Some(Step::Stuck(d)) => log(log::Level::Warn, report(d, target)),
            Some(Step::Ended(d)) => log(
                log::Level::Info,
                format!("main loop stalled for {:.1} s", d.as_secs_f64()),
            ),
            None => {}
        }
        if turn & 1 == 0
            && let Some(b) = beacon.upgrade()
        {
            b.park_after(turn);
        }
    }
}

#[derive(Debug, PartialEq)]
enum Step {
    /// Has run this long, and a report is due.
    Stuck(Duration),
    /// A reported turn, after this long.
    Ended(Duration),
}

/// One stalled turn at a time.
#[derive(Default)]
struct Watch {
    /// The turn's start and its reports so far.
    stall: Option<(u64, u32)>,
}

/// For report `n` (from 0) of a turn.
fn due(n: u32) -> Duration {
    match n {
        0 => FIRST,
        n => SECOND + REPEAT * (n - 1),
    }
}

impl Watch {
    fn step(&mut self, beacon: u64, now: u64) -> Option<Step> {
        let (t, busy) = (beacon >> 1, beacon & 1 == 1);
        if let Some((since, _)) = self.stall
            && !(busy && t == since)
        {
            self.stall = None;
            // Idle: the loop went back to sleep at `t`; busy: a later turn began then.
            return Some(Step::Ended(Duration::from_nanos(t.saturating_sub(since))));
        }
        if !busy {
            return None;
        }
        let ran = Duration::from_nanos(now.saturating_sub(t));
        let n = self.stall.map_or(0, |(_, n)| n);
        (ran >= due(n)).then(|| {
            self.stall = Some((t, n + 1));
            Step::Stuck(ran)
        })
    }
}

fn report(ran: Duration, target: Target) -> String {
    let task = format!("/proc/self/task/{}", target.tid);
    let read = |f: &str| std::fs::read_to_string(format!("{task}/{f}")).unwrap_or_default();
    let state = read("stat")
        .rsplit_once(')')
        .and_then(|(_, rest)| rest.split_whitespace().next().map(str::to_owned))
        .unwrap_or_else(|| "?".into());
    let mut out = format!(
        "main loop stuck in one turn for {:.1} s: thread state {state}, {}, wchan {}",
        ran.as_secs_f64(),
        syscall(read("syscall").trim()),
        match read("wchan").trim() {
            "" | "0" => "-".to_owned(),
            w => w.to_owned(),
        }
    );
    // It would take the signal only once it wakes.
    let frames = if state == "D" {
        Err("the thread is in uninterruptible sleep".into())
    } else {
        capture::take(target)
    };
    match frames {
        Ok(ips) => {
            out.push_str("\nbacktrace:");
            describe(&ips, &mut out);
        }
        Err(e) => {
            let _ = write!(out, "\nno backtrace: {e}");
        }
    }
    out
}

/// `line` is `/proc/<tid>/syscall`: "running", or the number and its arguments.
fn syscall(line: &str) -> String {
    let mut f = line.split_whitespace();
    let Some(nr) = f.next() else {
        return "syscall ?".into();
    };
    let Ok(n) = nr.parse::<i64>() else {
        return format!("syscall {nr}");
    };
    let args: Vec<&str> = f.take(3).collect();
    format!("syscall {}({})", syscall_name(n), args.join(", "))
}

#[cfg(target_arch = "x86_64")]
fn syscall_name(n: i64) -> String {
    let name = match n {
        0 => "read",
        1 => "write",
        7 => "poll",
        16 => "ioctl",
        23 => "select",
        35 => "nanosleep",
        202 => "futex",
        230 => "clock_nanosleep",
        232 => "epoll_wait",
        257 => "openat",
        262 => "newfstatat",
        271 => "ppoll",
        281 => "epoll_pwait",
        _ => return n.to_string(),
    };
    name.into()
}

#[cfg(not(target_arch = "x86_64"))]
fn syscall_name(n: i64) -> String {
    n.to_string()
}

/// One line per frame and inlined call; a frame without a symbol gives its object and offset for
/// `addr2line`.
fn describe(ips: &[usize], out: &mut String) {
    for (i, &ip) in ips.iter().take_while(|&&ip| ip != 0).enumerate() {
        // `resolve` looks up `ip - 1`, the call; the first frame is the interrupted instruction.
        let at = if i == 0 { ip + 1 } else { ip };
        let mut named = false;
        backtrace::resolve(at as *mut _, |s| {
            named = true;
            let name = s.name().map_or("<unknown>".into(), |n| format!("{n:#}"));
            let _ = write!(out, "\n  {i:>3}: {name}");
            if let (Some(file), Some(line)) = (s.filename(), s.lineno()) {
                let _ = write!(out, "\n        at {}:{line}", file.display());
            }
        });
        if !named {
            let _ = write!(out, "\n  {i:>3}: {}", object_offset(ip));
        }
    }
}

/// Bare when no loaded object holds `ip`.
fn object_offset(ip: usize) -> String {
    // SAFETY: dladdr only fills `info`; on success dli_fname is null or the path of an object that
    // stays loaded.
    let object = unsafe {
        let mut info: libc::Dl_info = std::mem::zeroed();
        (libc::dladdr(ip as *const _, &mut info) != 0 && !info.dli_fname.is_null()).then(|| {
            let name = std::ffi::CStr::from_ptr(info.dli_fname).to_string_lossy();
            (name.into_owned(), info.dli_fbase as usize)
        })
    };
    match object {
        Some((name, base)) => format!("{name}+{:#x}", ip - base),
        None => format!("{ip:#x}"),
    }
}

/// The main thread's stack: its signal handler stores raw return addresses in static slots, and the
/// watcher names them.
mod capture {
    use super::Target;
    use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    const MAX: usize = 64;
    static FRAMES: [AtomicUsize; MAX] = [const { AtomicUsize::new(0) }; MAX];
    static DEPTH: AtomicUsize = AtomicUsize::new(0);
    static PC: AtomicUsize = AtomicUsize::new(0);
    /// IDLE -> ASKED (watcher) -> TAKING -> TAKEN (handler) -> IDLE (watcher). The handler runs
    /// only from ASKED, so a late signal does nothing.
    static PHASE: AtomicU8 = AtomicU8::new(IDLE);
    const IDLE: u8 = 0;
    const ASKED: u8 = 1;
    const TAKING: u8 = 2;
    const TAKEN: u8 = 3;

    /// For the handler.
    const WAIT: Duration = Duration::from_secs(1);

    fn signal() -> libc::c_int {
        libc::SIGRTMIN() + 5
    }

    /// Fails when something else owns the signal; one a restart's exec left ignored is free.
    pub fn install() -> Result<(), String> {
        let sig = signal();
        // SAFETY: sigaction touches only the structs passed; `on_signal` is async-signal-safe.
        unsafe {
            let mut old: libc::sigaction = std::mem::zeroed();
            if libc::sigaction(sig, std::ptr::null(), &mut old) != 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            if ![libc::SIG_DFL, libc::SIG_IGN].contains(&old.sa_sigaction) {
                return Err(format!("signal {sig} is taken"));
            }
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = on_signal as *const () as libc::sighandler_t;
            sa.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
            libc::sigemptyset(&mut sa.sa_mask);
            if libc::sigaction(sig, &sa, std::ptr::null_mut()) != 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
        }
        Ok(())
    }

    /// Drops a pending signal too: an exec keeps those but resets handlers, and a real-time
    /// signal's default action ends the process.
    pub fn before_exec() {
        // SAFETY: takes no pointers; this process owns the signal.
        unsafe { libc::signal(signal(), libc::SIG_IGN) };
    }

    /// Return addresses from the interrupted instruction outwards.
    pub fn take(target: Target) -> Result<Vec<usize>, String> {
        match PHASE.load(Ordering::Acquire) {
            ASKED | TAKING => return Err("an earlier backtrace never finished".into()),
            _ => PHASE.store(ASKED, Ordering::Release),
        }
        // SAFETY: the main thread outlives the watcher.
        let e = unsafe { libc::pthread_kill(target.pthread, signal()) };
        if e != 0 {
            PHASE.store(IDLE, Ordering::Release);
            return Err(std::io::Error::from_raw_os_error(e).to_string());
        }
        let asked = Instant::now();
        while PHASE.load(Ordering::Acquire) != TAKEN {
            if asked.elapsed() > WAIT {
                return match PHASE.compare_exchange(
                    ASKED,
                    IDLE,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                ) {
                    Ok(_) => Err("the thread did not take the signal".into()),
                    Err(_) => Err("the stack walk did not finish".into()),
                };
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let n = DEPTH.load(Ordering::Relaxed);
        let ips: Vec<usize> = FRAMES[..n]
            .iter()
            .map(|f| f.load(Ordering::Relaxed))
            .collect();
        let pc = PC.load(Ordering::Relaxed);
        PHASE.store(IDLE, Ordering::Release);
        // Drop this handler's own frames.
        let skip = ips.iter().position(|&ip| ip == pc).unwrap_or(0);
        Ok(ips[skip..].to_vec())
    }

    #[cfg(target_arch = "x86_64")]
    fn interrupted_pc(ctx: *mut libc::c_void) -> usize {
        // SAFETY: with SA_SIGINFO the kernel passes a ucontext_t.
        unsafe {
            (*(ctx as *const libc::ucontext_t)).uc_mcontext.gregs[libc::REG_RIP as usize] as usize
        }
    }

    #[cfg(target_arch = "aarch64")]
    fn interrupted_pc(ctx: *mut libc::c_void) -> usize {
        // SAFETY: with SA_SIGINFO the kernel passes a ucontext_t.
        unsafe { (*(ctx as *const libc::ucontext_t)).uc_mcontext.pc as usize }
    }

    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    fn interrupted_pc(_: *mut libc::c_void) -> usize {
        0
    }

    /// Stores only atomics. The unwinder takes no lock or allocation with libgcc 12 and glibc 2.35
    /// or later (`_dl_find_object`).
    extern "C" fn on_signal(_: libc::c_int, _: *mut libc::siginfo_t, ctx: *mut libc::c_void) {
        if PHASE
            .compare_exchange(ASKED, TAKING, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return;
        }
        // SAFETY: errno is this thread's; it is put back before returning.
        let errno = unsafe { *libc::__errno_location() };
        PC.store(interrupted_pc(ctx), Ordering::Relaxed);
        let mut n = 0;
        // SAFETY: the closure touches only atomics. This thread is in no other walk: the handler
        // runs once per ASKED, and the loop never uses `backtrace`.
        unsafe {
            backtrace::trace_unsynchronized(|f| {
                FRAMES[n].store(f.ip() as usize, Ordering::Relaxed);
                n += 1;
                n < MAX
            })
        };
        DEPTH.store(n, Ordering::Relaxed);
        PHASE.store(TAKEN, Ordering::Release);
        // SAFETY: as above.
        unsafe { *libc::__errno_location() = errno };
    }
}

pub use capture::before_exec;

/// To try the report: `REPRISE_STALL_ON_RELOAD=<ms>` holds the loop at each write in the config
/// directory.
pub fn reload_hook() {
    use std::sync::OnceLock;
    static MS: OnceLock<Option<u64>> = OnceLock::new();
    let ms = *MS.get_or_init(|| {
        std::env::var("REPRISE_STALL_ON_RELOAD")
            .ok()
            .and_then(|v| v.parse().ok())
    });
    if let Some(ms) = ms {
        log::warn!("REPRISE_STALL_ON_RELOAD: holding the main loop {ms} ms");
        std::thread::sleep(Duration::from_millis(ms));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::reexports::calloop::EventLoop;
    use smithay::reexports::calloop::ping::make_ping;
    use std::sync::mpsc;

    const S: u64 = 1_000_000_000;

    fn busy(start: u64) -> u64 {
        (start << 1) | 1
    }

    fn idle(end: u64) -> u64 {
        end << 1
    }

    #[test]
    fn a_turn_is_reported_at_2_and_10_s_then_every_30_s() {
        let mut w = Watch::default();
        let start = 100 * S;
        let mut reported = vec![];
        for tenth in 0..=1000 {
            let now = start + tenth * S / 10;
            if let Some(Step::Stuck(d)) = w.step(busy(start), now) {
                reported.push(d.as_secs());
            }
        }
        assert_eq!(reported, [2, 10, 40, 70, 100]);
    }

    #[test]
    fn a_reported_turn_logs_its_length_once_when_it_ends() {
        let mut w = Watch::default();
        assert_eq!(
            w.step(busy(10 * S), 12 * S),
            Some(Step::Stuck(Duration::from_secs(2)))
        );
        assert_eq!(w.step(busy(10 * S), 12 * S + S / 2), None);
        let end = 13 * S + S / 2;
        assert_eq!(
            w.step(idle(end), 14 * S),
            Some(Step::Ended(Duration::from_millis(3500)))
        );
        assert_eq!(w.step(idle(end), 15 * S), None);
        assert_eq!(
            w.step(busy(20 * S), 22 * S),
            Some(Step::Stuck(Duration::from_secs(2))),
            "the next stalled turn starts over at 2 s"
        );
    }

    #[test]
    fn short_turns_and_an_idle_loop_never_report() {
        let mut w = Watch::default();
        for i in 0..1000u64 {
            let t = i * S;
            assert_eq!(w.step(busy(t), t + S * 19 / 10), None);
            assert_eq!(
                w.step(idle(t + S / 10), t + 3600 * S),
                None,
                "idle for an hour"
            );
        }
        assert_eq!(w.step(0, 3600 * S), None, "the loop never turned");
    }

    #[test]
    fn the_beacon_is_busy_only_between_a_poll_returning_and_the_next_sleep() {
        let mut lp: EventLoop<'static, Option<u64>> = EventLoop::try_new().unwrap();
        let beacon = Arc::new(Shared::default());
        lp.handle()
            .insert_source(Beacon(beacon.clone()), |_, _, _| {})
            .unwrap();
        let seen = beacon.clone();
        let (wake, woken) = make_ping().unwrap();
        lp.handle()
            .insert_source(woken, move |_, _, d| {
                *d = Some(seen.turn.load(Ordering::Relaxed));
            })
            .unwrap();
        let reader = beacon.clone();
        let sleeping = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            let turn = reader.turn.load(Ordering::Relaxed);
            wake.ping();
            turn
        });
        let mut in_turn = None;
        lp.dispatch(None, &mut in_turn).unwrap();
        assert_eq!(
            sleeping.join().unwrap() & 1,
            0,
            "idle while blocked in the poll"
        );
        assert_eq!(in_turn.unwrap() & 1, 1, "busy in a callback");
        assert_eq!(
            beacon.turn.load(Ordering::Relaxed) & 1,
            1,
            "busy until the next sleep"
        );
    }

    #[inline(never)]
    fn hold_the_loop_in_a_test(until: &mpsc::Receiver<()>) {
        let _ = until.recv();
    }

    fn secs(line: &str, prefix: &str) -> f64 {
        let rest = line
            .strip_prefix(prefix)
            .unwrap_or_else(|| panic!("{line}"));
        let n = rest.split_once(' ').map_or(rest, |(n, _)| n);
        n.parse().unwrap_or_else(|_| panic!("{line}"))
    }

    /// Holds the loop until the report arrives, as a busy host only delays it.
    #[test]
    fn a_turn_blocked_past_2_s_is_reported_with_its_stack_and_its_end() {
        capture::before_exec();
        capture::install().expect("installs over the ignored signal a restart's exec keeps");
        let (tx, rx) = mpsc::channel();
        let (release, held) = mpsc::channel::<()>();
        let (done, finished) = mpsc::channel::<()>();
        let main = std::thread::spawn(move || {
            let beacon = Beacon(Arc::new(Shared::default()));
            let weak = Arc::downgrade(&beacon.0);
            let target = Target::this_thread();
            let watcher = std::thread::spawn(move || {
                watch(weak, target, |level, line| {
                    let _ = tx.send((level, line));
                })
            });
            parked(&beacon.0, true);
            beacon.0.begin();
            hold_the_loop_in_a_test(&held);
            beacon.0.end();
            let _ = finished.recv();
            drop(beacon);
            watcher.join().unwrap();
        });
        let stuck = rx.recv_timeout(Duration::from_secs(60));
        drop(release);
        let ended = rx.recv_timeout(Duration::from_secs(60));
        drop(done);
        main.join().unwrap();
        let after: Vec<_> = rx.iter().collect();
        assert!(
            after.is_empty(),
            "nothing after the end: {stuck:?} {ended:?} {after:?}"
        );
        let (level, stuck) = stuck.expect("a report while the loop is held");
        assert_eq!(level, log::Level::Warn);
        let ran = secs(&stuck, "main loop stuck in one turn for ");
        assert!(
            ran >= FIRST.as_secs_f64() && ran < SECOND.as_secs_f64(),
            "the first report comes between 2 and 10 s: {stuck}"
        );
        assert!(stuck.contains("thread state S"), "{stuck}");
        assert!(stuck.contains("futex("), "{stuck}");
        assert!(stuck.contains("hold_the_loop_in_a_test"), "{stuck}");
        assert!(
            !stuck.contains("on_signal"),
            "the handler's frames are dropped: {stuck}"
        );
        let (level, ended) = ended.expect("a line once the turn ends");
        assert_eq!(level, log::Level::Info);
        let stalled = secs(&ended, "main loop stalled for ");
        assert!(stalled >= ran, "the turn outlasts its report: {ended}");
    }

    /// Waits for the watcher to be parked (`true`) or woken.
    fn parked(b: &Shared, want: bool) {
        let until = std::time::Instant::now() + Duration::from_secs(10);
        while b.parked.load(Ordering::SeqCst) != want {
            assert!(
                std::time::Instant::now() < until,
                "parked {want} within 10 s"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn asleep(tid: libc::pid_t) {
        let until = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let stat = std::fs::read_to_string(format!("/proc/self/task/{tid}/stat")).unwrap();
            if crate::harness::proc_state(&stat) == Some('S') {
                return;
            }
            assert!(std::time::Instant::now() < until, "asleep within 10 s");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn switches(tid: libc::pid_t) -> u64 {
        let status = std::fs::read_to_string(format!("/proc/self/task/{tid}/status")).unwrap();
        let line = status
            .lines()
            .find_map(|l| l.strip_prefix("voluntary_ctxt_switches:"));
        line.unwrap().trim().parse().unwrap()
    }

    #[test]
    fn the_watcher_sleeps_while_the_loop_is_idle_and_ends_with_the_beacon() {
        let beacon = Beacon(Arc::new(Shared::default()));
        let weak = Arc::downgrade(&beacon.0);
        let target = Target::this_thread();
        let (tid_tx, tid) = mpsc::channel();
        let watcher = std::thread::spawn(move || {
            // SAFETY: gettid only reads the calling thread's id.
            let _ = tid_tx.send(unsafe { libc::gettid() });
            watch(weak, target, |_, line| panic!("no report: {line}"));
        });
        let tid = tid.recv().unwrap();
        for _ in 0..2 {
            parked(&beacon.0, true);
            asleep(tid);
            let before = switches(tid);
            std::thread::sleep(POLL * 3);
            assert_eq!(switches(tid), before, "no wakeup in {:?}", POLL * 3);
            beacon.0.begin();
            parked(&beacon.0, false);
            std::thread::sleep(POLL / 2);
            beacon.0.end();
        }
        drop(beacon);
        watcher.join().unwrap();
    }

    #[test]
    fn syscall_lines_name_the_call_and_its_first_arguments() {
        assert_eq!(syscall("running"), "syscall running");
        assert_eq!(
            syscall("16 0x15 0xc03864bc 0x7ffd1 0x0 0x0 0x0 0x7ffd0 0x7f12"),
            "syscall ioctl(0x15, 0xc03864bc, 0x7ffd1)"
        );
        assert_eq!(syscall(""), "syscall ?");
    }
}
