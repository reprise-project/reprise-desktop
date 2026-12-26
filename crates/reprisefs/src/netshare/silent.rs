//! A share gvfs mounted whose server went away. Its FUSE folder answers with whatever error the
//! backend had at hand (`EIO`, `EINVAL`, or `ENOENT` once gvfs dropped the mount), so the share's own
//! folder is asked.

use reprisekit::tr;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

/// The gvfs backends of servers. A phone or camera has none.
const BACKENDS: &[&str] = &["smb-share", "sftp", "ftp", "ftps", "dav", "davs", "nfs", "afp-volume"];

/// The payload of [`met`]'s error.
#[derive(Debug)]
struct Silent {
    server: String,
    /// The share's address once gvfs dropped the mount: only a new connection to it, which mounts
    /// it in the same folder, brings the share back.
    lost: Option<String>,
}

impl std::fmt::Display for Silent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let server = self.server.as_str();
        f.write_str(&match &self.lost {
            Some(address) => tr!("server-lost", server = server, address = address.as_str()),
            None => tr!("server-silent", server = server),
        })
    }
}

impl std::error::Error for Silent {}

/// `e`, met at `path`, or, when the server of the share holding `path` does not answer, a
/// `NotConnected` error that says so. Waits on the server, so never call it on a window's loop.
pub fn met(path: &Path, e: io::Error) -> io::Error {
    met_among(&[path], e)
}

/// [`met`] for an error that any of `paths` may have given.
pub(crate) fn met_among(paths: &[&Path], e: io::Error) -> io::Error {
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
        false => paths.iter().find_map(|path| silent(path)).unwrap_or_else(|| {
            cut_off(paths, e, &std::fs::read("/proc/self/mounts").unwrap_or_default())
        }),
    }
}

/// An `EIO` with all `paths` on servers' mounts in `mounts` as the error of one that does not
/// answer: sshfs gives it to the call that its connection broke under, but a bad disk does too.
pub(crate) fn cut_off(paths: &[&Path], e: io::Error, mounts: &[u8]) -> io::Error {
    match e.raw_os_error() {
        Some(libc::EIO) if paths.iter().all(|path| crate::places::on_server(mounts, path)) => {
            io::Error::from_raw_os_error(libc::ENOTCONN)
        }
        _ => e,
    }
}

pub(crate) fn is_silent(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|inner| inner.is::<Silent>())
}

/// [`met`]'s error while the server of the share holding `path` does not answer. A link to a share is
/// not followed: it leads nowhere once the share is gone.
pub fn silent(path: &Path) -> Option<io::Error> {
    let (share, server) = share_at(path)?;
    let c_share = crate::ops::at::c_path(&share).ok()?;
    match crate::ops::at::id_now(crate::ops::at::cwd(), &c_share) {
        Err(e) if e.kind() != ErrorKind::PermissionDenied => {
            let gone = e.kind() == ErrorKind::NotFound;
            let lost = gone.then(|| super::address_of(&share)).flatten();
            Some(io::Error::new(ErrorKind::NotConnected, Silent { server, lost }))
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
    (crate::places::mountinfo(&mounts))
        .filter(|m| m.is_gvfs())
        .find_map(|m| share_in(path, &m.point()))
}

/// [`share_at`] in the gvfs folder `root`: `sftp:host=nas,user=ann` is on server `nas`.
fn share_in(path: &Path, root: &Path) -> Option<(PathBuf, String)> {
    let share = path.strip_prefix(root).ok()?.iter().next()?;
    let (backend, spec) = share.to_str()?.split_once(':')?;
    let host = |kv: &str| Some(kv.strip_prefix("host=").or(kv.strip_prefix("server="))?.to_owned());
    let host = spec.split(',').find_map(host)?;
    let host = crate::trash::percent_decode(&host);
    BACKENDS
        .contains(&backend)
        .then(|| (root.join(share), String::from_utf8_lossy(&host).into_owned()))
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
    fn a_call_cut_off_on_a_servers_mount_says_so_and_a_bad_disk_keeps_its_own_words() {
        let mounts = b"/dev/sda2 / ext4 rw 0 0\nann@nas:/ /home/ann/nas fuse.sshfs rw 0 0\n\
            /dev/sdb1 /home/ann/nas/stick vfat rw 0 0\n\
            gvfsd-fuse /run/user/1000/gvfs fuse.gvfsd-fuse rw 0 0\n";
        let disk = "The drive cannot be read or written";
        let away = "The location is not responding";
        for (paths, errno, says) in [
            (&["/home/ann/nas/a.txt"][..], libc::EIO, away),
            (&["/home/ann/nas/a.txt"], libc::EINVAL, "Invalid argument"),
            (&["/home/ann/nas2/a.txt"], libc::EIO, disk),
            (&["/home/ann/nas/stick/a.txt"], libc::EIO, disk),
            (&["/run/user/1000/gvfs/mtp:host=Phone/a.txt"], libc::EIO, disk),
            (&["/home/ann/nas/a.txt", "/home/ann/nas/old"], libc::EIO, away),
            (&["/home/ann/a.txt", "/home/ann/nas"], libc::EIO, disk),
            (&["/home/ann/nas/a.txt", "/home/ann"], libc::EIO, disk),
        ] {
            let at: Vec<&Path> = paths.iter().map(Path::new).collect();
            let e = cut_off(&at, io::Error::from_raw_os_error(errno), mounts);
            assert_eq!(reprisekit::ioerr::why(&e), says, "{paths:?}");
        }
    }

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
        let gone = "sftp:host=nas,port=2222,user=ann/home/u/a.txt";
        let lost = "The connection to nas was lost. \
            Open sftp://ann@nas:2222/ in a new Explorer window, then try again";
        assert_eq!(said(gone, libc::EIO), lost);
        let secret = said("sftp:host=nas,user=ann%3Ahunter2/a.txt", libc::EIO);
        assert!(secret.contains("Open sftp://nas/ in"), "{secret}");
        assert_eq!(
            said("sftp:host=my%20server/a.txt", libc::EIO),
            "The server my server no longer answers",
            "a host no address can hold"
        );
        assert_eq!(said(gone, libc::ENOENT), said(gone, libc::EINVAL));
        assert_eq!(said(gone, libc::ENOSPC), "The drive is full");
        let e = met(&t.path().join(gone), io::Error::from_raw_os_error(libc::EIO));
        let named = crate::ops::in_tree(Path::new("Many/a.txt"), e);
        assert_eq!(reprisekit::ioerr::why(&named), format!("Many/a.txt: {lost}"));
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
        let file = t.path().join("file");
        std::fs::write(&file, "").unwrap();
        ROOT.set(Some(file));
        assert_eq!(
            said("file/sftp:host=nas/a.txt", libc::EIO),
            "The server nas no longer answers",
            "its folder is there and answers with an error"
        );
        ROOT.set(None);
    }
}
