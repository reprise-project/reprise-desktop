//! A file watched by its name in a few folders, none of which need be made yet.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};

use inotify::{EventMask, Inotify, WatchDescriptor, WatchMask};

struct Folder {
    path: PathBuf,
    own: Option<WatchDescriptor>,
    /// Tells of the next folder of that name. One removed while a program holds a file in it raises
    /// no event of its own.
    parent: Option<WatchDescriptor>,
}

struct Watch {
    file: OsString,
    inotify: Inotify,
    folders: Vec<Folder>,
}

impl Watch {
    fn new(file: &OsStr, folders: &[PathBuf]) -> io::Result<Watch> {
        let inotify = Inotify::init()?;
        let watched = folders.iter().filter_map(|path| {
            // First, so that a folder made meanwhile raises its event here.
            let made = WatchMask::CREATE | WatchMask::MOVED_TO | WatchMask::MASK_ADD;
            let parent = path.parent().and_then(|p| inotify.watches().add(p, made).ok());
            let own = watch_folder(&inotify, path);
            if parent.is_none() && own.is_none() {
                log::info!("{} is not watched for {}", path.display(), file.display());
                return None;
            }
            Some(Folder { path: path.clone(), own, parent })
        });
        let folders = watched.collect();
        Ok(Watch { file: file.to_os_string(), inotify, folders })
    }

    /// Block for the next events; true when they touched the file or made or removed its folder.
    fn next(&mut self) -> io::Result<bool> {
        let mut buf = [0u8; 4096];
        let events = loop {
            match self.inotify.read_events_blocking(&mut buf) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                r => break r?,
            }
        };
        let mut changed = false;
        for e in events {
            let ended = e.mask.contains(EventMask::IGNORED);
            for f in &mut self.folders {
                if f.own.as_ref() == Some(&e.wd) {
                    changed |= ended || e.name == Some(self.file.as_os_str());
                    f.own.take_if(|_| ended);
                }
                if f.parent.as_ref() == Some(&e.wd) && !ended && e.name == f.path.file_name() {
                    changed = true;
                    let new = watch_folder(&self.inotify, &f.path);
                    if let Some(old) = std::mem::replace(&mut f.own, new)
                        && f.own.as_ref() != Some(&old)
                    {
                        let _ = self.inotify.watches().remove(old);
                    }
                }
            }
        }
        Ok(changed)
    }
}

/// None while there is no such folder.
fn watch_folder(inotify: &Inotify, folder: &Path) -> Option<WatchDescriptor> {
    let mask = WatchMask::ATTRIB
        | WatchMask::CREATE
        | WatchMask::CLOSE_WRITE
        | WatchMask::MOVED_TO
        | WatchMask::MOVED_FROM
        | WatchMask::DELETE
        | WatchMask::ONLYDIR
        | WatchMask::MASK_ADD;
    inotify.watches().add(folder, mask).ok()
}

/// Calls `wake` on a thread whenever `file` in one of `folders` is made, written, touched, replaced
/// or removed, until it answers false. False when no folder can be watched.
pub fn watch(file: &OsStr, folders: &[PathBuf], wake: impl Fn() -> bool + Send + 'static) -> bool {
    let mut w = match Watch::new(file, folders) {
        Ok(w) if w.folders.is_empty() => return false,
        Ok(w) => w,
        Err(e) => {
            log::info!("no inotify for {}: {e}", file.display());
            return false;
        }
    };
    std::thread::Builder::new()
        .name(file.to_string_lossy().into_owned())
        .spawn(move || {
            loop {
                match w.next() {
                    Ok(changed) if !changed || wake() => {}
                    Ok(_) => return,
                    Err(e) => {
                        log::warn!("watching {}: {e}", w.file.display());
                        return;
                    }
                }
            }
        })
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testbus::CEILING;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    #[test]
    fn a_file_wakes_when_it_is_written_touched_replaced_or_removed_and_others_do_not() {
        let root = tempfile::tempdir().unwrap();
        let (user, etc) = (root.path().join("user"), root.path().join("etc"));
        std::fs::create_dir(&etc).unwrap();
        let (tx, rx) = channel();
        let folders = [user.clone(), etc.clone()];
        assert!(watch("lpoptions".as_ref(), &folders, move || tx.send(()).is_ok()));
        let woke = || {
            let r = rx.recv_timeout(CEILING).is_ok();
            while rx.try_recv().is_ok() {}
            r
        };

        std::fs::write(etc.join("printers.conf"), "x").unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err(), "another file");
        std::fs::write(etc.join("lpoptions"), "Default Laser\n").unwrap();
        assert!(woke(), "written");

        let mut held = Vec::new();
        for made in ["made after the start", "made again"] {
            std::fs::create_dir(&user).unwrap();
            assert!(woke(), "a folder {made}");
            std::fs::write(user.join("lpoptions"), "Default Inkjet\n").unwrap();
            assert!(woke(), "written in a folder {made}");
            // Without an open, as Flatpak marks a change.
            let mut touch = std::process::Command::new("touch");
            assert!(touch.arg("-c").arg(user.join("lpoptions")).status().unwrap().success());
            assert!(woke(), "touched");
            std::fs::write(user.join("tmp"), "Default Laser\n").unwrap();
            std::fs::rename(user.join("tmp"), user.join("lpoptions")).unwrap();
            assert!(woke(), "replaced");
            // Held, as the permission store maps a file in Flatpak's folder.
            held.push(std::fs::File::open(user.join("lpoptions")).unwrap());
            std::fs::remove_dir_all(&user).unwrap();
            assert!(woke(), "removed with its folder");
        }
    }

    #[test]
    fn a_socket_made_after_the_start_wakes() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, rx) = channel();
        let cups = dir.path().join("cups");
        let folders = std::slice::from_ref(&cups);
        assert!(watch("cups.sock".as_ref(), folders, move || tx.send(()).is_ok()));
        let woke = || rx.recv_timeout(CEILING);
        std::fs::create_dir(&cups).unwrap();
        assert!(woke().is_ok(), "its folder made");
        let _socket = std::os::unix::net::UnixListener::bind(cups.join("cups.sock")).unwrap();
        assert!(woke().is_ok(), "the socket made");
    }
}
