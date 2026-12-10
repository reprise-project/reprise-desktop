//! End Process: a signal sent through a pidfd opened before the process's start time is checked,
//! so a pid reused since Task Manager read it is never hit. PID 1 and kernel threads are refused.

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;

use crate::proto::{Ended, Refusal, Signal};

/// `PF_KTHREAD` in `/proc/<pid>/stat`'s flags.
const KERNEL_THREAD: u64 = 0x0020_0000;

/// The flags and start time of a `/proc/<pid>/stat` line, whose name in parentheses may hold
/// spaces and parentheses itself, so the fields count from its last `)`.
pub fn parse_stat(s: &str) -> Option<(u64, u64)> {
    let f: Vec<&str> = s[s.rfind(')')? + 1..].split_whitespace().collect();
    Some((f.get(6)?.parse().ok()?, f.get(19)?.parse().ok()?))
}

/// Whether End Process may signal a process with `flags` that started at `start`, the
/// process the caller saw having started at `want`.
pub fn judge(pid: u32, flags: u64, start: u64, want: u64) -> Option<Ended> {
    if pid == 1 {
        Some(Ended::Refused(Refusal::Init))
    } else if start != want {
        Some(Ended::Gone)
    } else if flags & KERNEL_THREAD != 0 {
        Some(Ended::Refused(Refusal::KernelThread))
    } else {
        None
    }
}

fn pidfd_open(pid: u32) -> io::Result<OwnedFd> {
    // SAFETY: pidfd_open takes a pid and flags, no pointers.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the kernel just returned this descriptor, owned by nothing else.
    Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) })
}

fn pidfd_send_signal(fd: &OwnedFd, sig: i32) -> io::Result<()> {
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
        Err(io::Error::last_os_error())
    }
}

fn failed(e: io::Error) -> Ended {
    match e.raw_os_error() {
        Some(libc::ESRCH) | Some(libc::ENOENT) => Ended::Gone,
        Some(errno) => Ended::Failed(errno),
        None => Ended::Failed(libc::EIO),
    }
}

/// Sends `signal` to process `pid` under `root` (`/proc`) while it started at `start`.
pub fn end(root: &Path, pid: u32, start: u64, signal: Signal) -> Ended {
    if pid == 1 {
        return Ended::Refused(Refusal::Init);
    }
    let fd = match pidfd_open(pid) {
        Ok(fd) => fd,
        Err(e) => return failed(e),
    };
    // Read after the pidfd is open: a stat that still shows `start` names the process the pidfd
    // holds, since a pid is reused only once its process is gone.
    let Some(stat) = crate::procread::small_file(&root.join(pid.to_string()).join("stat")) else {
        return Ended::Gone;
    };
    let Some((flags, started)) = parse_stat(&stat) else {
        return Ended::Failed(libc::EIO);
    };
    if let Some(refused) = judge(pid, flags, started, start) {
        return refused;
    }
    match pidfd_send_signal(&fd, signal.number()) {
        Ok(()) => Ended::Sent,
        Err(e) => failed(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAT: &str = "4242 (Web (x) y) S 1 4242 4242 0 -1 4194560 \
        100 0 0 0 250 50 0 0 20 0 7 0 98765 123456789 3000";

    #[test]
    fn the_flags_and_start_read_past_a_name_with_parentheses() {
        assert_eq!(parse_stat(STAT), Some((4194560, 98765)));
        assert_eq!(parse_stat("12 (cut"), None);
    }

    #[test]
    fn init_kernel_threads_and_a_reused_pid_are_refused() {
        assert_eq!(judge(1, 0, 5, 5), Some(Ended::Refused(Refusal::Init)));
        assert_eq!(
            judge(2, KERNEL_THREAD, 5, 5),
            Some(Ended::Refused(Refusal::KernelThread))
        );
        assert_eq!(judge(300, 0, 6, 5), Some(Ended::Gone), "another start time");
        assert_eq!(judge(300, 4194560, 5, 5), None);
    }

    fn sleeper() -> (std::process::Child, u32, u64) {
        let child = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let pid = child.id();
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        (child, pid, parse_stat(&stat).unwrap().1)
    }

    #[test]
    fn a_process_is_signalled_through_its_pidfd_only_while_it_started_when_seen() {
        let proc = Path::new("/proc");
        let (mut child, pid, start) = sleeper();
        assert_eq!(end(proc, pid, start + 1, Signal::Term), Ended::Gone);
        assert!(
            child.try_wait().unwrap().is_none(),
            "a later start is left alone"
        );
        assert_eq!(end(proc, pid, start, Signal::Term), Ended::Sent);
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGTERM));
        assert_eq!(end(proc, pid, start, Signal::Kill), Ended::Gone, "reaped");
        assert_eq!(end(proc, 1, 0, Signal::Kill), Ended::Refused(Refusal::Init));
    }

    #[test]
    fn a_process_named_with_a_bad_byte_is_signalled() {
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::tempdir().unwrap();
        let prog = dir.path().join(std::ffi::OsStr::from_bytes(b"caf\xe9"));
        std::os::unix::fs::symlink("/usr/bin/sleep", &prog).unwrap();
        let mut child = std::process::Command::new(&prog).arg("60").spawn().unwrap();
        let pid = child.id();
        let stat = std::fs::read(format!("/proc/{pid}/stat")).unwrap();
        let start = parse_stat(&String::from_utf8_lossy(&stat)).unwrap().1;
        assert_eq!(
            end(Path::new("/proc"), pid, start, Signal::Term),
            Ended::Sent
        );
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGTERM));
    }

    #[test]
    fn a_kernel_thread_is_refused() {
        // kthreadd, where the test sees the host's processes.
        let Some((flags, start)) = std::fs::read_to_string("/proc/2/stat")
            .ok()
            .and_then(|s| parse_stat(&s))
            .filter(|(flags, _)| flags & KERNEL_THREAD != 0)
        else {
            eprintln!("skipped: no kernel thread in this pid namespace");
            return;
        };
        assert_ne!(flags, 0);
        assert_eq!(
            end(Path::new("/proc"), 2, start, Signal::Kill),
            Ended::Refused(Refusal::KernelThread)
        );
    }

    #[test]
    fn a_thread_other_than_its_processs_first_fails_unsignalled() {
        let (tid_tx, tid_rx) = std::sync::mpsc::channel();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        let thread = std::thread::spawn(move || {
            // SAFETY: gettid has no preconditions.
            tid_tx.send(unsafe { libc::gettid() } as u32).unwrap();
            let _ = stop_rx.recv();
        });
        let tid = tid_rx.recv().unwrap();
        let stat = std::fs::read_to_string(format!("/proc/{tid}/stat")).unwrap();
        let start = parse_stat(&stat).unwrap().1;
        // A TERM sent to the thread would end this test process. pidfd_open refuses the tid
        // with ENOENT, or EINVAL on older kernels.
        let ended = end(Path::new("/proc"), tid, start, Signal::Term);
        assert!(
            matches!(ended, Ended::Gone | Ended::Failed(libc::EINVAL)),
            "{ended:?}"
        );
        stop_tx.send(()).unwrap();
        thread.join().unwrap();
    }
}
