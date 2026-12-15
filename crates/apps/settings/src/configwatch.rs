//! `config.toml`, the compositor's state file and saved layouts, and the slideshow folder under
//! inotify, so the sheet rereads what the compositor (a key aid's shortcut, the slideshow's next
//! picture, a layout saved after a display change) or an editor wrote while it was open, and
//! relists the folder.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use inotify::{EventMask, Inotify, WatchDescriptor, WatchMask, Watches};

/// Watch `path` on a thread named `name`: each write or rename onto it sets `changed` and calls
/// `wake`. The folder is made and watched on that thread, then `changed` is set once, so a write
/// made before the watch is read too.
pub fn spawn(name: &str, path: &Path, changed: Arc<AtomicBool>, wake: impl Fn() + Send + 'static) {
    let path = path.to_path_buf();
    let run = move || {
        let (inotify, file) = match watch(&path) {
            Ok(Some(w)) => w,
            Ok(None) => return,
            Err(e) => return log::warn!("{} is not watched: {e}", path.display()),
        };
        changed.store(true, Ordering::Release);
        wake();
        if let Err(e) = follow(inotify, &file, &changed, &wake) {
            log::warn!("{} is not watched: {e}", path.display());
        }
    };
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(run) {
        log::warn!("{name} thread: {e}");
    }
}

fn watch(path: &Path) -> io::Result<Option<(Inotify, OsString)>> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Ok(None);
    };
    std::fs::create_dir_all(dir)?;
    let inotify = Inotify::init()?;
    // Writers replace the file by renaming a temporary over it, so the folder is watched.
    inotify
        .watches()
        .add(dir, WatchMask::CLOSE_WRITE | WatchMask::MOVED_TO)?;
    Ok(Some((inotify, name.to_owned())))
}

fn follow(
    mut inotify: Inotify,
    name: &OsStr,
    changed: &AtomicBool,
    wake: &dyn Fn(),
) -> io::Result<()> {
    let mut buf = [0u8; 4096];
    loop {
        let events = match inotify.read_events_blocking(&mut buf) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            r => r?,
        };
        if events.into_iter().any(|e| e.name == Some(name)) {
            changed.store(true, Ordering::Release);
            wake();
        }
    }
}

/// One folder at a time under inotify on a thread: a file in it written, moved or removed sets
/// `changed` and calls `wake`. A second thread adds each folder's watch, since the folder may lie
/// on a mount that stopped answering, then sets `changed` once, so a file written before the
/// watch is seen too.
pub struct FolderWatch {
    folders: Sender<PathBuf>,
    asked: Option<PathBuf>,
}

impl FolderWatch {
    pub fn spawn(
        changed: Arc<AtomicBool>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let mut inotify = Inotify::init()?;
        let watches = inotify.watches();
        let wake = Arc::new(wake);
        let (seen, woken) = (changed.clone(), wake.clone());
        std::thread::Builder::new()
            .name("reprise-settings-folder".into())
            .spawn(move || {
                let mut buf = [0u8; 4096];
                loop {
                    let events = match inotify.read_events_blocking(&mut buf) {
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) => return log::warn!("folder watch: {e}"),
                        Ok(events) => events,
                    };
                    // A watch dropped by `follow` reports IGNORED; nothing in a folder changed.
                    if events
                        .into_iter()
                        .any(|e| !e.mask.contains(EventMask::IGNORED))
                    {
                        seen.store(true, Ordering::Release);
                        woken();
                    }
                }
            })?;
        let (folders, asked) = channel::<PathBuf>();
        std::thread::Builder::new()
            .name("reprise-settings-follow".into())
            .spawn(move || follow_folders(watches, &asked, &changed, &*wake))?;
        Ok(Self {
            folders,
            asked: None,
        })
    }

    /// Watch `folder` in place of the one watched before.
    pub fn follow(&mut self, folder: &Path) {
        if self.asked.as_deref() == Some(folder) {
            return;
        }
        self.asked = Some(folder.to_path_buf());
        if self.folders.send(folder.to_path_buf()).is_err() {
            log::warn!("{} is not watched: its thread ended", folder.display());
        }
    }
}

/// Moves the watch to each folder `asked` names, the last of those waiting, until the
/// [`FolderWatch`] goes.
fn follow_folders(
    mut watches: Watches,
    asked: &Receiver<PathBuf>,
    changed: &AtomicBool,
    wake: &dyn Fn(),
) {
    let mask = WatchMask::CLOSE_WRITE
        | WatchMask::MOVED_TO
        | WatchMask::MOVED_FROM
        | WatchMask::DELETE
        | WatchMask::ONLYDIR;
    let mut watched: Option<WatchDescriptor> = None;
    while let Ok(mut folder) = asked.recv() {
        while let Ok(next) = asked.try_recv() {
            folder = next;
        }
        if let Some(wd) = watched.take() {
            let _ = watches.remove(wd);
        }
        match watches.add(&folder, mask) {
            Ok(wd) => watched = Some(wd),
            Err(e) => log::warn!("{} is not watched: {e}", folder.display()),
        }
        changed.store(true, Ordering::Release);
        wake();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn settles(changed: &AtomicBool) -> bool {
        let end = Instant::now() + Duration::from_secs(2);
        while Instant::now() < end {
            if changed.swap(false, Ordering::AcqRel) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    #[test]
    fn a_file_in_a_folder_not_made_yet_is_watched_from_its_first_write() {
        let dir = std::env::temp_dir().join(format!("reprise-filewatch-{}", std::process::id()));
        let path = dir.join("state").join("state.toml");
        let changed = Arc::new(AtomicBool::new(false));
        spawn("test-watch", &path, changed.clone(), || {});
        assert!(settles(&changed), "the watch in place reports itself");
        changed.store(false, Ordering::Release);
        std::fs::write(dir.join("state").join("other.toml"), b"x").unwrap();
        assert!(!settles(&changed), "another file in the folder");
        std::fs::write(&path, b"x").unwrap();
        assert!(settles(&changed));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_picture_written_into_the_followed_folder_is_reported_and_the_one_left_is_not() {
        let dir = std::env::temp_dir().join(format!("reprise-folderwatch-{}", std::process::id()));
        let (a, b) = (dir.join("a"), dir.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let changed = Arc::new(AtomicBool::new(false));
        let mut watch = FolderWatch::spawn(changed.clone(), || {}).unwrap();

        watch.follow(&a);
        assert!(settles(&changed), "the watch in place reports itself");
        std::fs::write(a.join("one.png"), b"x").unwrap();
        assert!(settles(&changed), "a write in the followed folder");

        watch.follow(&b);
        assert!(settles(&changed), "the moved watch reports itself");
        // The IGNORED for the dropped watch on a reports nothing.
        std::thread::sleep(Duration::from_millis(50));
        changed.store(false, Ordering::Release);
        std::fs::write(a.join("two.png"), b"x").unwrap();
        assert!(!settles(&changed), "a write in the folder left");
        std::fs::rename(a.join("two.png"), b.join("two.png")).unwrap();
        assert!(
            settles(&changed),
            "a picture moved into the followed folder"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
