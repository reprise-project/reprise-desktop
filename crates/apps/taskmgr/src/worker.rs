//! The thread that samples: a [`Snapshot`] every interval while one is set, posted to the event
//! loop, and what End Task and End Process send: window closes and signals.

use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

use crate::sample::{Sampler, Snapshot};
use crate::scopes;
use reprisebus::tray::WindowAct;

pub enum Cmd {
    /// Sample every this long, or (None) not at all.
    Every(Option<Duration>),
    /// Sample at once.
    Now,
    /// Read each process's storage I/O, for the Disk column.
    Disk(bool),
    /// Read each process's GPU clients, for the GPU column.
    Gpu(bool),
    /// Read the user's processes' swap, for the Applications page.
    Programs(bool),
    /// Read these processes for their details sheets.
    Watch(Vec<crate::sample::Watch>),
    /// Read the sockets, for the Networking page and the socket columns; turning it on samples
    /// at once, also while paused.
    Net(bool),
    /// Read through this details helper, or (None) let the running one go.
    Helper(Option<crate::elevated::Helper>),
}

pub struct Handle {
    pub tx: Sender<Cmd>,
    pub rx: Receiver<Snapshot>,
}

/// Starts the sampler, paused until the first [`Cmd::Every`]. `wake` runs after each snapshot.
pub fn spawn(mut sampler: Sampler, wake: impl Fn() + Send + 'static) -> Handle {
    let (tx, cmds) = channel::<Cmd>();
    let (out, rx) = channel();
    std::thread::spawn(move || {
        let mut every: Option<Duration> = None;
        loop {
            let got = match every {
                Some(d) => cmds.recv_timeout(d),
                None => cmds.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match got {
                Ok(Cmd::Every(d)) => {
                    let resumed = every.is_none() && d.is_some();
                    every = d;
                    if !resumed {
                        continue;
                    }
                }
                Ok(Cmd::Disk(on)) => {
                    sampler.disk = on;
                    continue;
                }
                Ok(Cmd::Programs(on)) => {
                    sampler.programs = on;
                    continue;
                }
                Ok(Cmd::Watch(keys)) => {
                    sampler.watch = keys;
                    continue;
                }
                Ok(Cmd::Net(on)) => {
                    let started = on && !sampler.net;
                    sampler.net = on;
                    if !started {
                        continue;
                    }
                }
                Ok(Cmd::Helper(h)) => {
                    sampler.elevated.set_helper(h);
                    continue;
                }
                Ok(Cmd::Gpu(on)) => {
                    if let Some(d) = sampler.devices.as_mut() {
                        d.proc_gpu = on;
                    }
                    continue;
                }
                Ok(Cmd::Now) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if out.send(sampler.sample()).is_err() {
                return;
            }
            wake();
        }
    });
    Handle { tx, rx }
}

/// Sends `sig` to every process of scope `unit` through the user manager, off the event loop.
pub fn kill_scope(unit: String, sig: i32) {
    std::thread::spawn(move || {
        if let Err(e) = signal_scope(&unit, sig) {
            log::warn!("signal {sig} to {unit}: {e}");
        }
    });
}

fn signal_scope(unit: &str, sig: i32) -> Result<(), String> {
    let conn = reprisebus::session().map_err(|e| e.to_string())?;
    reprisebus::wait(conn.call_method(
        Some("org.freedesktop.systemd1"),
        "/org/freedesktop/systemd1",
        Some("org.freedesktop.systemd1.Manager"),
        "KillUnit",
        &(unit, "all", sig),
    ))
    .map(drop)
    .map_err(|e| e.to_string())
}

/// Runs `act` on the one thread that sends window acts, after every act sent before it, so the
/// compositor gets them in the order they were clicked.
fn in_order(act: impl FnOnce() + Send + 'static) {
    type Act = Box<dyn FnOnce() + Send>;
    static ACTS: OnceLock<Sender<Act>> = OnceLock::new();
    let tx = ACTS.get_or_init(|| {
        let (tx, rx) = channel::<Act>();
        std::thread::spawn(move || {
            for act in rx {
                // One act that panics leaves the acts behind it to run.
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(act));
            }
        });
        tx
    });
    let _ = tx.send(Box::new(act));
}

/// Told when no word came on the windows [`end_task`] asked to close, and nothing was signalled.
pub type Unheard = Box<dyn FnOnce() + Send>;

/// End Task off the event loop, in order with the other window acts: [`end_gently`] with the
/// windows of the processes scope `unit` holds by then, which only a `signal` lets it SIGTERM.
pub fn end_task(unit: String, signal: bool, unheard: Unheard) {
    in_order(move || {
        let close = || {
            let Some(pids) = scopes::pids(&scopes::own_slice(), &unit) else {
                log::info!("End Task {unit}: its processes cannot be read");
                return None;
            };
            match reprisebus::tray::close_windows(&pids) {
                Ok(asked) => Some(asked),
                // The compositor may still close them once it gets to the call.
                Err(e) if reprisebus::error::timed_out(&e) => {
                    log::warn!("End Task {unit}: no answer about its windows: {e}");
                    None
                }
                Err(e) => {
                    log::warn!("End Task {unit}: windows not closed: {e}");
                    Some(0)
                }
            }
        };
        let term = || {
            if !signal {
                log::info!("End Task {unit}: a helper showing no window is left running");
                return;
            }
            if let Err(e) = signal_scope(&unit, libc::SIGTERM) {
                log::debug!("End Task {unit}: {e}");
            }
        };
        end_gently(close, term, unheard);
    });
}

/// New Task... off the event loop, in order with the window acts: the compositor's Create New
/// Task box.
pub fn new_task() {
    in_order(|| {
        if let Err(e) = reprisebus::tray::show_run() {
            log::warn!("New Task: no Run box: {e}");
        }
    });
}

/// Switch To, Minimize, Maximize or End Task on one window off the event loop, in the order they
/// were clicked, by the compositor's id for it, since two windows may share an app id and a title.
pub fn on_window(w: reprisebus::tray::AppWindow, act: WindowAct) {
    in_order(move || match reprisebus::tray::window_act(w.id, act) {
        Ok(true) => {}
        Ok(false) => log::info!("{act:?}: window {} of {} is gone", w.id, w.app_id),
        Err(e) => log::warn!("{act:?} {}: {e}", w.app_id),
    });
}

/// Takes the mapped windows' ids, or None when the compositor cannot say.
pub type GotWindows = Box<dyn FnOnce(Option<Vec<u64>>) + Send>;

/// Reads the mapped windows' ids off the event loop, after every window act sent before it and
/// before any sent after, and hands them to `got`.
pub fn mapped_windows(got: GotWindows) {
    in_order(move || {
        let ids = reprisebus::tray::windows_by_app()
            .inspect_err(|e| log::info!("End Task: no window list: {e}"))
            .ok()
            .map(|ws| ws.iter().map(|w| w.id).collect());
        got(ids);
    });
}

/// Asks a program's windows to close (`close` returns how many it asked, None when that is not
/// known) and runs `term` only when it showed none, so a tray program whose prompt closed keeps
/// running. When it is not known, one may be asking to save, and `unheard` runs instead.
pub fn end_gently(
    close: impl FnOnce() -> Option<u32>,
    term: impl FnOnce(),
    unheard: impl FnOnce(),
) {
    match close() {
        Some(0) => term(),
        Some(_) => {}
        None => unheard(),
    }
}

/// Asks `tx`'s sampler for a snapshot once `delay` is up, whatever its interval.
pub fn sample_after(tx: Sender<Cmd>, delay: Duration) {
    std::thread::spawn(move || {
        std::thread::sleep(delay);
        let _ = tx.send(Cmd::Now);
    });
}

/// A pidfd for `pid` while `/proc` still shows it started at `start`; a pid reused since is refused.
pub fn open_process(pid: i32, start: u64) -> std::io::Result<OwnedFd> {
    let gone = || std::io::Error::from_raw_os_error(libc::ESRCH);
    let fd = reprisebus::pidfd::open(u32::try_from(pid).map_err(|_| gone())?)?;
    match crate::procfs::read_stat(std::path::Path::new(&format!("/proc/{pid}/stat")))? {
        Some(s) if s.start == start => Ok(fd),
        _ => Err(gone()),
    }
}

/// Whether process `pid` runs in a service unit ([`scopes::is_service`]); false once it
/// has ended.
pub fn in_service(pid: i32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/cgroup")).is_ok_and(|cg| scopes::is_service(&cg))
}

/// The program file process `pid` runs ([`crate::procfs::program_file`]): None for another user's
/// process or one whose file was deleted.
pub fn exe_of(pid: i32) -> Option<std::path::PathBuf> {
    crate::procfs::program_file(std::fs::read_link(format!("/proc/{pid}/exe")).ok()?)
}

/// Sends `sig` to each of `procs` (a pid and its pidfd) off the event loop, after every window act
/// and window read sent before it.
pub fn signal_in_order(procs: Vec<(i32, OwnedFd)>, sig: i32) {
    in_order(move || {
        for (pid, fd) in &procs {
            if let Err(e) = signal(fd, sig) {
                log::info!("signal {sig} to {pid}: {e}");
            }
        }
    });
}

/// Sends `sig` to the process `fd` names; ESRCH once it has ended.
pub fn signal(fd: &OwnedFd, sig: i32) -> std::io::Result<()> {
    // SAFETY: pidfd_send_signal takes an open fd, a signal, a null siginfo and no flags.
    let r = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            fd.as_raw_fd(),
            sig,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    };
    if r == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn a_processs_program_file_comes_from_its_exe_link() {
        let me = i32::try_from(std::process::id()).unwrap();
        assert_eq!(exe_of(me), Some(std::env::current_exe().unwrap()));
        assert_eq!(exe_of(0), None);
    }

    /// Runs [`end_gently`] with `closed` windows asked; whether it signalled, and whether it told
    /// that no word came.
    fn gently(closed: Option<u32>) -> (bool, bool) {
        let (termed, unheard) = (std::cell::Cell::new(false), std::cell::Cell::new(false));
        end_gently(|| closed, || termed.set(true), || unheard.set(true));
        (termed.get(), unheard.get())
    }

    #[test]
    fn a_process_is_signalled_only_as_the_one_the_box_was_opened_for() {
        let mut child = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let pid = child.id() as i32;
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        let start = crate::procfs::parse_stat(&stat).unwrap().start;
        assert!(
            open_process(pid, start + 1).is_err(),
            "another start is another process"
        );
        let fd = open_process(pid, start).unwrap();
        signal(&fd, libc::SIGTERM).unwrap();
        let status = child.wait().unwrap();
        assert_eq!(
            std::os::unix::process::ExitStatusExt::signal(&status),
            Some(libc::SIGTERM)
        );
        let gone = signal(&fd, libc::SIGTERM).unwrap_err();
        assert_eq!(
            gone.raw_os_error(),
            Some(libc::ESRCH),
            "a reaped process takes no signal"
        );
    }

    #[test]
    fn a_process_named_with_a_bad_byte_can_be_ended() {
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::tempdir().unwrap();
        let prog = dir.path().join(std::ffi::OsStr::from_bytes(b"caf\xe9"));
        std::os::unix::fs::symlink("/usr/bin/sleep", &prog).unwrap();
        let mut child = std::process::Command::new(&prog).arg("60").spawn().unwrap();
        let pid = child.id() as i32;
        // spawn returns before the child's exec; until then comm is the test thread's name.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let stat = loop {
            let raw = std::fs::read(format!("/proc/{pid}/stat")).unwrap();
            let stat = crate::procfs::parse_stat(&crate::procfs::stat_text(&raw)).unwrap();
            if stat.comm == "caf\u{FFFD}" || std::time::Instant::now() > deadline {
                break stat;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(stat.comm, "caf\u{FFFD}");
        let fd = open_process(pid, stat.start).unwrap();
        signal(&fd, libc::SIGTERM).unwrap();
        let status = child.wait().unwrap();
        assert_eq!(
            std::os::unix::process::ExitStatusExt::signal(&status),
            Some(libc::SIGTERM)
        );
    }

    #[test]
    fn a_wait_asks_for_a_sample_once_it_is_up() {
        let (tx, rx) = channel();
        sample_after(tx, Duration::ZERO);
        let got = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(got, Cmd::Now));
    }

    #[test]
    fn window_acts_run_in_the_order_they_were_sent_when_the_first_is_slow() {
        let (tx, rx) = channel();
        let first = tx.clone();
        in_order(move || {
            std::thread::sleep(Duration::from_millis(100));
            let _ = first.send(1);
        });
        in_order(|| panic!("an act that panics"));
        in_order(move || {
            let _ = tx.send(2);
        });
        let got: Vec<i32> = (0..2)
            .map(|_| rx.recv_timeout(Duration::from_secs(5)).unwrap())
            .collect();
        assert_eq!(got, [1, 2]);
    }

    #[test]
    fn end_task_signals_a_program_only_when_it_shows_no_window() {
        assert_eq!(gently(Some(0)), (true, false), "no window: signalled");
        assert_eq!(
            gently(Some(2)),
            (false, false),
            "windows asked to close: the program is left running, as a tray program stays"
        );
        assert_eq!(
            gently(None),
            (false, true),
            "no word on its windows: one may be asking to save"
        );
    }

    #[test]
    fn turning_the_socket_reading_on_samples_at_once_while_paused() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("stat"), "cpu 1 0 0 1 0 0 0 0\n").unwrap();
        let h = spawn(Sampler::new(root.path(), None, HashMap::new()), || {});
        h.tx.send(Cmd::Net(true)).unwrap();
        let got = h.rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(got.net.is_some());
        h.tx.send(Cmd::Net(true)).unwrap();
        h.tx.send(Cmd::Net(false)).unwrap();
        assert!(
            h.rx.recv_timeout(Duration::from_millis(100)).is_err(),
            "only a reading turning on samples"
        );
    }

    #[test]
    fn the_sampler_waits_for_an_interval_and_samples_on_ask() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("stat"), "cpu 1 0 0 1 0 0 0 0\n").unwrap();
        let s = Sampler::new(root.path(), None, HashMap::new());
        let h = spawn(s, || {});
        assert!(
            h.rx.recv_timeout(Duration::from_millis(100)).is_err(),
            "paused at start"
        );
        h.tx.send(Cmd::Every(Some(Duration::from_millis(20))))
            .unwrap();
        assert!(
            h.rx.recv_timeout(Duration::from_secs(2)).is_ok(),
            "resuming samples at once"
        );
        assert!(
            h.rx.recv_timeout(Duration::from_secs(2)).is_ok(),
            "and again each interval"
        );
        h.tx.send(Cmd::Every(None)).unwrap();
        while h.rx.recv_timeout(Duration::from_millis(100)).is_ok() {}
        h.tx.send(Cmd::Now).unwrap();
        assert!(
            h.rx.recv_timeout(Duration::from_secs(2)).is_ok(),
            "Refresh Now while paused"
        );
    }
}
