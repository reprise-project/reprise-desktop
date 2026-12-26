//! The window's list of installed programs, and the watch that keeps it current.

use repriseapp::listjob::Job;
use reprisefs::folderwatch::Watch;
use std::path::{Path, PathBuf};

/// The installed programs, scanned on a listing thread from the window's start, since the scan
/// reads the applications folder under home. A read that needs them calls [`AppIndex::ready`].
pub struct AppIndex {
    apps: Vec<reprisefs::apps::AppEntry>,
    scan: Option<Job<Vec<reprisefs::apps::AppEntry>>>,
    waited: bool,
    /// The watch on the applications folders, and the last of its scans taken in.
    rescan: Option<(std::sync::Arc<AppsWatch>, u64)>,
}

/// The window's inotify watch on the applications folders. Each folder is walked, watched and
/// scanned on its own thread, so one on a dead mount holds only itself.
pub(crate) struct AppsWatch {
    dirs: Vec<PathBuf>,
    scan: fn(&Path) -> reprisefs::apps::DirApps,
    wine: WineLookup,
    watch: std::sync::Mutex<Option<Watch>>,
    /// What the watch was last pointed at ([`apps_watched`]).
    armed: std::sync::Mutex<Vec<(PathBuf, Option<std::ffi::OsString>)>>,
    /// Per folder of `dirs`.
    each: std::sync::Mutex<Vec<AppsDir>>,
    /// The count of scans, the programs of all folders' last scans, and whether every folder had one.
    found: std::sync::Mutex<(u64, std::sync::Arc<Vec<reprisefs::apps::AppEntry>>, bool)>,
    scanned: std::sync::Condvar,
}

/// Where [`AppsWatch`] finds a Wine that brings no entry.
pub(crate) struct WineLookup {
    /// The program folders it is watched for in.
    pub(crate) folders: Box<dyn Fn() -> Vec<PathBuf> + Send + Sync>,
    /// The entry that stands for it.
    pub(crate) entry: Box<dyn Fn() -> Option<reprisefs::apps::AppEntry> + Send + Sync>,
}

#[derive(Default)]
struct AppsDir {
    /// The folders it is watched through, `None` while its walk runs.
    watched: Option<Vec<(PathBuf, Option<std::ffi::OsString>)>>,
    last: Option<reprisefs::apps::DirApps>,
    /// While its thread runs: whether a change came in since the scan began.
    running: Option<bool>,
}

impl AppsWatch {
    /// The watch on `dirs`, each scanned by `scan`. It watches nothing until the first
    /// [`AppIndex::watching`].
    pub(crate) fn new(
        dirs: Vec<PathBuf>,
        scan: fn(&Path) -> reprisefs::apps::DirApps,
        wine: WineLookup,
    ) -> std::io::Result<std::sync::Arc<AppsWatch>> {
        let apps = std::sync::Arc::new(AppsWatch {
            each: std::sync::Mutex::new(dirs.iter().map(|_| AppsDir::default()).collect()),
            dirs,
            scan,
            wine,
            watch: Default::default(),
            armed: Default::default(),
            found: Default::default(),
            scanned: Default::default(),
        });
        let weak = std::sync::Arc::downgrade(&apps);
        reprisefs::apps::when_linked_folder_answers(move |_| {
            if let Some(apps) = weak.upgrade() {
                apps.rescan();
            }
        });
        let weak = std::sync::Arc::downgrade(&apps);
        let watch = Watch::new(move || {
            if let Some(apps) = weak.upgrade() {
                apps.rescan();
            }
        })?;
        *reprisebus::mutex::lock(&apps.watch) = Some(watch);
        Ok(apps)
    }

    /// Starts a scan of each folder whose thread is not running, and has each running one scan
    /// once more after its current scan.
    fn rescan(self: &std::sync::Arc<Self>) {
        let mut each = reprisebus::mutex::lock(&self.each);
        for (i, dir) in each.iter_mut().enumerate() {
            if let Some(again) = dir.running.as_mut() {
                *again = true;
                continue;
            }
            dir.running = Some(false);
            dir.watched = None;
            let apps = self.clone();
            if !reprisebus::thread::start("apps-scan", move || apps.scan_dir(i)) {
                dir.running = None;
            }
        }
    }

    /// Folder `i`'s thread: walks it and watches what it found, again while a folder appeared
    /// during the adds, so one made since is watched before the scan reads it.
    fn scan_dir(&self, i: usize) {
        let dir = std::slice::from_ref(&self.dirs[i]);
        loop {
            for _ in 0..4 {
                let want = Some(apps_watched(dir));
                let mut each = reprisebus::mutex::lock(&self.each);
                if each[i].watched == want {
                    break;
                }
                each[i].watched = want;
                drop(each);
                self.arm();
            }
            let last = (self.scan)(&self.dirs[i]);
            if !self.publish(i, last) {
                return;
            }
        }
    }

    /// Points the watch at every folder whose walk has returned, and at the program folders for a
    /// Wine that brings no entry.
    fn arm(&self) {
        let bins = (self.wine.folders)()
            .into_iter()
            .flat_map(|dir| reprisefs::wine::NAMES.map(|n| (dir.clone(), Some(n.into()))));
        let mut armed = reprisebus::mutex::lock(&self.armed);
        let mut want: Vec<_> = (reprisebus::mutex::lock(&self.each).iter())
            .flat_map(|d| d.watched.iter().flatten().cloned())
            .collect();
        want.extend(bins);
        if *armed == want {
            return;
        }
        let Some(add) = reprisebus::mutex::lock(&self.watch).as_mut().map(Watch::watch_all_later)
        else {
            return;
        };
        add.run(&want);
        *armed = want;
    }

    /// Takes folder `i`'s scan and merges every folder's last into [`AppsWatch::found`], in one
    /// hold of both locks so the merge is never older than a scan taken. Whether to scan again.
    fn publish(&self, i: usize, last: reprisefs::apps::DirApps) -> bool {
        // Read before the locks, as a folder of `PATH` may not answer.
        let wine = (self.wine.entry)();
        let mut found = reprisebus::mutex::lock(&self.found);
        let mut each = reprisebus::mutex::lock(&self.each);
        let again = each[i].running == Some(true);
        each[i].last = Some(last);
        each[i].running = again.then_some(false);
        if again {
            each[i].watched = None;
        }
        let mut apps = reprisefs::apps::merge_dirs(each.iter().filter_map(|d| d.last.as_ref())).0;
        reprisefs::wine::add(&mut apps, wine);
        let complete = each.iter().all(|d| d.last.is_some());
        *found = (found.0 + 1, apps.into(), complete);
        self.scanned.notify_all();
        again
    }

    /// The programs once every folder was scanned, by the scans it starts.
    fn all_scanned(self: &std::sync::Arc<Self>) -> Vec<reprisefs::apps::AppEntry> {
        self.rescan();
        let mut found = reprisebus::mutex::lock(&self.found);
        while !found.2 {
            found = self.scanned.wait(found).unwrap_or_else(|e| e.into_inner());
        }
        found.1.as_ref().clone()
    }

    /// The programs of the last scan, when it is newer than scan `seen`.
    fn found_since(&self, seen: &mut u64) -> Option<Vec<reprisefs::apps::AppEntry>> {
        let found = reprisebus::mutex::lock(&self.found);
        (found.0 != *seen).then(|| {
            *seen = found.0;
            found.1.as_ref().clone()
        })
    }
}

/// The folders [`AppsWatch`] watches for `dirs`: each existing one and the folders below it that
/// the scan reads, as inotify is not recursive, and for a missing one its nearest existing
/// ancestor, counting only the entry on the way down.
fn apps_watched(dirs: &[PathBuf]) -> Vec<(PathBuf, Option<std::ffi::OsString>)> {
    let mut out = Vec::new();
    for dir in dirs {
        if dir.is_dir() {
            out.extend(
                (reprisefs::apps::entry_folders(dir).into_iter()).map(|folder| (folder, None)),
            );
            continue;
        }
        let mut child = dir.as_path();
        while let Some(up) = child.parent() {
            if up.is_dir() {
                out.push((up.to_path_buf(), child.file_name().map(Into::into)));
                break;
            }
            child = up;
        }
    }
    out
}

impl AppIndex {
    /// The programs `scan` finds, run on a listing thread that fires `wake` once it lands.
    pub(crate) fn scanning(
        wake: &repriseapp::Waker,
        scan: impl FnOnce() -> Vec<reprisefs::apps::AppEntry> + Send + 'static,
    ) -> AppIndex {
        let scan = Job::spawn(Some(wake), scan);
        AppIndex { apps: Vec::new(), scan: Some(scan), waited: false, rescan: None }
    }

    /// The programs in [`reprisefs::apps::default_dirs`], with those installed since taken in by
    /// [`AppIndex::ready`].
    pub(crate) fn installed(wake: &repriseapp::Waker) -> AppIndex {
        use reprisefs::apps::{default_dirs, scan, scan_dir};
        let wine = WineLookup {
            folders: Box::new(reprisefs::wine::watched_folders),
            entry: Box::new(reprisefs::wine::entry),
        };
        match AppsWatch::new(default_dirs(), scan_dir, wine) {
            Ok(watch) => AppIndex::watching(wake, watch),
            Err(e) => {
                log::warn!("no watch on the applications folders: {e}");
                AppIndex::scanning(wake, || scan(&default_dirs()))
            }
        }
    }

    /// The programs in `watch`'s folders once each was scanned, then the watch's scans after each
    /// change.
    pub(crate) fn watching(wake: &repriseapp::Waker, watch: std::sync::Arc<AppsWatch>) -> AppIndex {
        let first = watch.clone();
        let index = AppIndex::scanning(wake, move || first.all_scanned());
        AppIndex { rescan: Some((watch, 0)), ..index }
    }

    /// [`AppIndex::land`], waiting [`repriseapp::listjob::WAIT`] for the scan the first time, then
    /// the watch's latest scan when it is newer.
    pub(crate) fn ready(&mut self) {
        if !self.land()
            && !std::mem::replace(&mut self.waited, true)
            && let Some(scan) = &self.scan
            && let Some(found) = scan.wait(repriseapp::listjob::WAIT)
        {
            self.take(found);
        }
        if let Some((watch, seen)) = &mut self.rescan
            && let Some(found) = watch.found_since(seen)
        {
            self.take(found);
        }
    }

    /// Takes the scan if it came; whether it did.
    pub(crate) fn land(&mut self) -> bool {
        let Some(scan) = &self.scan else {
            return false;
        };
        let found = match scan.try_take() {
            Ok(found) => found,
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                log::warn!("explorer: the scan of the installed programs panicked");
                Vec::new()
            }
        };
        self.take(found);
        true
    }

    fn take(&mut self, found: Vec<reprisefs::apps::AppEntry>) {
        self.scan = None;
        self.apps = found;
    }

    /// Whether the scan has not landed.
    pub(crate) fn is_scanning(&self) -> bool {
        self.scan.is_some()
    }
}

impl From<Vec<reprisefs::apps::AppEntry>> for AppIndex {
    fn from(apps: Vec<reprisefs::apps::AppEntry>) -> AppIndex {
        AppIndex { apps, scan: None, waited: true, rescan: None }
    }
}

impl std::ops::Deref for AppIndex {
    type Target = Vec<reprisefs::apps::AppEntry>;

    fn deref(&self) -> &Self::Target {
        &self.apps
    }
}

impl std::ops::DerefMut for AppIndex {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.apps
    }
}
