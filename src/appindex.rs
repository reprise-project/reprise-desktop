//! Keeps `State::app_index` (and `search_providers`, which a program installs beside its entry) current: inotify watches on every XDG applications directory and its folders, debounced through a timer because a package install touches many files. A missing directory is covered by a watch on its nearest existing ancestor. The scan runs from the timer, never an input callback, and only when something changed; it and the watch syncs run on file jobs.

use crate::compositor::State;
use crate::dirwatch::{DirWatch, JobWatch, Want};
use inotify::WatchMask;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{
    Interest, Mode, PostAction, RegistrationToken, generic::Generic,
};
use std::ffi::OsString;
use std::os::fd::BorrowedFd;
use std::path::{Path, PathBuf};
use std::time::Duration;

const SETTLE: Duration = Duration::from_millis(500);

#[derive(Default)]
pub struct AppIndexWatch {
    settle: Option<RegistrationToken>,
    watch: JobWatch,
    /// A scan is out on a file job.
    scanning: bool,
    /// A scan was asked for while a sync or scan was out.
    scan_again: bool,
    /// The scan at start gave up and no scan has landed since.
    unindexed: bool,
}

impl AppIndexWatch {
    /// A watch whose first sync is followed by a scan when `scan_owed`: the scan at start gave up.
    pub(crate) fn new(scan_owed: bool) -> AppIndexWatch {
        AppIndexWatch {
            scan_again: scan_owed,
            unindexed: scan_owed,
            ..AppIndexWatch::default()
        }
    }

    /// Whether the app index holds a scan: false while the one owed since start is out.
    pub(crate) fn indexed(&self) -> bool {
        !self.unindexed
    }
}

/// What to watch for `dirs`: each existing directory and every folder below it that the scan reads (inotify is not recursive) for any change to its entries, and for each missing one its nearest existing ancestor.
fn wants(dirs: &[PathBuf]) -> Vec<Want> {
    let mut want: Vec<Want> = Vec::new();
    for folder in dirs.iter().flat_map(|d| reprisefs::apps::entry_folders(d)) {
        if !want.iter().any(|w| w.dir == folder) {
            want.push(Want {
                dir: folder,
                mask: WatchMask::CREATE
                    | WatchMask::DELETE
                    | WatchMask::MOVED_FROM
                    | WatchMask::MOVED_TO
                    | WatchMask::CLOSE_WRITE,
                only: Vec::new(),
            });
        }
    }
    for dir in dirs {
        let Some((parent, child)) = next_missing(dir) else {
            continue;
        };
        match want.iter_mut().find(|w| w.dir == parent) {
            // An empty `only` already counts every entry.
            Some(w) if !w.only.is_empty() && !w.only.contains(&child) => w.only.push(child),
            Some(_) => {}
            None => want.push(Want {
                dir: parent,
                mask: WatchMask::CREATE | WatchMask::MOVED_TO,
                only: vec![child],
            }),
        }
    }
    want
}

fn next_missing(dir: &Path) -> Option<(PathBuf, OsString)> {
    if dir.is_dir() {
        return None;
    }
    let mut child = dir;
    loop {
        let parent = child.parent()?;
        if parent.is_dir() {
            return Some((parent.to_path_buf(), child.file_name()?.to_os_string()));
        }
        child = parent;
    }
}

pub fn setup(state: &mut State) {
    match watch(state) {
        Ok(()) => sync(state),
        Err(e) => {
            log::warn!("app index: {e}");
            // Without the watch's first sync, the scan owed since start runs here.
            if std::mem::take(&mut state.apps_watch.scan_again) {
                rescan(state);
            }
        }
    }
}

fn watch(state: &mut State) -> Result<(), String> {
    let watch = DirWatch::new().map_err(|e| format!("inotify unavailable: {e}"))?;
    // SAFETY: the fd is the watch's inotify fd, open for this call.
    let fd = (unsafe { BorrowedFd::borrow_raw(watch.fd()) }.try_clone_to_owned())
        .map_err(|e| format!("no watch fd: {e}"))?;
    let source = Generic::new(fd, Interest::READ, Mode::Level);
    let added = state.handle.insert_source(source, |_, _, state| {
        if state.apps_watch.watch.drain() {
            // Point the watches at the directories as they are now: one made since is watched before the scan reads it.
            sync(state);
            arm(state);
        }
        Ok(PostAction::Continue)
    });
    added.map_err(|e| e.error.to_string())?;
    state.apps_watch.watch.watch = Some(watch);
    Ok(())
}

impl State {
    /// The desktop file of indexed program `id`, where the last scan found it.
    pub(crate) fn app_file(&self, id: &reprisefs::apps::DesktopId) -> Option<PathBuf> {
        self.app_files.get(id).map(|f| f.path.clone())
    }
}

fn sync(state: &mut State) {
    sync_with(state, || wants(&reprisefs::apps::default_dirs()));
}

/// Syncs the watch to what `find` returns, worked out on a file job: a directory on a mount
/// that stopped answering holds the job, never the loop.
fn sync_with<F>(state: &mut State, find: F)
where
    F: FnOnce() -> Vec<Want> + Send + 'static,
{
    let Some(job) = state.apps_watch.watch.start() else {
        return;
    };
    state.spawn_fs_job(move || {
        let want = find();
        let added = job.adder.run(&want);
        Box::new(move |state: &mut State| {
            if state.apps_watch.watch.landed(&want, added) {
                sync(state);
            } else if std::mem::take(&mut state.apps_watch.scan_again) {
                rescan(state);
            }
        })
    });
}

fn arm(state: &mut State) {
    if let Some(t) = state.apps_watch.settle.take() {
        state.handle.remove(t);
    }
    let token = state
        .handle
        .insert_source(Timer::from_duration(SETTLE), |_, _, state| {
            state.apps_watch.settle = None;
            rescan(state);
            TimeoutAction::Drop
        });
    match token {
        Ok(t) => state.apps_watch.settle = Some(t),
        // Without the timer every wakeup rescans at once.
        Err(_) => rescan(state),
    }
}

/// The directories went quiet: scan them on a file job, then rank the launcher's text against
/// the new index and redraw what shows apps. A scan waits for the sync before it.
fn rescan(state: &mut State) {
    let w = &mut state.apps_watch;
    if w.watch.syncing() || w.scanning {
        w.scan_again = true;
        return;
    }
    w.scanning = true;
    state.spawn_fs_job(|| {
        let (apps, files) = reprisefs::apps::scan_files(&reprisefs::apps::default_dirs());
        let uninstall = crate::startmenu::uninstall_offers(&files);
        let providers =
            reprisefs::searchproviders::scan(&reprisefs::searchproviders::default_dirs());
        Box::new(move |state: &mut State| {
            log::info!("app index rescanned ({} entries)", apps.len());
            state.app_files = files;
            state.app_uninstall = uninstall;
            state.search_providers = providers;
            indexed(state, apps);
            let w = &mut state.apps_watch;
            w.scanning = false;
            if std::mem::take(&mut w.scan_again) {
                rescan(state);
            }
        })
    });
}

/// A scan's `apps` landed: show them, and start the session restore that waited for them.
pub(crate) fn indexed(state: &mut State, apps: Vec<reprisefs::apps::AppEntry>) {
    state.app_index = apps;
    state.bar_shared.pin_apps.clear();
    crate::sessionend::apps_indexed(state);
    crate::tray::send_apps(state);
    state.session.owe();
    state.launcher_index_changed();
    state.start_panel_index_changed();
    state.redraw_taskbars();
    state.apps_watch.unindexed = false;
    crate::session::wait_ended(state);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A session starts with the user's applications folder on a mount that stopped answering,
    /// with no programs indexed and a scan owed.
    #[test]
    fn a_session_starts_with_its_applications_folder_on_a_stopped_mount() {
        if !crate::harness::in_child_with_mounts(
            "appindex::tests::a_session_starts_with_its_applications_folder_on_a_stopped_mount",
        ) {
            return;
        }
        let apps = reprisexdg::data_home()
            .expect("a data home")
            .join("applications");
        std::fs::create_dir_all(&apps).expect("mkdir");
        let stopped = crate::harness::StoppedMount::over(&apps);
        let config = crate::config::Config::default();
        let h = crate::harness::Harness::with_host(config, crate::compositor::Host::Session);
        assert!(h.state.app_index.is_empty());
        assert!(h.state.apps_watch.scan_again, "a scan is owed");
        drop(stopped);
    }

    #[test]
    fn an_applications_directory_made_later_is_watched() {
        let root = std::env::temp_dir().join(format!("reprise-appindex-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let dirs = [root.join("share/applications")];
        let mut w = DirWatch::new().unwrap();
        w.sync(&wants(&dirs));

        std::fs::write(root.join("notes.txt"), "x").unwrap();
        assert!(!w.drain(), "a file in the ancestor: no rescan");
        std::fs::create_dir(root.join("share")).unwrap();
        assert!(w.drain(), "the next directory down made: rescan");
        w.sync(&wants(&dirs));

        std::fs::create_dir(&dirs[0]).unwrap();
        assert!(w.drain(), "the applications directory made: rescan");
        w.sync(&wants(&dirs));
        std::fs::write(root.join("share/other.txt"), "x").unwrap();
        assert!(
            !w.drain(),
            "a file beside the applications directory: no rescan"
        );
        std::fs::write(dirs[0].join("app.desktop"), "").unwrap();
        assert!(w.drain(), "a new entry: rescan");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_entry_in_a_new_subfolder_is_seen() {
        let root = crate::harness::scratch().join("appindex-nested/applications");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let dirs = [root.clone()];
        let mut w = DirWatch::new().unwrap();
        w.sync(&wants(&dirs));

        let folder = root.join("wine/Programs/Test");
        std::fs::create_dir_all(&folder).unwrap();
        assert!(w.drain(), "the subfolder made: rescan");
        w.sync(&wants(&dirs));
        std::fs::write(folder.join("Test.desktop"), "").unwrap();
        assert!(w.drain(), "an entry two folders down: rescan");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The directory lookups behind a sync stand in for a stat on a mount that stopped
    /// answering: the loop turns while they hang, and the watch lands once they answer.
    #[test]
    fn a_sync_whose_lookups_hang_leaves_the_loop_turning() {
        let root = crate::harness::scratch().join("appindex-stall/applications");
        std::fs::create_dir_all(&root).unwrap();
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        h.state.apps_watch.watch.watch = Some(DirWatch::new().unwrap());
        let (answer, stalled) = std::sync::mpsc::channel::<()>();
        let dirs = [root.clone()];
        let started = std::time::Instant::now();
        sync_with(&mut h.state, move || {
            let _ = stalled.recv_timeout(Duration::from_secs(5));
            wants(&dirs)
        });
        h.run_for(50);
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the loop turned while the lookups hung"
        );
        assert!(h.state.apps_watch.watch.syncing(), "the sync is still out");
        rescan(&mut h.state);
        assert!(
            h.state.apps_watch.scan_again && !h.state.apps_watch.scanning,
            "a scan waits for the sync"
        );
        h.state.apps_watch.scan_again = false;

        answer.send(()).unwrap();
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while h.state.apps_watch.watch.syncing() && std::time::Instant::now() < end {
            h.run_for(10);
        }
        assert!(!h.state.apps_watch.watch.syncing(), "the sync landed");
        std::fs::write(root.join("app.desktop"), "").unwrap();
        let watch = h.state.apps_watch.watch.watch.as_mut().unwrap();
        assert!(
            watch.drain(),
            "the directory is watched once the sync lands"
        );
    }

    #[test]
    fn a_new_app_index_resolves_the_pinned_actions_again() {
        let mut h = crate::harness::Harness::new();
        let resolved = std::cell::Cell::new(0);
        let draw = |state: &mut State| {
            (state.bar_shared.pin_apps).of([Some("foot")].into_iter(), |c| {
                resolved.set(resolved.get() + 1);
                reprisefs::apps::AppId::new(c)
            });
        };
        draw(&mut h.state);
        draw(&mut h.state);
        indexed(&mut h.state, Vec::new());
        draw(&mut h.state);
        assert_eq!(resolved.get(), 2);
    }
}
