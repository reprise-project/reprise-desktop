//! Task Manager's side of reprise-taskmgr-helper, the root helper behind File > Show details for
//! all processes and End Process on another user's process. [`Reader`] is the one place a page
//! asks for what `/proc` hides from the user: it reads `/proc` itself first, and asks the helper
//! where that is denied while the helper runs.

use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

pub use reprise_taskmgr_helper::privs::Run;
use reprise_taskmgr_helper::privs::Target;
use reprise_taskmgr_helper::proto::{self, Ended, FactsReply, Fields, GREETING, Request, Signal};

use crate::procfs::{self, IoBytes};

const PKEXEC: &str = "/usr/bin/pkexec";

/// How long a stopped helper has to exit before pkexec is killed and the helper left to exit
/// on its own.
const STOP_WAIT: Duration = Duration::from_secs(2);

/// How long the helper may go silent mid-reply before it is let go: longer than its own
/// watchdog, so a helper stalled in the kernel has ended itself by then.
const REPLY_WAIT: Duration =
    Duration::from_secs(reprise_taskmgr_helper::serve::REQUEST_LIMIT.as_secs() + 2);

/// The groups whose members polkit asks for their own password: `wheel` on Arch, `sudo` and the
/// legacy `admin` on Ubuntu.
const ADMIN_GROUPS: [&str; 3] = ["wheel", "sudo", "admin"];

/// Why the helper did not start.
#[derive(Debug)]
pub enum Failure {
    Dismissed,
    NotAllowed,
    Other(String),
}

/// A running helper, spoken to over one end of a socket pair whose other end is its stdin and
/// stdout. A socket, unlike a pipe, cannot be reopened through `/proc/<pid>/fd`, so no other
/// process of the user can write requests to the helper or keep it running. Dropping it shuts
/// the socket, on which the helper exits.
pub struct Helper {
    conn: UnixStream,
    child: Option<Child>,
}

/// Runs `program` with one end of a new socket pair as its stdin and stdout, and returns the
/// other end. Both ends are close-on-exec; the child's copies on 0 and 1 are not. Its stderr is
/// /dev/null: Task Manager's may be a pipe another process can fill, which would block a root
/// helper's error message.
fn launch<S: AsRef<std::ffi::OsStr>>(program: &str, args: &[S]) -> io::Result<(UnixStream, Child)> {
    let (ours, theirs) = UnixStream::pair()?;
    let theirs = OwnedFd::from(theirs);
    let child = Command::new(program)
        .args(args)
        .stdin(Stdio::from(theirs.try_clone()?))
        .stdout(Stdio::from(theirs))
        .stderr(Stdio::null())
        .spawn()?;
    Ok((ours, child))
}

impl Helper {
    /// Starts the helper for `run` through pkexec; blocks until the password prompt is answered.
    pub fn start(run: Run) -> Result<Helper, Failure> {
        let mut args = vec![reprise_taskmgr_helper::PATH.to_string()];
        args.extend(run.args());
        let (conn, mut child) =
            launch(PKEXEC, &args).map_err(|e| Failure::Other(format!("{PKEXEC}: {e}")))?;
        match Helper::over(conn) {
            Ok(mut h) => {
                h.child = Some(child);
                Ok(h)
            }
            Err(e) => match child.wait().map(|s| s.code()) {
                // pkexec's 126: the prompt dismissed; 127: not authorized, or pkexec failed.
                Ok(Some(126)) => Err(Failure::Dismissed),
                Ok(Some(127)) => Err(Failure::NotAllowed),
                Ok(code) => Err(Failure::Other(format!("helper ended ({code:?}): {e}"))),
                Err(e) => Err(Failure::Other(e.to_string())),
            },
        }
    }

    /// The helper speaking over `conn`, once it greeted. The greeting waits on the password
    /// prompt, so only the replies after it are timed ([`REPLY_WAIT`]).
    pub fn over(conn: UnixStream) -> io::Result<Helper> {
        let mut hello = [0u8; GREETING.len()];
        (&conn).read_exact(&mut hello)?;
        if hello != GREETING {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "not the helper of this build",
            ));
        }
        conn.set_read_timeout(Some(REPLY_WAIT))?;
        conn.set_write_timeout(Some(REPLY_WAIT))?;
        Ok(Helper { conn, child: None })
    }

    fn ask(&mut self, r: Request) -> io::Result<Vec<u8>> {
        (&self.conn).write_all(&r.encode())?;
        proto::read_reply(&mut &self.conn)
    }

    /// Ends the helper's input and waits up to `wait` for it to exit. Past that, pkexec is
    /// killed if it still runs as the user, and the helper is reaped on a thread of its own,
    /// so a stop never blocks for longer.
    fn stop(&mut self, wait: Duration) {
        let _ = self.conn.shutdown(std::net::Shutdown::Write);
        let Some(mut child) = self.child.take() else {
            return;
        };
        if !exits_within(&child, wait) {
            log::warn!("the details helper did not exit when asked to");
            let _ = child.kill();
            std::thread::spawn(move || child.wait());
            return;
        }
        let _ = child.wait();
    }

    pub fn facts(&mut self, pid: i32, fields: Fields) -> io::Result<FactsReply> {
        let pid = u32::try_from(pid).map_err(|_| io::ErrorKind::InvalidInput)?;
        FactsReply::decode(&self.ask(Request::Facts { pid, fields })?)
    }

    /// The one reply of a helper started for `--end-process`.
    pub fn ended(&mut self) -> io::Result<Ended> {
        Ended::decode(&proto::read_reply(&mut &self.conn)?)
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        self.stop(STOP_WAIT);
    }
}

/// Whether `child` exits within `wait`, watched through a pidfd; false when none can be opened.
fn exits_within(child: &Child, wait: Duration) -> bool {
    // SAFETY: pidfd_open takes a pid and flags, no pointers. The child is not reaped yet, so its
    // pid names it.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, child.id() as libc::pid_t, 0) };
    let Ok(fd) = i32::try_from(fd) else {
        return false;
    };
    if fd < 0 {
        return false;
    }
    // SAFETY: the kernel just returned this descriptor, owned by nothing else.
    let pidfd = unsafe { <OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(fd) };
    let mut p = libc::pollfd {
        fd: pidfd.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let ms = libc::c_int::try_from(wait.as_millis()).unwrap_or(libc::c_int::MAX);
    loop {
        // SAFETY: `p` is one live pollfd.
        match unsafe { libc::poll(&mut p, 1, ms) } {
            -1 if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => {}
            n => return n == 1,
        }
    }
}

/// Reads process facts from `/proc`, and through the helper while one runs.
pub struct Reader {
    root: PathBuf,
    helper: Option<Helper>,
    /// The helper failed since [`Reader::take_lost`] was last asked.
    lost: bool,
}

impl Reader {
    pub fn new(root: &Path) -> Reader {
        Reader {
            root: root.to_path_buf(),
            helper: None,
            lost: false,
        }
    }

    pub fn set_helper(&mut self, h: Option<Helper>) {
        self.helper = h;
    }

    /// Whether the helper failed, and was let go, since the last ask.
    pub fn take_lost(&mut self) -> bool {
        std::mem::take(&mut self.lost)
    }

    fn facts(&mut self, pid: i32, fields: Fields) -> Option<proto::Facts> {
        let h = self.helper.as_mut()?;
        match h.facts(pid, fields) {
            Ok(FactsReply::Found(f)) => Some(*f),
            Ok(FactsReply::Gone) => None,
            Err(e) => {
                log::warn!("the details helper failed: {e}");
                if let Some(mut h) = self.helper.take() {
                    h.stop(Duration::ZERO);
                }
                self.lost = true;
                None
            }
        }
    }

    /// [`procfs::read_io`], or the helper's where that is denied.
    pub fn io(&mut self, pid: i32) -> Option<IoBytes> {
        procfs::read_io(&self.root, pid).or_else(|| {
            let io = self.facts(pid, Fields::IO)?.io?;
            Some(IoBytes {
                read: io.read_bytes,
                write: io.write_bytes,
            })
        })
    }
}

/// Sends `sig` to each of `procs` (a pid and its start time) off the event loop, one helper and
/// one password prompt per process, one after another. A dismissed prompt ends the rest.
pub fn end_all(procs: Vec<(i32, u64)>, sig: i32) {
    let Some(signal) = Signal::of(sig) else {
        return;
    };
    std::thread::spawn(move || {
        for (pid, start) in procs {
            let Some(pid) = u32::try_from(pid).ok().filter(|&p| p > 1) else {
                continue;
            };
            let run = Run::End(Target { pid, start, signal });
            match Helper::start(run).map(|mut h| h.ended()) {
                Ok(Ok(Ended::Sent)) => log::info!("End Process {pid}: sent {}", signal.arg()),
                Ok(Ok(e)) => log::info!("End Process {pid}: {e:?}"),
                Ok(Err(e)) => log::warn!("End Process {pid}: {e}"),
                Err(Failure::Dismissed) => {
                    log::info!("End Process {pid}: the prompt was dismissed; the rest are left");
                    return;
                }
                Err(e) => log::info!("End Process {pid}: no helper: {e:?}"),
            }
        }
    });
}

/// Whether the user is an administrator to polkit, which offers them the helper.
pub fn is_admin() -> bool {
    let mut gids = vec![0 as libc::gid_t; 256];
    // SAFETY: getgroups writes at most `gids.len()` entries into `gids`.
    let n = unsafe { libc::getgroups(gids.len() as libc::c_int, gids.as_mut_ptr()) };
    let Ok(n) = usize::try_from(n) else {
        return false;
    };
    gids.truncate(n);
    // SAFETY: getegid has no failure case.
    gids.push(unsafe { libc::getegid() });
    ADMIN_GROUPS
        .iter()
        .filter_map(|name| group_id(name))
        .any(|g| gids.contains(&g))
}

fn group_id(name: &str) -> Option<libc::gid_t> {
    let name = std::ffi::CString::new(name).ok()?;
    let mut buf = vec![0u8; 16 << 10];
    // SAFETY: `libc::group` is a plain C struct; all zeroes is a valid value.
    let mut grp: libc::group = unsafe { std::mem::zeroed() };
    let mut found: *mut libc::group = std::ptr::null_mut();
    // SAFETY: getgrnam_r writes only through the pointers passed, which point at live locals.
    let rc = unsafe {
        libc::getgrnam_r(
            name.as_ptr(),
            &mut grp,
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut found,
        )
    };
    (rc == 0 && !found.is_null()).then_some(grp.gr_gid)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::time::Instant;

    /// A helper served on a thread from a `/proc` at `root`, as the real one serves.
    pub(crate) fn served(root: &Path) -> Helper {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let root = root.to_path_buf();
        std::thread::spawn(move || {
            let mut out = theirs.try_clone().unwrap();
            out.write_all(&GREETING).unwrap();
            let mut input = theirs;
            let _ = reprise_taskmgr_helper::serve::serve(&root, &mut input, &mut out, |_| Ok(()));
        });
        Helper::over(ours).unwrap()
    }

    #[test]
    fn io_denied_to_the_user_comes_from_the_helper_and_a_failed_one_is_let_go() {
        let ours = tempfile::tempdir().unwrap();
        let roots = tempfile::tempdir().unwrap();
        for dir in [ours.path(), roots.path()] {
            std::fs::create_dir_all(dir.join("5")).unwrap();
            std::fs::create_dir_all(dir.join("9")).unwrap();
        }
        let io = |r, w| format!("read_bytes: {r}\nwrite_bytes: {w}\n");
        std::fs::write(ours.path().join("5/io"), io(1, 2)).unwrap();
        std::fs::write(roots.path().join("9/io"), io(4096, 8192)).unwrap();
        let mut r = Reader::new(ours.path());
        assert_eq!(r.io(9), None, "no helper, no root's process");
        r.set_helper(Some(served(roots.path())));
        assert_eq!(r.io(5), Some(IoBytes { read: 1, write: 2 }));
        let root = Some(IoBytes {
            read: 4096,
            write: 8192,
        });
        assert_eq!(r.io(9), root);
        assert!(!r.take_lost());
        let (ours_end, theirs) = UnixStream::pair().unwrap();
        let mut hello = theirs.try_clone().unwrap();
        hello.write_all(&GREETING).unwrap();
        drop((hello, theirs));
        r.set_helper(Some(Helper::over(ours_end).unwrap()));
        assert_eq!(r.io(9), None);
        assert!(r.take_lost(), "a helper that went away is reported once");
        assert!(!r.take_lost());
    }

    #[test]
    fn a_helper_that_stops_answering_is_let_go_and_reaped_without_waiting_on_it() {
        let empty = tempfile::tempdir().unwrap();
        let greeted = served(empty.path());
        assert_eq!(greeted.conn.read_timeout().unwrap(), Some(REPLY_WAIT));
        assert_eq!(greeted.conn.write_timeout().unwrap(), Some(REPLY_WAIT));
        let (conn, child) = launch("sleep", &["60"]).unwrap();
        let proc = PathBuf::from(format!("/proc/{}", child.id()));
        conn.set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let h = Helper {
            conn,
            child: Some(child),
        };
        let mut r = Reader::new(empty.path());
        r.set_helper(Some(h));
        let t = Instant::now();
        assert_eq!(r.io(9), None);
        assert!(t.elapsed() < STOP_WAIT, "{:?}", t.elapsed());
        assert!(r.take_lost(), "a silent helper counts as lost");
        assert!(r.helper.is_none());
        let deadline = Instant::now() + Duration::from_secs(10);
        while proc.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!proc.exists(), "it was killed and reaped");
    }

    #[test]
    fn no_other_process_can_reopen_the_helpers_socket_and_a_stop_ends_its_input() {
        let (conn, mut child) = launch::<&str>("cat", &[]).unwrap();
        let ours = format!("/proc/{}/fd/{}", std::process::id(), conn.as_raw_fd());
        let other = Command::new("sh")
            .args(["-c", "exec 3<>\"$0\"", &ours])
            .env("LC_ALL", "C")
            .output()
            .unwrap();
        assert!(!other.status.success());
        let why = String::from_utf8_lossy(&other.stderr);
        assert!(why.contains("No such device or address"), "{why}");
        for write in [false, true] {
            let e = (std::fs::OpenOptions::new().read(!write).write(write))
                .open(&ours)
                .unwrap_err();
            assert_eq!(e.raw_os_error(), Some(libc::ENXIO), "write {write}");
        }
        for fd in [0, 1] {
            let t = std::fs::read_link(format!("/proc/{}/fd/{fd}", child.id())).unwrap();
            assert!(
                t.to_string_lossy().starts_with("socket:["),
                "fd {fd}: {t:?}"
            );
        }
        (&conn).write_all(b"ping").unwrap();
        let mut back = [0; 4];
        (&conn).read_exact(&mut back).unwrap();
        assert_eq!(&back, b"ping");
        conn.shutdown(std::net::Shutdown::Write).unwrap();
        assert!(
            exits_within(&child, Duration::from_secs(10)),
            "its input ended"
        );
        assert!(child.wait().unwrap().success());
    }

    #[test]
    fn a_helper_that_does_not_exit_never_holds_up_its_stop() {
        let (conn, child) = launch("sleep", &["60"]).unwrap();
        let proc = PathBuf::from(format!("/proc/{}", child.id()));
        let mut h = Helper {
            conn,
            child: Some(child),
        };
        let t = Instant::now();
        h.stop(Duration::from_millis(100));
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
        drop(h);
        let deadline = Instant::now() + Duration::from_secs(10);
        while proc.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!proc.exists(), "it was killed and reaped");
    }
}
