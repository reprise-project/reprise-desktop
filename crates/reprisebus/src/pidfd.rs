//! Process file descriptors (by pid, or a socket peer's), the pid one names, a signal through one,
//! a socket peer's pid, and a process's environment.

use std::io;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};

pub fn open(pid: u32) -> io::Result<OwnedFd> {
    let pid =
        libc::pid_t::try_from(pid).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    // SAFETY: pidfd_open takes a pid and flags, no pointers.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    owned(fd)
}

/// The pidfd of the process that connected `socket`'s peer end (`SO_PEERPIDFD`).
pub fn peer(socket: &impl AsRawFd) -> io::Result<OwnedFd> {
    let mut fd: libc::c_int = -1;
    let mut len = size_of::<libc::c_int>() as libc::socklen_t;
    // SAFETY: getsockopt writes at most `len` bytes into `fd`.
    let r = unsafe {
        libc::getsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERPIDFD,
            (&raw mut fd).cast(),
            &mut len,
        )
    };
    if r < 0 {
        return Err(io::Error::last_os_error());
    }
    if len as usize != size_of::<libc::c_int>() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    owned(fd.into())
}

/// The pid of the process that connected `socket`'s peer end (`SO_PEERCRED`).
pub fn peer_pid(socket: &impl AsRawFd) -> io::Result<u32> {
    let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: getsockopt writes at most `len` bytes into `cred`.
    let r = unsafe {
        libc::getsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut cred).cast(),
            &mut len,
        )
    };
    if r < 0 {
        return Err(io::Error::last_os_error());
    }
    u32::try_from(cred.pid).map_err(|_| io::ErrorKind::InvalidData.into())
}

fn owned(fd: libc::c_long) -> io::Result<OwnedFd> {
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let fd = i32::try_from(fd).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
    // SAFETY: `fd` is a descriptor the kernel just returned; nothing else owns it.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// The pid `fd` refers to, from its fdinfo; `None` once the process is gone or when it lives
/// in another pid namespace.
pub fn pid_of(fd: &impl AsFd) -> io::Result<Option<u32>> {
    let fd = fd.as_fd().as_raw_fd();
    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{fd}"))?;
    let pid =
        (info.lines()).find_map(|l| l.strip_prefix("Pid:")).ok_or(io::ErrorKind::InvalidData)?;
    let pid: i64 = pid.trim().parse().map_err(|_| io::ErrorKind::InvalidData)?;
    Ok(u32::try_from(pid).ok().filter(|&p| p > 0))
}

/// `sig` to the process `fd` names, 0 only asking for it; ESRCH once it was reaped.
pub fn signal(fd: &impl AsFd, sig: libc::c_int) -> io::Result<()> {
    let info = std::ptr::null::<libc::siginfo_t>();
    // SAFETY: a null siginfo is allowed and sends the signal as kill(2) would.
    let r =
        unsafe { libc::syscall(libc::SYS_pidfd_send_signal, fd.as_fd().as_raw_fd(), sig, info, 0) };
    if r == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// `key` in the environment process `pid` started with; None also when that can't be read.
pub fn started_with(pid: u32, key: &str) -> Option<String> {
    environ_value(&std::fs::read(format!("/proc/{pid}/environ")).ok()?, key)
}

/// `environ` is a `/proc/<pid>/environ`.
pub fn environ_value(environ: &[u8], key: &str) -> Option<String> {
    environ.split(|&b| b == 0).find_map(|entry| {
        let rest = entry.strip_prefix(key.as_bytes())?.strip_prefix(b"=")?;
        Some(String::from_utf8_lossy(rest).into_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_variable_is_found_by_its_whole_name() {
        let environ = b"HOME=/home/u\0XDG_CURRENT_DESKTOP_X=1\0XDG_CURRENT_DESKTOP=reprise\0";
        assert_eq!(environ_value(environ, "XDG_CURRENT_DESKTOP"), Some("reprise".into()));
        assert_eq!(environ_value(environ, "XDG_SESSION_TYPE"), None);
    }

    #[test]
    fn a_socket_peers_pidfd_names_its_process() {
        let (a, _b) = std::os::unix::net::UnixStream::pair().unwrap();
        let fd = peer(&a).unwrap();
        assert_eq!(pid_of(&fd).unwrap(), Some(std::process::id()));
        assert_eq!(peer_pid(&a).unwrap(), std::process::id());
    }

    #[test]
    fn a_reaped_process_has_no_pid_and_takes_no_signal() {
        use std::os::unix::process::ExitStatusExt;
        let mut child = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let fd = open(child.id()).unwrap();
        assert_eq!(pid_of(&fd).unwrap(), Some(child.id()));
        signal(&fd, libc::SIGINT).unwrap();
        assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGINT));
        assert_eq!(pid_of(&fd).unwrap(), None);
        assert_eq!(signal(&fd, libc::SIGINT).unwrap_err().raw_os_error(), Some(libc::ESRCH));
    }
}
