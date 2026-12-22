//! A share gvfs mounted whose server went away. Its FUSE folder answers with whatever error the
//! backend had at hand (`EIO`, `EINVAL`, or `ENOENT` once gvfs dropped the mount), so the share's own
//! folder is asked.

use reprisekit::tr;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

/// The gvfs backends of servers. A phone or camera has none.
const BACKENDS: &[&str] = &[
    "smb-share",
    "sftp",
    "ftp",
    "ftps",
    "dav",
    "davs",
    "nfs",
    "afp-volume",
];

/// The payload of [`met`]'s error.
#[derive(Debug)]
struct Silent {
    server: String,
}

impl std::fmt::Display for Silent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&tr!("server-silent", server = self.server.as_str()))
    }
}

impl std::error::Error for Silent {}

/// `e`, met at `path`, or, when the server of the share holding `path` does not answer, a
/// `NotConnected` error that says so. Waits on the server, so never call it on a window's loop.
pub fn met(path: &Path, e: io::Error) -> io::Error {
    let answered = matches!(
        e.kind(),
        ErrorKind::PermissionDenied
            | ErrorKind::AlreadyExists
            | ErrorKind::StorageFull
            | ErrorKind::QuotaExceeded
            | ErrorKind::WouldBlock
            | ErrorKind::Interrupted
    );
    match answered {
        true => e,
        false => silent(path).unwrap_or(e),
    }
}

/// Whether `e` is [`met`]'s, of a server that does not answer.
pub(crate) fn is_silent(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|inner| inner.is::<Silent>())
}

/// [`met`]'s error while the server of the share holding `path` does not answer. A link to a share is
/// not followed: it leads nowhere once the share is gone.
pub fn silent(path: &Path) -> Option<io::Error> {
    let (share, server) = share_at(path)?;
    let share = crate::ops::at::c_path(&share).ok()?;
    match crate::ops::at::id_now(crate::ops::at::cwd(), &share) {
        Err(e) if e.kind() != ErrorKind::PermissionDenied => {
            Some(io::Error::new(ErrorKind::NotConnected, Silent { server }))
        }
        _ => None,
    }
}

/// The folder of the share holding `path`, and its server.
fn share_at(path: &Path) -> Option<(PathBuf, String)> {
    #[cfg(test)]
    if let Some(root) = ROOT.with_borrow(Clone::clone) {
        return share_in(path, &root);
    }
    let mounts = std::fs::read("/proc/self/mountinfo").ok()?;
    crate::places::gvfs_mounts(&mounts).find_map(|(_, root)| share_in(path, &root))
}

/// [`share_at`] in the gvfs folder `root`: `sftp:host=nas,user=ann` is on server `nas`.
fn share_in(path: &Path, root: &Path) -> Option<(PathBuf, String)> {
    let share = path.strip_prefix(root).ok()?.iter().next()?;
    let (backend, spec) = share.to_str()?.split_once(':')?;
    let host = |kv: &str| {
        Some(
            kv.strip_prefix("host=")
                .or(kv.strip_prefix("server="))?
                .to_owned(),
        )
    };
    let host = spec.split(',').find_map(host)?;
    let host = crate::trash::percent_decode(&host);
    BACKENDS.contains(&backend).then(|| {
        (
            root.join(share),
            String::from_utf8_lossy(&host).into_owned(),
        )
    })
}

#[cfg(test)]
thread_local! {
    /// Tests: a folder taken for gvfs's on this thread.
    pub(crate) static ROOT: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_on_a_share_that_is_gone_names_its_server() {
        let t = tempfile::tempdir().unwrap();
        let there = "smb-share:server=nas,share=office,user=ann";
        std::fs::create_dir(t.path().join(there)).unwrap();
        ROOT.set(Some(t.path().to_path_buf()));
        let said = |path: &str, errno| {
            let e = met(&t.path().join(path), io::Error::from_raw_os_error(errno));
            reprisekit::ioerr::why(&e)
        };
        let gone = "sftp:host=my%20server,port=2222/home/u/a.txt";
        assert_eq!(
            said(gone, libc::EIO),
            "The server my server no longer answers"
        );
        assert_eq!(said(gone, libc::ENOENT), said(gone, libc::EINVAL));
        assert_eq!(said(gone, libc::ENOSPC), "The drive is full");
        let e = met(
            &t.path().join(gone),
            io::Error::from_raw_os_error(libc::EIO),
        );
        let named = crate::ops::in_tree(Path::new("Many/a.txt"), e);
        assert_eq!(
            reprisekit::ioerr::why(&named),
            "Many/a.txt: The server my server no longer answers"
        );
        assert_eq!(
            said(&format!("{there}/a.txt"), libc::ENOENT),
            "The file or folder no longer exists",
            "a share that answers keeps the error"
        );
        assert_eq!(
            said("mtp:host=Phone/DCIM", libc::EIO),
            "The drive cannot be read or written",
            "a phone is no server"
        );
        assert!(silent(Path::new("/nowhere/a.txt")).is_none());
        ROOT.set(None);
    }
}
