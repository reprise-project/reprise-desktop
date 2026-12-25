//! Reads the recent files again when `recently-used.xbel` changes.

use crate::compositor::State;
use crate::dirwatch::{DirWatch, Want, coming};
use inotify::WatchMask;
use std::path::{Path, PathBuf};

/// The file's directory, waking only for the file: GLib and KDE replace the xbel by a rename.
fn wants(file: &Path) -> Vec<Want> {
    let (Some(dir), Some(name)) = (file.parent(), file.file_name()) else {
        return Vec::new();
    };
    vec![Want {
        dir: dir.to_path_buf(),
        mask: WatchMask::CLOSE_WRITE
            | WatchMask::MOVED_TO
            | WatchMask::MOVED_FROM
            | WatchMask::DELETE,
        only: vec![name.to_os_string()],
    }]
}

pub fn setup(state: &mut State) {
    if let Some(xbel) = reprisefs::recent::xbel_path() {
        watch_xbel(state, xbel);
    }
}

fn watch_xbel(state: &mut State, xbel: PathBuf) {
    let file = xbel.clone();
    let watch = DirWatch::on_loop(&state.handle, move |state| {
        if state.recent.xbel_watch.drain() {
            sync_xbel(state, file.clone());
        }
    });
    let watch = match watch {
        Ok(w) => w,
        Err(e) => return log::warn!("recent files watch: {e}"),
    };
    state.recent.xbel_watch.watch = Some(watch);
    sync_xbel(state, xbel);
}

/// On a file job, as the xbel's folder may sit on a mount that stopped answering.
fn sync_xbel(state: &mut State, xbel: PathBuf) {
    let Some(job) = state.recent.xbel_watch.start() else {
        return;
    };
    let hit = job.hit;
    state.spawn_fs_job(move || {
        let (want, added) = job.adder.run_tree(|| {
            let mut want = wants(&xbel);
            want.extend(xbel.parent().and_then(coming));
            want
        });
        Box::new(move |state: &mut State| {
            if state.recent.xbel_watch.landed(&want, added) {
                sync_xbel(state, xbel);
            }
            if hit {
                state.read_recent();
            }
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replaced_xbel_wakes_the_watch_and_a_neighbour_does_not() {
        let dir = std::env::temp_dir().join(format!("reprise-recentwatch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let xbel = dir.join("recently-used.xbel");
        let mut w = DirWatch::new().unwrap();
        w.sync(&wants(&xbel));
        std::fs::write(dir.join("other.txt"), "").unwrap();
        assert!(!w.drain(), "another file in the folder");
        std::fs::write(dir.join("recently-used.xbel.TMP"), "<xbel/>").unwrap();
        std::fs::rename(dir.join("recently-used.xbel.TMP"), &xbel).unwrap();
        assert!(w.drain(), "the xbel replaced by a rename");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
