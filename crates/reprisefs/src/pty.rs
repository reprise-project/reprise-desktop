//! A pseudo-terminal for a program that wants to talk to a person.

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

/// Our end, then the program's. Both are closed to every child from the moment they open, as a
/// password may go through and another thread may start a program. None leaves the size at 0x0.
pub fn open_pty(cols: Option<u16>) -> io::Result<(OwnedFd, OwnedFd)> {
    let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
    let owned = |fd| match fd {
        // SAFETY: the call before opened it, and nothing else owns it.
        0.. => Ok(unsafe { OwnedFd::from_raw_fd(fd) }),
        _ => Err(io::Error::last_os_error()),
    };
    // SAFETY: it takes nothing but flags.
    let ours = owned(unsafe { libc::posix_openpt(flags) })?;
    let fd = ours.as_raw_fd();
    // SAFETY: `fd` is open for both.
    if unsafe { libc::grantpt(fd) != 0 || libc::unlockpt(fd) != 0 } {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` is open, and the argument is the flags to open the other end with.
    let theirs = owned(unsafe { libc::ioctl(fd, libc::TIOCGPTPEER, flags) })?;
    if let Some(ws_col) = cols {
        let size = libc::winsize {
            ws_row: 24,
            ws_col,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: `fd` is open and `size` outlives the call, which only reads it.
        if unsafe { libc::ioctl(fd, libc::TIOCSWINSZ, &size) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok((ours, theirs))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn both_ends_are_closed_to_a_child_that_is_not_given_one() {
        let (ours, theirs) = open_pty(Some(80)).unwrap();
        for fd in [&ours, &theirs] {
            // SAFETY: the descriptor is open and F_GETFD takes no argument.
            let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFD) };
            assert_eq!(flags, libc::FD_CLOEXEC);
        }
        let size = Command::new("stty")
            .arg("size")
            .stdin(Stdio::from(theirs))
            .output()
            .unwrap();
        assert_eq!(size.stdout, b"24 80\n", "{size:?}");
    }
}
