use std::io;
use std::os::fd::OwnedFd;
use std::time::Duration;

use tokio::io::Interest;
use tokio::io::unix::AsyncFd;

pub fn alive(fd: &OwnedFd) -> bool {
    matches!(reprisebus::ready(fd, libc::POLLIN, Some(Duration::ZERO)), Ok(0))
}

pub async fn exited(fd: OwnedFd) -> io::Result<()> {
    // SAFETY: the `AsyncFd` owns `fd`, which stays open and the same until it is dropped.
    let fd = unsafe { AsyncFd::register_with_interest(fd, Interest::READABLE) }
        .map_err(io::Error::from)?;
    let _ready = fd.readable().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    #[tokio::test]
    async fn a_pidfd_turns_readable_when_its_process_exits() {
        let mut child = Command::new("sleep").arg("0.2").spawn().unwrap();
        let fd = reprisebus::pidfd::open(child.id()).unwrap();
        assert!(alive(&fd));
        let fired = tokio::time::timeout(Duration::from_secs(60), exited(fd.try_clone().unwrap()));
        assert!(matches!(fired.await, Ok(Ok(()))));
        assert!(!alive(&fd));
        child.wait().unwrap();
    }
}
