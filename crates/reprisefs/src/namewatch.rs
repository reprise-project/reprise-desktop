//! A file watched by its name in a few folders, none of which need be made yet.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};

use inotify::{EventMask, Inotify, WatchDescriptor, WatchMask};

enum Role {
    /// The folder the file is in.
    Folder,
    /// The parent the folder will be made in.
    Parent(OsString),
}

struct Watch {
    file: OsString,
    inotify: Inotify,
    watched: Vec<(WatchDescriptor, Role, PathBuf)>,
}

impl Watch {
    fn new(file: &OsStr, folders: &[PathBuf]) -> io::Result<Watch> {
        let mut w =
            Watch { file: file.to_os_string(), inotify: Inotify::init()?, watched: Vec::new() };
        for f in folders {
            if !w.add(f) {
                log::info!("{} is not watched for {}", f.display(), file.display());
            }
        }
        Ok(w)
    }

    /// Watch `folder`, or the parent it will be made in; false when neither is there.
    fn add(&mut self, folder: &Path) -> bool {
        self.add_folder(folder) || self.add_parent(folder)
    }

    fn add_folder(&mut self, folder: &Path) -> bool {
        let mask = WatchMask::ATTRIB
            | WatchMask::CREATE
            | WatchMask::CLOSE_WRITE
            | WatchMask::MOVED_TO
            | WatchMask::MOVED_FROM
            | WatchMask::DELETE
            | WatchMask::ONLYDIR;
        let Ok(wd) = self.inotify.watches().add(folder, mask) else {
            return false;
        };
        self.watched.push((wd, Role::Folder, folder.to_path_buf()));
        true
    }

    fn add_parent(&mut self, folder: &Path) -> bool {
        let (Some(parent), Some(name)) = (folder.parent(), folder.file_name()) else {
            return false;
        };
        let mask = WatchMask::CREATE | WatchMask::MOVED_TO;
        let Ok(wd) = self.inotify.watches().add(parent, mask) else {
            return false;
        };
        // A folder made before this watch raises no event in it.
        if self.add_folder(folder) {
            self.unwatch(wd);
            return true;
        }
        self.watched.push((wd, Role::Parent(name.to_os_string()), folder.to_path_buf()));
        true
    }

    /// Several folders may share a parent.
    fn unwatch(&mut self, wd: WatchDescriptor) {
        if !self.watched.iter().any(|(w, ..)| *w == wd) {
            let _ = self.inotify.watches().remove(wd);
        }
    }

    /// Block for the next events; true when they touched the file. A folder that
    /// appears is watched from then on, and one that goes is waited for again.
    fn next(&mut self) -> io::Result<bool> {
        let mut buf = [0u8; 4096];
        let mut changed = false;
        let mut readd = Vec::new();
        let events = loop {
            match self.inotify.read_events_blocking(&mut buf) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                r => break r?,
            }
        };
        for e in events {
            let Some((wd, role, folder)) = self.watched.iter().find(|(wd, ..)| *wd == e.wd) else {
                continue;
            };
            if e.mask.contains(EventMask::IGNORED) {
                readd.push((wd.clone(), folder.clone(), false));
                changed = true;
                continue;
            }
            match role {
                Role::Folder => changed |= e.name == Some(self.file.as_os_str()),
                Role::Parent(name) if e.name == Some(name.as_os_str()) => {
                    readd.push((wd.clone(), folder.clone(), true));
                    changed = true;
                }
                Role::Parent(_) => {}
            }
        }
        for (wd, folder, live) in readd {
            self.watched.retain(|(w, _, f)| !(*w == wd && *f == folder));
            if live {
                self.unwatch(wd);
            }
            self.add(&folder);
        }
        Ok(changed)
    }
}

/// Calls `wake` on a thread whenever `file` in one of `folders` is made, written, touched, replaced
/// or removed, until it answers false. False when no folder can be watched.
pub fn watch(file: &OsStr, folders: &[PathBuf], wake: impl Fn() -> bool + Send + 'static) -> bool {
    let mut w = match Watch::new(file, folders) {
        Ok(w) if w.watched.is_empty() => return false,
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
            let r = rx.recv_timeout(Duration::from_secs(2)).is_ok();
            while rx.try_recv().is_ok() {}
            r
        };

        std::fs::write(etc.join("printers.conf"), "x").unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err(), "another file");
        std::fs::write(etc.join("lpoptions"), "Default Laser\n").unwrap();
        assert!(woke(), "written");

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
            std::fs::remove_dir_all(&user).unwrap();
            assert!(woke(), "removed with its folder");
        }
    }

    #[test]
    fn a_folder_made_just_before_its_parent_is_watched_is_watched() {
        let root = tempfile::tempdir().unwrap();
        let user = root.path().join("user");
        let mut w = Watch::new("lpoptions".as_ref(), &[]).unwrap();
        assert!(!w.add_folder(&user));
        std::fs::create_dir(&user).unwrap();
        assert!(w.add_parent(&user));
        assert!(matches!(w.watched[..], [(_, Role::Folder, _)]));
    }

    #[test]
    fn a_socket_made_after_the_start_wakes() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, rx) = channel();
        let cups = dir.path().join("cups");
        let folders = std::slice::from_ref(&cups);
        assert!(watch("cups.sock".as_ref(), folders, move || tx.send(()).is_ok()));
        let woke = || rx.recv_timeout(Duration::from_secs(2));
        std::fs::create_dir(&cups).unwrap();
        assert!(woke().is_ok(), "its folder made");
        let _socket = std::os::unix::net::UnixListener::bind(cups.join("cups.sock")).unwrap();
        assert!(woke().is_ok(), "the socket made");
    }
}
