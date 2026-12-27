//! A helper program run within a deadline, in a process group of its own that is killed when the
//! program ends or runs late. It dies with the thread that ran it.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Output};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use reprisekit::tr;

pub use repriseconfine::helper::die_with_thread_by;

const POLL: Duration = Duration::from_millis(20);
/// For the pipes to reach their end after the kill, so output written just before is still read.
const DRAIN: Duration = Duration::from_millis(250);

/// What is not UTF-8 is replaced; the text is empty for a pipe the caller did not ask for.
#[derive(Debug)]
pub struct Ran {
    pub status: ExitStatus,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug)]
pub enum Error {
    Spawn(std::io::Error),
    /// Also when a process it left holds its pipes past the deadline.
    Timeout,
    Wait(std::io::Error),
    /// Wrote more than [`run_capped`] allows.
    TooMuch,
}

impl Error {
    /// For a box; the `Display` is for the log.
    pub fn why(&self) -> String {
        match self {
            Error::Spawn(e) => reprisekit::ioerr::start_why(e),
            Error::Wait(e) => reprisekit::ioerr::why(e),
            Error::Timeout => tr!("subprocess-late"),
            Error::TooMuch => tr!("subprocess-too-much"),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Spawn(e) | Error::Wait(e) => e.fmt(f),
            Error::Timeout => f.write_str("it did not end in time"),
            Error::TooMuch => f.write_str("it wrote too much"),
        }
    }
}

/// [`die_with_thread_by`] SIGKILL.
pub fn die_with_thread(cmd: &mut Command) {
    die_with_thread_by(cmd, libc::SIGKILL);
}

/// Leaves the descriptor `fd` open across `cmd`'s exec, under its number. The caller holds it open
/// until the spawn returns.
pub fn keep_open(cmd: &mut Command, fd: std::os::fd::RawFd) {
    // SAFETY: fcntl is async-signal-safe and changes only the child's copy of `fd`.
    unsafe {
        cmd.pre_exec(move || match libc::fcntl(fd, libc::F_SETFD, 0) {
            -1 => Err(std::io::Error::last_os_error()),
            _ => Ok(()),
        });
    }
}

/// Waits here, on the thread that the program's death signal follows. What the program leaves
/// running in its group is killed once it ends.
pub fn run(cmd: &mut Command, within: Duration) -> Result<Ran, Error> {
    run_capped(cmd, within, u64::MAX)
}

/// [`run`] that fails with [`Error::TooMuch`] once a pipe passes `max` bytes.
pub fn run_capped(cmd: &mut Command, within: Duration, max: u64) -> Result<Ran, Error> {
    let out = run_until(cmd, within, max, &|| false, Duration::ZERO)?;
    let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
    Ok(Ran { status: out.status, stdout: text(out.stdout), stderr: text(out.stderr) })
}

/// [`run_capped`] whose deadline is also there once `stop` says so, with the bytes as written. A
/// program ended early gets SIGTERM and has `ending` to act on it; at zero it is killed at once.
pub fn run_until(
    cmd: &mut Command,
    within: Duration,
    max: u64,
    stop: &dyn Fn() -> bool,
    ending: Duration,
) -> Result<Output, Error> {
    let end = Instant::now() + within;
    cmd.process_group(0);
    die_with_thread_by(cmd, if ending.is_zero() { libc::SIGKILL } else { libc::SIGTERM });
    let mut child = cmd.spawn().map_err(Error::Spawn)?;
    let group = child.id() as libc::pid_t;
    // On threads of their own, so a full pipe cannot hold the program up.
    let over = Arc::new(AtomicBool::new(false));
    let stdout = read(child.stdout.take(), max, &over);
    let stderr = read(child.stderr.take(), max, &over);
    let mut ours = true;
    let early = loop {
        if over.load(Ordering::Relaxed) {
            break Some(Error::TooMuch);
        }
        match ended(group) {
            Some(false) => {}
            Some(true) => break None,
            None => {
                ours = false;
                break None;
            }
        }
        if Instant::now() >= end || stop() {
            break Some(Error::Timeout);
        }
        std::thread::sleep(POLL);
    };
    if early.is_some() && !ending.is_zero() {
        signal_group(group, libc::SIGTERM);
        let end = Instant::now() + ending;
        while ended(group) == Some(false) && Instant::now() < end {
            std::thread::sleep(POLL);
        }
        ours = ended(group).is_some();
    }
    // While unreaped, its pid still names its group. Once someone else reaped it, the group may
    // be another program's.
    if ours {
        kill_group(group);
    }
    if let Some(e) = early {
        // It may outlive SIGKILL for a while on a dead mount.
        std::thread::spawn(move || child.wait());
        return Err(e);
    }
    let status = child.wait().map_err(Error::Wait)?;
    let left = |rx: mpsc::Receiver<Vec<u8>>| {
        rx.recv_timeout(end.saturating_duration_since(Instant::now()).max(DRAIN))
            .map_err(|_| Error::Timeout)
    };
    let ran = Output { status, stdout: left(stdout)?, stderr: left(stderr)? };
    match over.load(Ordering::Relaxed) {
        true => Err(Error::TooMuch),
        false => Ok(ran),
    }
}

/// For a program that keeps answering on its piped stdout; stderr is not read. `each` gets every
/// chunk and returns when the next is due (the first by `due`), or None once it has all it wants,
/// which ends the run with Ok, as `stop` and the program's own end do. `max` counts all bytes. The
/// death signal is SIGTERM, for a shell to pass on to what it started.
pub fn run_streamed(
    cmd: &mut Command,
    due: Instant,
    max: u64,
    stop: &AtomicBool,
    mut each: impl FnMut(&[u8]) -> Option<Instant>,
) -> Result<(), Error> {
    cmd.process_group(0);
    die_with_thread_by(cmd, libc::SIGTERM);
    let mut child = cmd.spawn().map_err(Error::Spawn)?;
    let group = child.id() as libc::pid_t;
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    let out = child.stdout.take();
    std::thread::spawn(move || {
        let Some(mut out) = out else { return };
        let mut buf = [0; 8192];
        loop {
            match out.read(&mut buf) {
                Ok(0) => break,
                Ok(n) if tx.send(buf[..n].to_vec()).is_ok() => {}
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                _ => break,
            }
        }
    });
    let mut due = Some(due);
    let mut read = 0u64;
    let mut open = true;
    let failed = loop {
        let Some(by) = due.filter(|_| !stop.load(Ordering::Relaxed)) else {
            break None;
        };
        let now = Instant::now();
        if now >= by {
            break Some(Error::Timeout);
        }
        if !open {
            match ended(group) {
                Some(false) => std::thread::sleep(POLL),
                // While unreaped, its pid still names its group.
                Some(true) => break None,
                None => return child.wait().map(drop).map_err(Error::Wait),
            }
            continue;
        }
        match rx.recv_timeout((by - now).min(POLL * 5)) {
            Ok(bytes) => {
                read += bytes.len() as u64;
                if read > max {
                    break Some(Error::TooMuch);
                }
                due = each(&bytes);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => open = false,
        }
    };
    kill_group(group);
    // It may outlive SIGKILL for a while on a dead mount.
    std::thread::spawn(move || child.wait());
    failed.map_or(Ok(()), Err)
}

/// The most threads [`reap`] waits on; past them it waits itself.
const LEFT_MAX: usize = 8;

/// For a child that has answered or was told to end: one with a thread blocked on a mount that
/// does not answer ends only when the mount wakes.
pub fn reap(child: Child) {
    static LEFT: AtomicUsize = AtomicUsize::new(0);
    reap_counted(child, &LEFT);
}

fn reap_counted(child: Child, waits: &'static AtomicUsize) {
    struct Left(Child, &'static AtomicUsize);
    impl Drop for Left {
        fn drop(&mut self) {
            let _ = self.0.wait();
            self.1.fetch_sub(1, Ordering::Relaxed);
        }
    }
    let left = Left(child, waits);
    if waits.fetch_add(1, Ordering::Relaxed) < LEFT_MAX {
        reprisebus::thread::start("reap", move || drop(left));
    }
}

/// Passing `max` bytes sets `over`; the rest is read and dropped, as a closed pipe would end a
/// program that is still stopping. Sends nothing written for no pipe.
fn read(
    pipe: Option<impl Read + Send + 'static>,
    max: u64,
    over: &Arc<AtomicBool>,
) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    match pipe {
        None => {
            let _ = tx.send(Vec::new());
        }
        Some(mut pipe) => {
            let over = over.clone();
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                let _ = pipe.by_ref().take(max.saturating_add(1)).read_to_end(&mut bytes);
                if bytes.len() as u64 > max {
                    over.store(true, Ordering::Relaxed);
                }
                let _ = tx.send(bytes);
                let _ = std::io::copy(&mut pipe, &mut std::io::sink());
            });
        }
    }
    rx
}

/// Waits for `child`, which leads a process group of its own, and kills what it left running there.
pub(crate) fn wait_group(child: &mut Child) -> std::io::Result<ExitStatus> {
    let group = child.id() as libc::pid_t;
    // Unreaped, so its pid still names its group.
    while waited(group, 0).is_none() {
        if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return child.wait();
        }
    }
    kill_group(group);
    child.wait()
}

/// Leaves the child unreaped. None when it cannot be waited on, as when reaped elsewhere.
pub fn ended(pid: libc::pid_t) -> Option<bool> {
    waited(pid, libc::WNOHANG)
}

/// [`ended`], which waits for the end without `WNOHANG` in `flags`.
fn waited(pid: libc::pid_t, flags: libc::c_int) -> Option<bool> {
    // SAFETY: an all-zero siginfo_t is valid, and waitid only writes into it.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let flags = flags | libc::WEXITED | libc::WNOWAIT;
        if libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, flags) != 0 {
            return None;
        }
        Some(info.si_pid() != 0)
    }
}

fn kill_group(group: libc::pid_t) {
    signal_group(group, libc::SIGKILL);
}

fn signal_group(group: libc::pid_t, signal: libc::c_int) {
    // SAFETY: a plain system call; the group may already be gone.
    unsafe {
        libc::kill(-group, signal);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testbus::CEILING;
    use std::os::unix::process::ExitStatusExt;
    use std::path::Path;
    use std::process::Stdio;

    fn sh(script: &str) -> Command {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", script]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        cmd
    }

    /// Whether the process whose pid is in `left` dies within 5 s. A zombie counts: a container's
    /// init may reap nothing.
    fn gone(dir: &Path) -> bool {
        let pid: libc::pid_t =
            std::fs::read_to_string(dir.join("left")).unwrap().trim().parse().unwrap();
        let started = Instant::now();
        let alive = || {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
            let state =
                stat.rsplit_once(')').and_then(|(_, rest)| rest.trim_start().chars().next());
            !matches!(state, None | Some('Z' | 'X'))
        };
        while alive() {
            if started.elapsed() > Duration::from_secs(5) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        true
    }

    #[test]
    fn a_program_dies_with_the_thread_that_spawned_it() {
        let dir = tempfile::tempdir().unwrap();
        let left = dir.path().join("left");
        let script = format!("echo $$ >{}; exec sleep 60", left.display());
        let mut child = std::thread::spawn(move || {
            let mut cmd = Command::new("/bin/sh");
            cmd.args(["-c", &script]);
            die_with_thread(&mut cmd);
            let child = cmd.spawn().unwrap();
            reprisebus::testbus::until("the program starts", || {
                std::fs::read_to_string(&left).is_ok_and(|s| s.ends_with('\n'))
            });
            child
        })
        .join()
        .unwrap();
        assert!(gone(dir.path()));
        let status = child.wait().unwrap();
        assert_eq!(status.signal(), Some(libc::SIGKILL));
    }

    #[test]
    fn a_program_that_hangs_is_killed_with_what_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let ran = run(&mut sh("sleep 60"), Duration::from_millis(200));
        assert!(matches!(ran, Err(Error::Timeout)), "{ran:?}");
        let left = dir.path().join("left");
        let script = format!("sleep 60 & echo $! >{}; wait", left.display());
        let up = || std::fs::read_to_string(&left).is_ok_and(|s| s.ends_with('\n'));
        // Past the program's own end, which would be Ok.
        let within = Duration::from_secs(600);
        let ran = run_until(&mut sh(&script), within, 1, &up, Duration::ZERO);
        assert!(matches!(ran, Err(Error::Timeout)), "told to stop: {ran:?}");
        assert!(gone(dir.path()));
    }

    #[test]
    fn a_program_ended_early_is_asked_first_and_killed_when_it_goes_on() {
        let dir = tempfile::tempdir().unwrap();
        let (up, left) = (dir.path().join("up"), dir.path().join("left"));
        let go = format!("touch {}; while :; do printf 0123456789; done", up.display());
        let polite = format!("trap 'echo asked >{}; exit 0' TERM; {go}", left.display());
        let deaf = format!("trap '' TERM; echo $$ >{}; {go}", left.display());
        let day = Duration::from_secs(86_400);
        for (script, max, ending) in [
            (&polite, u64::MAX, day),
            // Its next write would end it, were its pipe closed.
            (&polite, 16, day),
            (&deaf, u64::MAX, Duration::from_millis(200)),
        ] {
            let _ = (std::fs::remove_file(&up), std::fs::remove_file(&left));
            let ran = run_until(&mut sh(script), day, max, &|| up.exists(), ending);
            assert!(matches!(ran, Err(Error::TooMuch | Error::Timeout)), "{ran:?}");
            match script == &polite {
                true => assert_eq!(std::fs::read_to_string(&left).unwrap(), "asked\n", "{max}"),
                false => assert!(gone(dir.path())),
            }
        }
    }

    #[test]
    fn a_program_that_ends_is_read_and_what_it_left_is_killed() {
        let dir = tempfile::tempdir().unwrap();
        let script =
            format!("echo out; echo err >&2; sleep 60 & echo $! >{}/left", dir.path().display());
        let started = Instant::now();
        let ran = run(&mut sh(&script), CEILING).unwrap();
        assert!(ran.status.success());
        assert_eq!((ran.stdout.as_str(), ran.stderr.as_str()), ("out\n", "err\n"));
        assert!(
            started.elapsed() < CEILING / 2,
            "the readers do not wait on the pipes the leftover holds"
        );
        assert!(gone(dir.path()));
    }

    #[test]
    fn a_crash_is_its_status_and_a_missing_program_a_spawn_error() {
        // A 1-byte core limit skips the core dump handler, which can hold the exit past the
        // limit; a limit of 0 still runs it.
        let ran = run(
            &mut sh("prlimit --core=1 --pid $$; echo partial; kill -SEGV $$"),
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(ran.status.signal(), Some(libc::SIGSEGV));
        let mut missing = Command::new("/nonexistent/program");
        let ran = run(&mut missing, Duration::from_secs(5));
        assert!(matches!(ran, Err(Error::Spawn(_))), "{ran:?}");
    }

    #[test]
    fn a_program_that_writes_past_the_cap_is_killed_at_once() {
        let started = Instant::now();
        let ran = run_capped(&mut sh("yes; sleep 60"), CEILING, 64 * 1024);
        assert!(matches!(ran, Err(Error::TooMuch)), "{ran:?}");
        assert!(started.elapsed() < CEILING / 2);
        let ran = run_capped(&mut sh("printf 1234"), CEILING, 4).unwrap();
        assert_eq!(ran.stdout, "1234", "a program that writes just the cap is read");
    }

    fn streamed(
        cmd: &mut Command,
        within: Duration,
        stop: &AtomicBool,
        mut each: impl FnMut(&str) -> bool,
    ) -> Result<(), Error> {
        let due = Instant::now() + within;
        run_streamed(cmd, due, 1024, stop, |bytes| {
            each(std::str::from_utf8(bytes).unwrap()).then_some(due)
        })
    }

    #[test]
    fn a_streamed_run_keeps_one_deadline_while_it_answers_and_ends_once_answered() {
        let never = AtomicBool::new(false);
        let started = Instant::now();
        let script = r"while :; do printf a; sleep 0.2; done";
        let mut chunks = 0;
        let ran = streamed(&mut sh(script), Duration::from_secs(1), &never, |_| {
            chunks += 1;
            true
        });
        assert!(matches!(ran, Err(Error::Timeout)), "{ran:?}");
        assert!(chunks >= 2, "{chunks} chunks");
        assert!(started.elapsed() < CEILING / 2);
        let dir = tempfile::tempdir().unwrap();
        let script =
            format!("sleep 60 & echo $! >{}; printf done; wait", dir.path().join("left").display());
        let mut got = String::new();
        let ran = streamed(&mut sh(&script), CEILING, &never, |s| {
            got.push_str(s);
            got != "done"
        });
        assert!(ran.is_ok(), "{ran:?}");
        assert!(gone(dir.path()));
        let mut quiet = sh("true");
        quiet.stdout(std::process::Stdio::null());
        let started = Instant::now();
        let ran = streamed(&mut quiet, CEILING, &never, |_| true);
        assert!(ran.is_ok(), "{ran:?}");
        assert!(started.elapsed() < CEILING / 2, "no stdout to wait for");
    }

    #[test]
    fn a_streamed_run_past_its_byte_cap_or_told_to_stop_is_killed() {
        let never = AtomicBool::new(false);
        let started = Instant::now();
        let ran = streamed(&mut sh("yes"), CEILING, &never, |_| true);
        assert!(matches!(ran, Err(Error::TooMuch)), "{ran:?}");
        let stop = Arc::new(AtomicBool::new(false));
        let set = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            set.store(true, Ordering::Relaxed);
        });
        let ran = streamed(&mut sh("sleep 60"), CEILING, &stop, |_| true);
        assert!(ran.is_ok(), "{ran:?}");
        assert!(started.elapsed() < CEILING / 2);
    }

    #[test]
    fn children_that_do_not_end_hold_up_only_those_past_the_most_threads() {
        static WAITS: AtomicUsize = AtomicUsize::new(0);
        let reaped = |script: &str| {
            let mut cmd = sh(script);
            die_with_thread(&mut cmd);
            let child = cmd.spawn().unwrap();
            let pid = child.id() as libc::pid_t;
            reap_counted(child, &WAITS);
            ended(pid).is_none()
        };
        for _ in 0..LEFT_MAX {
            assert!(!reaped("exec sleep 600"));
        }
        assert!(reaped("sleep 0.3"), "waited for here");
    }
}
