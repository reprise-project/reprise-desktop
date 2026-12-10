//! The X11 display held for Xwayland from login to the end of the session:
//! its lock file and its abstract and path sockets. Each Xwayland spawn
//! listens on the sockets (`-listenfd`); none takes the lock or binds a name.

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::{SocketAddr, UnixListener};
use std::path::Path;

const DISPLAYS: std::ops::Range<u32> = 0..33;

pub struct Sockets {
    display: u32,
    abstract_socket: UnixListener,
    path: UnixListener,
}

impl Sockets {
    pub fn reserve(prefer: Option<u32>) -> io::Result<Sockets> {
        let Some(d) = prefer else {
            return DISPLAYS
                .clone()
                .find_map(|d| Sockets::reserve(Some(d)).ok())
                .ok_or_else(|| io::Error::new(io::ErrorKind::AddrInUse, "no free X11 display"));
        };
        lock(d)?;
        let bound = bind_abstract(d).and_then(|a| Ok((a, bind_path(d)?)));
        match bound {
            Ok((abstract_socket, path)) => Ok(Sockets {
                display: d,
                abstract_socket,
                path,
            }),
            Err(e) => {
                let _ = fs::remove_file(lock_path(d));
                Err(e)
            }
        }
    }

    pub fn display(&self) -> u32 {
        self.display
    }

    pub fn watch_fds(&self) -> io::Result<Vec<OwnedFd>> {
        self.listeners()
            .iter()
            .map(|fd| fd.try_clone_to_owned())
            .collect()
    }

    /// The sockets an Xwayland server accepts X11 programs on.
    pub fn listeners(&self) -> [BorrowedFd<'_>; 2] {
        [self.abstract_socket.as_fd(), self.path.as_fd()]
    }

    /// X11 programs cannot run: connections are refused from now on, those
    /// already queued are closed, and the display stays held until the
    /// session ends.
    pub fn refuse(&self) -> io::Result<()> {
        for listener in [&self.abstract_socket, &self.path] {
            // After the shutdown no connect can queue, and accept still
            // dequeues the ones queued before it.
            rustix::net::shutdown(listener, rustix::net::Shutdown::Both)?;
            listener.set_nonblocking(true)?;
            loop {
                match listener.accept() {
                    Ok(_) => {}
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(())
    }
}

impl Drop for Sockets {
    fn drop(&mut self) {
        let _ = fs::remove_file(socket_path(self.display));
        let _ = fs::remove_file(lock_path(self.display));
    }
}

fn lock_path(d: u32) -> String {
    format!("/tmp/.X{d}-lock")
}

fn socket_path(d: u32) -> String {
    format!("/tmp/.X11-unix/X{d}")
}

fn lock_contents(pid: u32) -> String {
    format!("{pid:>10}\n")
}

fn lock_pid(contents: &str) -> Option<i32> {
    contents.trim().parse().ok().filter(|&p| p > 0)
}

fn lock(d: u32) -> io::Result<()> {
    lock_at(Path::new(&lock_path(d)))
}

/// Take the lock file at `name`; one left by a dead process is taken over.
fn lock_at(name: &Path) -> io::Result<()> {
    let open = || {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o444)
            .open(name)
    };
    let mut file = match open() {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => match holder(name) {
            Some(pid) if !alive(pid) => {
                fs::remove_file(name)?;
                open()?
            }
            _ => return Err(e),
        },
        Err(e) => return Err(e),
    };
    let written = file.write_all(lock_contents(std::process::id()).as_bytes());
    if let Err(e) = written {
        let _ = fs::remove_file(name);
        return Err(e);
    }
    Ok(())
}

/// The pid an existing lock file names. None, so the display counts as
/// held, for anything but a regular file that starts with a pid.
fn holder(name: &Path) -> Option<i32> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_NOCTTY)
        .open(name)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut held = String::new();
    file.take(lock_contents(0).len() as u64)
        .read_to_string(&mut held)
        .ok()?;
    lock_pid(&held)
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    let r = unsafe { libc::kill(pid, 0) };
    r == 0 || io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

fn bind_abstract(d: u32) -> io::Result<UnixListener> {
    UnixListener::bind_addr(&SocketAddr::from_abstract_name(socket_path(d))?)
}

fn bind_path(d: u32) -> io::Result<UnixListener> {
    let path = socket_path(d);
    let _ = fs::remove_file(&path);
    UnixListener::bind(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    #[test]
    fn a_lock_file_names_its_holder_as_x_servers_write_it() {
        assert_eq!(lock_contents(4242), "      4242\n");
        assert_eq!(lock_pid(&lock_contents(4242)), Some(4242));
        assert_eq!(lock_pid("garbage"), None);
        assert_eq!(lock_pid("         0\n"), None, "no process holds pid 0");
    }

    #[test]
    fn a_lock_held_by_a_gone_process_is_stale() {
        assert!(alive(std::process::id() as i32));
        assert!(!alive(i32::MAX), "no process has the largest pid");
    }

    #[test]
    fn a_lock_at_a_fifo_is_held_and_returns_at_once() {
        let fifo = crate::harness::scratch().join("fifo-lock");
        let c = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
        // SAFETY: `c` is a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(lock_at(&fifo).map_err(|e| e.kind())));
        let taken = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("lock_at returns without a writer on the FIFO");
        assert_eq!(taken, Err(io::ErrorKind::AlreadyExists));
    }

    #[test]
    fn a_lock_is_read_only_as_far_as_its_pid() {
        let name = crate::harness::scratch().join("long-lock");
        let mut contents = lock_contents(i32::MAX as u32).into_bytes();
        contents.resize(1 << 20, 0xff);
        fs::write(&name, contents).unwrap();
        lock_at(&name).expect("a lock naming a gone process is taken over");
        assert_eq!(
            fs::read_to_string(&name).unwrap(),
            lock_contents(std::process::id())
        );
    }

    #[test]
    fn a_lock_through_a_link_is_held() {
        let dir = crate::harness::scratch();
        let target = dir.join("link-target");
        fs::write(&target, lock_contents(i32::MAX as u32)).unwrap();
        let link = dir.join("link-lock");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert_eq!(
            lock_at(&link).map_err(|e| e.kind()),
            Err(io::ErrorKind::AlreadyExists)
        );
        assert!(target.exists(), "the link's target is left alone");
    }
}
