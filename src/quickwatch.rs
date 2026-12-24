//! Re-reads the Quick Launch folder when something changes it under the compositor.

use crate::compositor::State;
use crate::dirwatch::{DirWatch, Want, coming};
use inotify::WatchMask;
use smithay::reexports::calloop::{Interest, Mode, PostAction, generic::Generic};
use std::os::fd::BorrowedFd;
use std::path::{Path, PathBuf};

/// The folder above too: a move of that one gives this one no event.
fn wants(dir: &Path) -> Vec<Want> {
    let mut want = vec![Want {
        dir: dir.to_path_buf(),
        mask: WatchMask::CLOSE_WRITE
            | WatchMask::MOVED_TO
            | WatchMask::MOVED_FROM
            | WatchMask::DELETE,
        only: Vec::new(),
    }];
    if let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) {
        want.push(Want {
            dir: parent.to_path_buf(),
            mask: WatchMask::CREATE | WatchMask::MOVED_TO,
            only: vec![name.to_os_string()],
        });
        want.extend(coming(parent));
    }
    want
}

pub fn setup(state: &mut State) {
    let Some(dir) = reprisefs::quicklaunch::dir() else {
        return;
    };
    let watch = match DirWatch::new() {
        Ok(w) => w,
        Err(e) => return log::warn!("quick launch watch: inotify unavailable: {e}"),
    };
    // SAFETY: the fd is the watch's inotify fd, open for this call.
    let fd = match unsafe { BorrowedFd::borrow_raw(watch.fd()) }.try_clone_to_owned() {
        Ok(fd) => fd,
        Err(e) => return log::warn!("quick launch watch: no fd: {e}"),
    };
    let source = Generic::new(fd, Interest::READ, Mode::Level);
    let folder = dir.clone();
    let added = state.handle.insert_source(source, move |_, _, state| {
        if state.quick_watch.drain() {
            sync(state, folder.clone());
        }
        Ok(PostAction::Continue)
    });
    if let Err(e) = added {
        return log::warn!("quick launch watch: {}", e.error);
    }
    state.quick_watch.watch = Some(watch);
    sync(state, dir);
}

/// On a file job, as the folder may sit on a mount that stopped answering.
fn sync(state: &mut State, dir: PathBuf) {
    let Some(job) = state.quick_watch.start() else {
        return;
    };
    let hit = job.hit;
    state.spawn_fs_job(move || {
        let (want, added) = job.adder.run_tree(|| wants(&dir));
        Box::new(move |state: &mut State| {
            if state.quick_watch.landed(&want, added) {
                sync(state, dir.clone());
            }
            if hit {
                crate::startread::reread_quick(state);
            }
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quick_launch_folder_deleted_or_moved_with_its_parent_is_followed_once_it_is_back() {
        if !crate::harness::in_child(
            "quickwatch::tests::a_quick_launch_folder_deleted_or_moved_with_its_parent_is_followed_once_it_is_back",
        ) {
            return;
        }
        let dir = reprisefs::quicklaunch::dir().unwrap();
        let above = dir.parent().unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let button = |dir: &Path, name: &str| {
            let entry = "[Desktop Entry]\nType=Application\nName=Tool\nExec=true\n";
            std::fs::write(dir.join(name), entry).unwrap();
        };
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        setup(&mut h.state);
        let idle = |s: &State| !s.quick_watch.syncing();
        let shows = |s: &State, name: &str| s.quicklaunch.iter().any(|q| q.file == name);
        h.until("the first sync", idle);

        std::fs::remove_dir_all(&dir).unwrap();
        h.until("the folder is let go", |s| {
            idle(s) && !s.quick_watch.watches(&dir)
        });
        std::fs::create_dir(&dir).unwrap();
        h.until("the folder is watched again", |s| {
            idle(s) && s.quick_watch.watches(&dir)
        });
        button(&dir, "a.desktop");
        h.until("a button in the new folder", |s| shows(s, "a.desktop"));

        let other = above.with_file_name("backup");
        std::fs::create_dir_all(other.join("quicklaunch")).unwrap();
        button(&other.join("quicklaunch"), "b.desktop");
        h.until("the last sync", idle);
        std::fs::rename(above, above.with_file_name("old")).unwrap();
        std::fs::rename(&other, above).unwrap();
        h.until("the button of the folder put in its place", |s| {
            shows(s, "b.desktop")
        });
        h.until("the last sync", idle);
        button(&dir, "c.desktop");
        h.until("a button added there", |s| shows(s, "c.desktop"));
    }

    #[test]
    fn a_new_button_and_a_new_order_are_seen() {
        let dir = std::env::temp_dir().join(format!("reprise-quickwatch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut w = DirWatch::new().unwrap();
        w.sync(&wants(&dir));
        std::fs::write(dir.join("a.desktop"), "x").unwrap();
        assert!(w.drain(), "a written button");
        reprisefs::quicklaunch::write_order(&dir, &["a.desktop".into()]).unwrap();
        assert!(w.drain(), "a renamed order file");
        std::fs::remove_file(dir.join("a.desktop")).unwrap();
        assert!(w.drain(), "a deleted button");
        assert!(!w.drain(), "nothing more");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
