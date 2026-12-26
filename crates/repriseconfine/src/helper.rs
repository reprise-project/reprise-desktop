//! The parent's side of a confined helper program: found beside the running program or in /usr/bin,
//! started with an empty environment, fed its input on stdin, its reply read up to a cap, killed
//! at a deadline and reaped by pid. A [`Resident`] helper answers request after request.

use std::io::{self, Read};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, PoisonError, TryLockError, Weak, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The most of a helper's reply text, or of its stderr, that reaches a log line or a notice.
pub const TEXT_MAX: usize = 1024;

/// The start of `bytes` as one line of at most [`TEXT_MAX`] bytes: invalid UTF-8 replaced, control
/// and format characters (newlines, bidi overrides) turned into spaces.
pub fn printable(bytes: &[u8]) -> String {
    let mut line = String::new();
    for c in String::from_utf8_lossy(bytes).chars().map(blank) {
        if line.len() + c.len_utf8() > TEXT_MAX {
            break;
        }
        line.push(c);
    }
    line
}

/// [`printable`] keeping the end of `bytes` rather than the start.
fn printable_end(bytes: &[u8]) -> String {
    let all: Vec<char> = String::from_utf8_lossy(bytes).chars().map(blank).collect();
    let mut len = 0;
    let from = (all.iter().rposition(|c| {
        len += c.len_utf8();
        len > TEXT_MAX
    }))
    .map_or(0, |i| i + 1);
    all[from..].iter().collect()
}

/// A space for a control (Cc), format (Cf), line (Zl) or paragraph (Zp) separator character.
fn blank(c: char) -> char {
    let format = matches!(
        c,
        '\u{ad}'
            | '\u{600}'..='\u{605}'
            | '\u{61c}'
            | '\u{6dd}'
            | '\u{70f}'
            | '\u{890}'..='\u{891}'
            | '\u{8e2}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{110bd}'
            | '\u{110cd}'
            | '\u{13430}'..='\u{1343f}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0001}'
            | '\u{e0020}'..='\u{e007f}'
    );
    if c.is_control() || format { ' ' } else { c }
}

/// Helper `name` beside the running program's executable, else in /usr/bin; the error names each
/// path tried and why it was not there.
pub fn find(name: &str) -> Result<PathBuf, String> {
    let beside =
        std::fs::read_link("/proc/self/exe").ok().and_then(|exe| Some(exe.parent()?.join(name)));
    let mut tried = Vec::new();
    for path in beside.into_iter().chain([Path::new("/usr/bin").join(name)]) {
        match std::fs::metadata(&path) {
            Ok(_) => return Ok(path),
            Err(e) => tried.push(format!("{}: {e}", path.display())),
        }
    }
    Err(format!("no {name} ({})", tried.join("; ")))
}

/// The user and the group `nobody`.
const NOBODY: u32 = 65534;

/// `program` with no environment but LD_LIBRARY_PATH (for build-tree runs), so nothing like
/// GLIBC_TUNABLES reaches the confined process. Root starts it as [`NOBODY`], in no other group.
pub fn command(program: &Path) -> Command {
    let mut c = Command::new(program);
    c.env_clear();
    if rustix::process::geteuid().is_root() {
        c.uid(NOBODY).gid(NOBODY);
    }
    if let Some(dirs) = std::env::var_os("LD_LIBRARY_PATH") {
        c.env("LD_LIBRARY_PATH", dirs);
    }
    c
}

/// How much of a helper's stdout [`run`] reads.
#[derive(Clone, Copy, Debug)]
pub struct ReplyCap {
    /// The most bytes read; a helper writing more is killed.
    pub max: usize,
    /// The bytes a reply's length can be told from.
    pub head: usize,
    /// The reply's whole length from its first `head` bytes, None when they do not tell; the
    /// buffer is sized from it once, bounded by `max`.
    pub len_of: fn(&[u8]) -> Option<usize>,
}

impl ReplyCap {
    /// At most `max` bytes, read into a buffer that grows as they come.
    pub fn growing(max: usize) -> ReplyCap {
        ReplyCap { max, head: 0, len_of: |_| None }
    }
}

/// The longest color profile a decoder passes on with a picture and an encoder takes for one.
pub const PROFILE_MAX: usize = 4 << 20;

#[derive(Debug)]
pub struct Ran {
    pub status: io::Result<ExitStatus>,
    /// Its stdout, at most the cap's `max` and one byte more.
    pub reply: Vec<u8>,
    /// It wrote past the cap and was killed.
    pub past_cap: bool,
    /// It ran past the deadline and was killed.
    pub late: bool,
    /// Its caller stopped it ([`run_until`]) and it was killed.
    pub stopped: bool,
    /// The last [`TEXT_MAX`] bytes of its stderr, [`printable`].
    pub said: String,
}

/// Runs `c` as a helper ([`spawn`]): `input` to its stdin, its stdout read under `cap`. One still
/// running `deadline` after it started, or writing past `cap`, is killed. The error is the spawn's.
pub fn run(c: Command, input: impl Read, cap: ReplyCap, deadline: Duration) -> io::Result<Ran> {
    run_until(c, input, cap, deadline, &|| false)
}

/// `signal` when the spawning thread or the process ends. A set-id program drops it at exec.
pub fn die_with_thread_by(cmd: &mut Command, signal: libc::c_int) {
    let parent = std::process::id() as libc::pid_t;
    // SAFETY: prctl and getppid are async-signal-safe, and nothing allocates between fork and
    // exec. A parent gone before prctl leaves the child reparented, which getppid catches.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, signal) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
}

/// Starts `c` as a helper with the stdio its caller set: it dies with the calling thread, and
/// starts with every fd above 2 closed and no signal blocked.
pub fn spawn(mut c: Command) -> io::Result<Child> {
    die_with_thread_by(&mut c, libc::SIGKILL);
    // SAFETY: the closure runs between fork and exec; sigemptyset, pthread_sigmask, signal
    // and close_range are async-signal-safe and nothing allocates.
    unsafe {
        c.pre_exec(|| {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::pthread_sigmask(libc::SIG_SETMASK, &set, std::ptr::null_mut());
            libc::signal(libc::SIGINT, libc::SIG_DFL);
            // Close-on-exec rather than closed: std reports a failed exec on a descriptor above 2.
            libc::close_range(3, libc::c_uint::MAX, libc::CLOSE_RANGE_CLOEXEC as libc::c_int);
            Ok(())
        });
    }
    c.spawn()
}

const STOP_POLL: Duration = Duration::from_millis(50);

/// [`run`], also killing the helper once `stop` returns true.
pub fn run_until(
    mut c: Command,
    mut input: impl Read,
    cap: ReplyCap,
    deadline: Duration,
    stop: &(dyn Fn() -> bool + Sync),
) -> io::Result<Ran> {
    c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = spawn(c)?;
    let pid = child.id() as libc::pid_t;
    let (stdin, mut stdout, stderr) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let (done, finished) = mpsc::channel::<()>();
    let (reply, past_cap, said, (late, stopped)) = std::thread::scope(|scope| {
        let watch = std::thread::Builder::new().name("helper-watch".into()).spawn_scoped(
            scope,
            move || {
                let end = Instant::now() + deadline;
                let ended = loop {
                    let left = end.saturating_duration_since(Instant::now());
                    if finished.recv_timeout(left.min(STOP_POLL))
                        != Err(mpsc::RecvTimeoutError::Timeout)
                    {
                        break (false, false);
                    }
                    let ended = (Instant::now() >= end, stop());
                    if ended != (false, false) {
                        break ended;
                    }
                };
                if ended != (false, false) {
                    // SAFETY: a plain signal; the child is reaped only after this thread is
                    // joined, so `pid` is still the child's.
                    unsafe { libc::kill(pid, libc::SIGKILL) };
                }
                ended
            },
        );
        if watch.is_err() {
            // SAFETY: as above, the child is not reaped yet.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        let said = stderr.and_then(|err| {
            std::thread::Builder::new()
                .name("helper-stderr".into())
                .spawn_scoped(scope, move || tail_of(err, TEXT_MAX))
                .ok()
        });
        // A helper reads all of its input before it writes, so neither pipe can fill up the other.
        if let Some(mut stdin) = stdin {
            let _ = io::copy(&mut input, &mut stdin);
        }
        let reply = stdout.as_mut().map_or_else(Vec::new, |out| read_reply(out, cap));
        let past_cap = reply.len() > cap.max;
        if past_cap {
            // SAFETY: as above, the child is not reaped yet.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        // Closed only after the kill, so a helper past the cap dies of SIGKILL, never SIGPIPE.
        drop(stdout);
        exited(pid);
        drop(done);
        let ended = watch.map_or((false, false), |w| w.join().unwrap_or((false, false)));
        let said = said.and_then(|t| t.join().ok()).unwrap_or_default();
        (reply, past_cap, said, ended)
    });
    Ok(Ran { status: child.wait(), reply, past_cap, late, stopped, said })
}

/// At most `cap.max` bytes of `out` and one more.
fn read_reply(out: impl Read, cap: ReplyCap) -> Vec<u8> {
    let mut out = out.take(cap.max as u64 + 1);
    let mut reply = Vec::new();
    let _ = (&mut out).take(cap.head as u64).read_to_end(&mut reply);
    if let Some(len) = (cap.len_of)(&reply) {
        let len = len.min(cap.max + 1);
        let _ = reply.try_reserve_exact(len.saturating_sub(reply.len()));
    }
    let _ = out.read_to_end(&mut reply);
    reply
}

/// Blocks until child `pid` has exited, leaving it to be reaped.
fn exited(pid: libc::pid_t) {
    loop {
        // SAFETY: info is a live siginfo_t; WNOWAIT leaves the child unreaped.
        let waited = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, libc::WEXITED | libc::WNOWAIT)
        };
        if waited == 0 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return;
        }
    }
}

/// Whether child `pid` has exited (or cannot be waited for), leaving it to be reaped.
fn has_exited(pid: libc::pid_t) -> bool {
    // SAFETY: info is a live siginfo_t; WNOWAIT leaves the child unreaped, and si_pid is read
    // from a siginfo_t waitid filled (zero when no child changed state).
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let waited = libc::waitid(
            libc::P_PID,
            pid as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        );
        waited != 0 || info.si_pid() != 0
    }
}

/// The user and system CPU time process `pid` has used, None when /proc cannot tell.
fn cpu_used(pid: libc::pid_t) -> Option<Duration> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // utime and stime are fields 14 and 15; the name before them may hold spaces and ')'.
    let after_name = &stat[stat.rfind(')')? + 1..];
    let mut fields = after_name.split_ascii_whitespace().skip(11);
    let mut ticks = || fields.next()?.parse::<u64>().ok();
    let ticks = ticks()?.checked_add(ticks()?)?;
    // SAFETY: sysconf only reads a system constant.
    let hz = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).ok()?;
    Some(Duration::from_millis(ticks.checked_mul(1000)? / hz.max(1)))
}

/// A helper that answers request after request ([`Resident::request`]), one at a time. It starts on
/// the first request, from a thread of its own that it dies with, and is killed once idle. One that
/// fails a request, runs past its deadline, died or used up its CPU time is replaced at the next
/// request. After [`FAILED_STARTS`] helpers in a row end in their first request, none is started
/// for [`HOLD`], doubled for each further one up to [`HOLD_MAX`]; a reply ends the run.
pub struct Resident {
    start: Box<dyn Fn() -> Command + Send + Sync>,
    program: String,
    idle: Duration,
    cpu: Duration,
    slot: Arc<Mutex<Option<Live>>>,
    starts: Mutex<Starts>,
}

/// Helpers in a row that end in their first request before a [`Resident`] holds back starts.
pub const FAILED_STARTS: u32 = 3;
/// How long a [`Resident`] first holds back starts.
pub const HOLD: Duration = Duration::from_secs(1);
/// The longest a [`Resident`] holds back starts.
pub const HOLD_MAX: Duration = Duration::from_secs(60);
/// Added to the deadline of a new helper's first request, which also loads the helper and
/// confines it.
pub const START_TIME: Duration = Duration::from_secs(2);

/// The run of helpers that ended in their first request, and the start it holds back.
#[derive(Default)]
struct Starts {
    failed: u32,
    held_until: Option<Instant>,
}

impl Starts {
    /// Counts one more failed start: the hold that begins with it, if any.
    fn fail(&mut self) -> Option<Duration> {
        self.failed += 1;
        let past = self.failed.checked_sub(FAILED_STARTS)?;
        let hold = HOLD.saturating_mul(1 << past.min(6)).min(HOLD_MAX);
        self.held_until = Some(Instant::now() + hold);
        Some(hold)
    }
}

/// A running resident helper, held in its [`Resident`]'s slot between requests.
struct Live {
    stdin: ChildStdin,
    stdout: ChildStdout,
    pid: libc::pid_t,
    /// Tells the keeper when a request starts and ends; dropped, it has the keeper kill and
    /// reap the helper.
    watch: mpsc::Sender<Watch>,
    keeper: JoinHandle<Ended>,
}

enum Watch {
    /// A request runs until the deadline given.
    Busy(Instant),
    Free,
}

#[derive(Debug)]
pub struct Ended {
    pub status: io::Result<ExitStatus>,
    pub late: bool,
    /// The last [`TEXT_MAX`] bytes of its stderr over its life, [`printable`].
    pub said: String,
}

#[derive(Debug)]
pub enum Lost {
    Start(io::Error),
    /// No helper is started for this long yet: [`FAILED_STARTS`] or more in a row ended in their
    /// first request.
    Held(Duration),
    /// The request failed with `error`; its helper was killed and ended as `ended` says.
    Ended {
        error: io::Error,
        ended: Ended,
    },
}

/// The most a keeper waits for its reaped helper's stderr to close; only a process the helper
/// started can hold it open.
const SAID_WAIT: Duration = Duration::from_secs(1);

impl Resident {
    /// A resident helper started from the command `start` makes, killed once idle for `idle`
    /// and replaced before the next request once it has used `cpu` of CPU time.
    pub fn new(
        start: impl Fn() -> Command + Send + Sync + 'static,
        idle: Duration,
        cpu: Duration,
    ) -> Resident {
        let program = start().get_program().to_string_lossy().into_owned();
        Resident {
            start: Box::new(start),
            program,
            idle,
            cpu,
            slot: Arc::default(),
            starts: Mutex::default(),
        }
    }

    /// Runs `talk` on the helper's stdin and stdout, starting a helper when none runs. When `talk`
    /// fails, or still runs `deadline` after it began ([`START_TIME`] more for a new helper), the
    /// helper is killed and the error tells how it ended.
    pub fn request<T>(
        &self,
        deadline: Duration,
        talk: impl FnOnce(&mut ChildStdin, &mut ChildStdout) -> io::Result<T>,
    ) -> Result<T, Lost> {
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        let kept = slot.take().and_then(|live| self.keepable(live));
        let fresh = kept.is_none();
        let (mut live, deadline) = match kept {
            Some(live) => (live, deadline),
            None => (self.start()?, deadline.saturating_add(START_TIME)),
        };
        let _ = live.watch.send(Watch::Busy(Instant::now() + deadline));
        match talk(&mut live.stdin, &mut live.stdout) {
            Ok(reply) => {
                let _ = live.watch.send(Watch::Free);
                *slot = Some(live);
                *self.starts() = Starts::default();
                Ok(reply)
            }
            Err(error) => {
                if fresh {
                    self.failed_start(&mut self.starts());
                }
                Err(Lost::Ended { error, ended: live.retire() })
            }
        }
    }

    /// `live` when it can take the next request; else retired, with a log line when it died.
    fn keepable(&self, live: Live) -> Option<Live> {
        let (pid, dead) = (live.pid, has_exited(live.pid));
        if !dead && !self.spent(pid) {
            return Some(live);
        }
        let ended = live.retire();
        let program = &self.program;
        if dead {
            let status = match ended.status {
                Ok(s) => s.to_string(),
                Err(e) => e.to_string(),
            };
            let said = ended.said.trim();
            log::warn!("{program} ({pid}) ended between requests ({status}); it said: {said}");
        } else {
            log::info!("{program} ({pid}) used its CPU time and is replaced");
        }
        None
    }

    fn start(&self) -> Result<Live, Lost> {
        let mut starts = self.starts();
        if let Some(until) = starts.held_until {
            let left = until.saturating_duration_since(Instant::now());
            if !left.is_zero() {
                return Err(Lost::Held(left));
            }
        }
        self.spawn().map_err(|e| {
            log::warn!("cannot start {}: {e}", self.program);
            self.failed_start(&mut starts);
            Lost::Start(e)
        })
    }

    /// Counts a helper that ended in its first request, or did not start, with a log line when
    /// starts are held back from then on.
    fn failed_start(&self, starts: &mut Starts) {
        if let Some(hold) = starts.fail() {
            let (program, n) = (&self.program, starts.failed);
            let ms = hold.as_millis();
            log::warn!("{program} failed {n} starts in a row; none starts for {ms} ms");
        }
    }

    fn starts(&self) -> std::sync::MutexGuard<'_, Starts> {
        self.starts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The running helper's pid, None when none runs; waits for a request under way.
    pub fn pid(&self) -> Option<u32> {
        let slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        slot.as_ref().map(|live| live.pid as u32)
    }

    fn spent(&self, pid: libc::pid_t) -> bool {
        cpu_used(pid).is_some_and(|used| used >= self.cpu)
    }

    fn spawn(&self) -> io::Result<Live> {
        let mut c = (self.start)();
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let (started, ready) = mpsc::sync_channel(1);
        let (watch, watched) = mpsc::channel();
        let slot = Arc::downgrade(&self.slot);
        let idle = self.idle;
        let keeper = std::thread::Builder::new()
            .name("helper-keeper".into())
            .spawn(move || keep(c, idle, &slot, &started, &watched))?;
        let (stdin, stdout, pid) =
            ready.recv().unwrap_or_else(|_| Err(io::Error::other("the helper's keeper ended")))?;
        Ok(Live { stdin, stdout, pid, watch, keeper })
    }
}

impl Live {
    fn retire(self) -> Ended {
        let Live { stdin, stdout, watch, keeper, pid } = self;
        // Killed before its stdin closes, so a failed request never reads as a clean exit.
        // SAFETY: a plain signal; the keeper reaps the helper only once `watch` is dropped.
        unsafe { libc::kill(pid, libc::SIGKILL) };
        drop((stdin, stdout, watch));
        keeper.join().unwrap_or_else(|_| Ended {
            status: Err(io::Error::other("its keeper panicked")),
            late: false,
            said: String::new(),
        })
    }
}

type Pipes = (ChildStdin, ChildStdout, libc::pid_t);

/// Starts `c` and keeps it until its [`Live`] is dropped, then kills and reaps it: at a request's
/// deadline, or once no request has come for `idle`.
fn keep(
    c: Command,
    idle: Duration,
    slot: &Weak<Mutex<Option<Live>>>,
    started: &mpsc::SyncSender<io::Result<Pipes>>,
    watched: &mpsc::Receiver<Watch>,
) -> Ended {
    let mut child = match spawn(c) {
        Ok(child) => child,
        Err(e) => {
            let ended = Ended {
                status: Err(io::Error::new(e.kind(), e.to_string())),
                late: false,
                said: String::new(),
            };
            let _ = started.send(Err(e));
            return ended;
        }
    };
    let pid = child.id() as libc::pid_t;
    let (said, heard) = mpsc::channel();
    if let Some(err) = child.stderr.take() {
        let _ = std::thread::Builder::new()
            .name("helper-stderr".into())
            .spawn(move || said.send(tail_of(err, TEXT_MAX)));
    }
    let pipes = child.stdin.take().zip(child.stdout.take());
    let _ = started.send(
        pipes
            .map(|(stdin, stdout)| (stdin, stdout, pid))
            .ok_or_else(|| io::Error::other("the helper has no pipes")),
    );
    let (mut busy, mut late) = (None::<Instant>, false);
    loop {
        let wait = busy.map_or(idle, |end| end.saturating_duration_since(Instant::now()));
        match watched.recv_timeout(wait) {
            Ok(Watch::Busy(end)) => busy = Some(end),
            Ok(Watch::Free) => busy = None,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) if busy.is_some() => {
                (busy, late) = (None, true);
                // SAFETY: a plain signal; the child is reaped only below.
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
            Err(mpsc::RecvTimeoutError::Timeout) => drop(idle_live(slot, pid)),
        }
    }
    // SAFETY: as above, the child is not reaped yet.
    unsafe { libc::kill(pid, libc::SIGKILL) };
    let status = child.wait();
    let said = heard.recv_timeout(SAID_WAIT).unwrap_or_default();
    Ended { status, late, said }
}

/// The [`Live`] of helper `pid` taken from `slot`, when it waits there for a request.
fn idle_live(slot: &Weak<Mutex<Option<Live>>>, pid: libc::pid_t) -> Option<Live> {
    let slot = slot.upgrade()?;
    let mut held = match slot.try_lock() {
        Ok(held) => held,
        Err(TryLockError::Poisoned(held)) => held.into_inner(),
        Err(TryLockError::WouldBlock) => return None,
    };
    if held.as_ref()?.pid == pid { held.take() } else { None }
}

/// The last `keep` bytes `r` gives before it ends, [`printable`] from the end.
pub fn tail_of(mut r: impl Read, keep: usize) -> String {
    let mut tail = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        match r.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                tail.extend_from_slice(&chunk[..n]);
                if tail.len() > keep {
                    tail.drain(..tail.len() - keep);
                }
            }
        }
    }
    printable_end(&tail)
}

pub fn signal_name(signal: i32) -> String {
    let name = match signal {
        libc::SIGSYS => "SIGSYS",
        libc::SIGXCPU => "SIGXCPU",
        libc::SIGKILL => "SIGKILL",
        libc::SIGSEGV => "SIGSEGV",
        libc::SIGABRT => "SIGABRT",
        libc::SIGBUS => "SIGBUS",
        libc::SIGILL => "SIGILL",
        libc::SIGFPE => "SIGFPE",
        libc::SIGTRAP => "SIGTRAP",
        _ => return format!("signal {signal}"),
    };
    name.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;
    use std::time::Instant;

    fn sh(script: &str) -> Command {
        let mut c = command(Path::new("/bin/sh"));
        c.args(["-c", script]);
        c
    }

    const LONG: Duration = Duration::from_secs(30);

    fn cap(max: usize) -> ReplyCap {
        ReplyCap::growing(max)
    }

    #[test]
    fn a_helper_gets_its_input_and_gives_its_reply_and_stderr() {
        let input = b"ab".chain(&b"c"[..]);
        let ran = run(sh("cat; echo said >&2"), input, cap(16), LONG).unwrap();
        assert!(ran.status.unwrap().success());
        assert_eq!(ran.reply, b"abc");
        assert_eq!(ran.said, "said ");
        assert!(!ran.late && !ran.past_cap);
    }

    #[test]
    fn a_program_whose_parent_is_gone_does_not_start() {
        let mut orphan = Command::new("true");
        die_with_thread_by(&mut orphan, libc::SIGKILL);
        let mut other = Command::new("true");
        // SAFETY: glibc keeps its allocator usable in the child of a fork.
        unsafe {
            other.pre_exec(move || match orphan.spawn() {
                Err(e) if e.raw_os_error() == Some(libc::ESRCH) => Ok(()),
                _ => Err(io::ErrorKind::Other.into()),
            });
        }
        assert!(other.status().unwrap().success());
    }

    #[test]
    fn a_helper_past_its_deadline_is_killed() {
        let start = Instant::now();
        let ran = run(sh("exec sleep 30"), io::empty(), cap(16), Duration::from_millis(200));
        let ran = ran.unwrap();
        assert!(ran.late);
        assert_eq!(ran.status.unwrap().signal(), Some(libc::SIGKILL));
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_stopped_helper_is_killed_before_its_deadline() {
        let start = Instant::now();
        let stop = || start.elapsed() > Duration::from_millis(200);
        let ran = run_until(sh("exec sleep 30"), io::empty(), cap(16), LONG, &stop).unwrap();
        assert!(ran.stopped && !ran.late);
        assert_eq!(ran.status.unwrap().signal(), Some(libc::SIGKILL));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_helper_that_closes_its_stdout_is_still_killed_at_the_deadline() {
        for script in [
            "exec >&- 2>&-; sleep 30",
            "cat >/dev/null; exec >&-; kill -STOP $$",
            "cat >/dev/null; printf 'reply'; exec >&-; kill -STOP $$",
        ] {
            let start = Instant::now();
            let ran = run(sh(script), io::empty(), cap(16), Duration::from_millis(200)).unwrap();
            assert!(ran.late, "{script}: the wait is bounded by the deadline");
            assert!(start.elapsed() < Duration::from_secs(10), "{script}");
        }
    }

    #[test]
    fn a_reply_past_the_cap_is_cut_off_and_its_helper_killed() {
        let ran = run(sh("yes"), io::empty(), cap(1000), LONG).unwrap();
        assert!(ran.past_cap);
        assert_eq!(ran.reply.len(), 1001);
        assert_eq!(ran.status.unwrap().signal(), Some(libc::SIGKILL));
        let exactly = run(sh("head -c 1000 /dev/zero"), io::empty(), cap(1000), LONG).unwrap();
        assert!(!exactly.past_cap);
        assert_eq!(exactly.reply.len(), 1000);
    }

    #[test]
    fn a_reply_that_states_its_length_is_read_into_a_buffer_of_that_size() {
        let sized = ReplyCap {
            max: 1 << 20,
            head: 2,
            len_of: |head| Some(2 + usize::from(u16::from_le_bytes(head.try_into().ok()?))),
        };
        let ran = run(sh(r"printf '\020\047'; head -c 10000 /dev/zero"), io::empty(), sized, LONG);
        let reply = ran.unwrap().reply;
        assert_eq!(reply.len(), 10002);
        assert_eq!(reply.capacity(), 10002, "no growth past the stated length");
        let liar = run(sh(r"printf '\002\000'; head -c 100 /dev/zero"), io::empty(), sized, LONG);
        assert_eq!(liar.unwrap().reply.len(), 102, "a longer reply is still read to the cap");
    }

    #[test]
    fn a_helper_inherits_no_environment() {
        assert!(std::env::var_os("HOME").is_some());
        assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
        let script =
            r#"printf '%s %s\n' "${HOME-unset}" "${CARGO_MANIFEST_DIR-unset}"; env | wc -c"#;
        let ran = run(sh(script), io::empty(), cap(4096), LONG).unwrap();
        let said = String::from_utf8(ran.reply).unwrap();
        let (unset, size) = said.split_once('\n').unwrap();
        assert_eq!(unset, "unset unset");
        // What the shell sets itself (PWD, SHLVL, _), and LD_LIBRARY_PATH.
        let ld = std::env::var_os("LD_LIBRARY_PATH").map_or(0, |v| v.len() + 17);
        let cwd = std::env::current_dir().unwrap().as_os_str().len();
        let size: usize = size.trim().parse().unwrap();
        assert!(size <= ld + cwd + 48, "{size} bytes of environment");
    }

    #[test]
    fn root_starts_no_helper_with_its_own_rights() {
        const CHILD: &str = "REPRISE_HELPER_OF_ROOT";
        if std::env::var_os(CHILD).is_some() {
            // Only root is mapped in the namespace, so the change to nobody fails in it.
            let started = run(sh("id -u"), io::empty(), cap(16), LONG);
            assert!(started.is_err(), "{started:?}");
            return;
        }
        let as_root = || {
            let mut c = Command::new("unshare");
            c.args(["--user", "--map-root-user"]);
            c
        };
        if !as_root().arg("true").status().is_ok_and(|s| s.success()) {
            eprintln!("SKIPPED: no user namespace here");
            return;
        }
        let name = "helper::tests::root_starts_no_helper_with_its_own_rights";
        let mut child = as_root();
        child.arg(std::env::current_exe().unwrap()).args(["--exact", name]).env(CHILD, "1");
        let out = child.output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
    }

    #[test]
    fn a_missing_helper_names_each_path_tried() {
        let why = find("reprise-no-such-helper").unwrap_err();
        assert!(why.starts_with("no reprise-no-such-helper ("), "{why}");
        assert!(
            why.contains("/usr/bin/reprise-no-such-helper: No such file or directory"),
            "{why}"
        );
        assert_eq!(why.matches("reprise-no-such-helper:").count(), 2, "{why}");
    }

    #[test]
    fn the_end_of_a_long_stderr_is_kept_on_one_line() {
        let said: Vec<u8> = (0..10_000u32).map(|i| b'a' + (i % 26) as u8).collect();
        let tail = tail_of(said.as_slice(), TEXT_MAX);
        assert_eq!(tail.as_bytes(), &said[said.len() - TEXT_MAX..]);
        let lines = &b"thread panicked\nmemory allocation failed\n"[..];
        assert_eq!(tail_of(lines, TEXT_MAX), "thread panicked memory allocation failed ");
        let tail = tail_of(&[0xff; 2000][..], TEXT_MAX);
        assert_eq!(tail, "\u{fffd}".repeat(TEXT_MAX / 3), "cut after the replacement");
    }

    #[test]
    fn printable_text_is_one_line_of_at_most_1_kib() {
        assert_eq!(printable(b"bad\nline\x1b[31m\0\xff"), "bad line [31m \u{fffd}");
        let tricks = "a\u{202e}b\u{2028}c\u{2029}d\u{200b}e\u{feff}f\u{2066}g";
        assert_eq!(printable(tricks.as_bytes()), "a b c d e f g");
        let invalid = [0xff; 2000];
        let line = printable(&invalid);
        assert_eq!(line, "\u{fffd}".repeat(TEXT_MAX / 3), "cut after the replacement");
        assert_eq!(printable(&[b'x'; 5000]).len(), TEXT_MAX);
    }

    /// Answers each line with the line and its pid; `quit` ends it with SIGTERM, `hang` leaves
    /// it stuck, `spin` uses CPU time before it answers.
    fn echo_with(idle: Duration, cpu: Duration) -> Resident {
        let script = r#"while read l; do case $l in quit) kill -TERM $$;; hang) exec sleep 30;; nap) sleep 0.5;; spin) i=0; while [ $i -lt 300000 ]; do i=$((i+1)); done;; esac; echo "$l $$"; done"#;
        Resident::new(move || sh(script), idle, cpu)
    }

    fn echo(idle: Duration) -> Resident {
        echo_with(idle, LONG)
    }

    /// `line` sent to `r`, and the line and pid it answered.
    fn say(r: &Resident, line: &str, deadline: Duration) -> Result<(String, u32), Lost> {
        r.request(deadline, |to, from| {
            io::Write::write_all(to, format!("{line}\n").as_bytes())?;
            let mut answer = Vec::new();
            let mut b = [0];
            while from.read_exact(&mut b).map(|()| b[0] != b'\n')? {
                answer.push(b[0]);
            }
            let answer = String::from_utf8(answer).unwrap();
            let (line, pid) = answer.rsplit_once(' ').unwrap();
            Ok((line.to_owned(), pid.parse().unwrap()))
        })
    }

    fn ended(lost: Result<(String, u32), Lost>) -> Ended {
        match lost {
            Err(Lost::Ended { ended, .. }) => ended,
            other => panic!("the helper ended, not {other:?}"),
        }
    }

    /// Waits up to ten seconds for `done`.
    fn until(done: impl Fn() -> bool) -> bool {
        let start = Instant::now();
        while !done() {
            if start.elapsed() > Duration::from_secs(10) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        true
    }

    fn reaped(pid: u32) -> bool {
        // SAFETY: signal 0 only checks that the pid exists.
        unsafe { libc::kill(pid as libc::pid_t, 0) != 0 }
    }

    #[test]
    fn a_resident_helper_answers_request_after_request_from_one_process() {
        let r = echo(LONG);
        assert_eq!(r.pid(), None, "started on the first request");
        let (line, pid) = say(&r, "a", LONG).unwrap();
        assert_eq!(line, "a");
        assert_eq!(say(&r, "b", LONG).unwrap(), ("b".into(), pid));
        assert_eq!(r.pid(), Some(pid));
        drop(r);
        assert!(until(|| reaped(pid)), "killed and reaped with its Resident");
    }

    #[test]
    fn a_resident_helper_that_cannot_start_says_so() {
        let r = Resident::new(|| command(Path::new("/nonexistent/reprise-helper")), LONG, LONG);
        let lost = say(&r, "a", LONG);
        assert!(matches!(lost, Err(Lost::Start(_))), "{lost:?}");
    }

    #[test]
    fn a_resident_helper_that_dies_or_fails_in_a_request_is_replaced_by_the_next() {
        let r = echo(LONG);
        let (_, first) = say(&r, "a", LONG).unwrap();
        let quit = ended(say(&r, "quit", LONG));
        assert!(!quit.late);
        assert_eq!(quit.status.unwrap().signal(), Some(libc::SIGTERM));
        let (line, second) = say(&r, "b", LONG).unwrap();
        assert_eq!(line, "b");
        assert_ne!(second, first);
        let failed =
            r.request(LONG, |_, _| -> io::Result<()> { Err(io::ErrorKind::InvalidData.into()) });
        let Err(Lost::Ended { error, ended }) = failed else { panic!("{failed:?}") };
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(ended.status.unwrap().signal(), Some(libc::SIGKILL));
        assert!(reaped(second), "a request that fails kills its helper");
        assert_ne!(say(&r, "c", LONG).unwrap().1, second);
    }

    #[test]
    fn a_new_helpers_first_request_has_start_time_past_its_deadline() {
        let r = echo(LONG);
        assert_eq!(say(&r, "nap", Duration::from_millis(200)).unwrap().0, "nap");
    }

    #[test]
    fn a_resident_helper_past_its_deadline_is_killed_and_replaced() {
        let r = echo(LONG);
        let (_, first) = say(&r, "a", LONG).unwrap();
        let start = Instant::now();
        let hung = ended(say(&r, "hang", Duration::from_millis(200)));
        assert!(start.elapsed() < Duration::from_secs(10));
        assert!(hung.late);
        assert_eq!(hung.status.unwrap().signal(), Some(libc::SIGKILL));
        let (line, second) = say(&r, "b", LONG).unwrap();
        assert_eq!(line, "b");
        assert_ne!(second, first);
    }

    #[test]
    fn an_idle_resident_helper_is_killed_and_reaped_and_the_next_request_starts_one() {
        let r = echo(Duration::from_millis(200));
        let (_, first) = say(&r, "a", LONG).unwrap();
        assert!(until(|| r.pid().is_none() && reaped(first)));
        let (line, second) = say(&r, "b", LONG).unwrap();
        assert_eq!(line, "b");
        assert_ne!(second, first);
    }

    #[test]
    fn a_resident_helper_that_has_used_its_cpu_time_is_replaced_before_the_next_request() {
        let r = echo_with(LONG, Duration::from_millis(50));
        let (_, first) = say(&r, "a", LONG).unwrap();
        assert_eq!(say(&r, "spin", LONG).unwrap(), ("spin".into(), first));
        assert!(cpu_used(first as libc::pid_t).unwrap() >= Duration::from_millis(50));
        let (line, second) = say(&r, "b", LONG).unwrap();
        assert_eq!(line, "b");
        assert_ne!(second, first);
        assert!(reaped(first));
    }

    #[test]
    fn starts_are_held_back_after_helpers_in_a_row_end_in_their_first_request() {
        let r = echo(LONG);
        for _ in 0..FAILED_STARTS {
            ended(say(&r, "quit", LONG));
        }
        let held = say(&r, "a", LONG);
        assert!(matches!(held, Err(Lost::Held(left)) if left <= HOLD), "{held:?}");
        assert_eq!(r.pid(), None, "no helper started while held");
        assert!(until(|| say(&r, "a", LONG).is_ok()), "started after the hold");
        for _ in 1..FAILED_STARTS {
            ended(say(&r, "quit", LONG));
        }
        assert_eq!(
            say(&r, "b", LONG).unwrap().0,
            "b",
            "a reply ended the run, so the next start is not held"
        );
    }

    #[test]
    fn a_helper_that_answered_does_not_count_toward_the_hold() {
        let r = echo(LONG);
        say(&r, "a", LONG).unwrap();
        // The first quit ends the helper that answered; the rest end fresh ones, one short of
        // the hold.
        for _ in 0..FAILED_STARTS {
            ended(say(&r, "quit", LONG));
        }
        assert_eq!(say(&r, "b", LONG).unwrap().0, "b");
    }

    #[test]
    fn a_resident_helper_that_died_between_requests_is_replaced_before_the_next() {
        let r = echo(LONG);
        let (_, first) = say(&r, "a", LONG).unwrap();
        // SAFETY: signals the helper this test started; it is reaped only once retired.
        let killed = unsafe { libc::kill(first as libc::pid_t, libc::SIGKILL) };
        assert_eq!(killed, 0);
        exited(first as libc::pid_t);
        let (line, second) = say(&r, "b", LONG).unwrap();
        assert_eq!(line, "b");
        assert_ne!(second, first);
        assert!(reaped(first));
    }
}
