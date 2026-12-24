//! Keeps `State::app_index` and `search_providers` current: inotify watches on the XDG applications
//! directories and, for a Wine without an entry, the program folders. A missing directory is
//! covered by a watch on its nearest existing ancestor. Scans are debounced, since a package
//! install touches many files, and run on file jobs like the watch syncs.

use crate::compositor::State;
use crate::dirwatch::{DirWatch, JobWatch, Want};
use inotify::WatchMask;
use smithay::reexports::calloop::ping::make_ping;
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
    scanning: bool,
    /// Asked for while a sync or scan was out.
    scan_again: bool,
    /// The scan at start gave up and no scan has landed since.
    unindexed: bool,
    pub(crate) tools: Tools,
}

/// Programs that menu rows and the security page need, looked up off the loop: a folder of `PATH`
/// may be in a home that does not answer. Until the first look all count as there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Tools {
    pub lp: bool,
    pub bsdtar: bool,
    /// Both that Change a password runs.
    pub password: bool,
}

impl Default for Tools {
    fn default() -> Tools {
        Tools {
            lp: true,
            bsdtar: true,
            password: true,
        }
    }
}

impl Tools {
    fn find() -> Tools {
        let there = |program| reprisefs::autostart::find_program(program).is_some();
        Tools {
            lp: reprisefs::props::has_lp(),
            bsdtar: reprisefs::archive::has_bsdtar(),
            password: there(crate::securityview::ACCOUNTS) && there("passwd"),
        }
    }
}

impl AppIndexWatch {
    /// `scan_owed`: the scan at start gave up, so one follows the first sync.
    pub(crate) fn new(scan_owed: bool) -> AppIndexWatch {
        AppIndexWatch {
            scan_again: scan_owed,
            unindexed: scan_owed,
            ..AppIndexWatch::default()
        }
    }

    /// False until a scan lands when the one at start gave up.
    pub(crate) fn indexed(&self) -> bool {
        !self.unindexed
    }
}

/// Every folder the scan reads (inotify is not recursive), and the nearest existing ancestor of
/// each missing one.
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
    state.spawn_fs_job(|| {
        let tools = Tools::find();
        Box::new(move |state: &mut State| state.apps_watch.tools = tools)
    });
    rescan_when_links_answer(state);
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
            // Sync before the scan, so a directory made since is watched before it is read.
            sync(state);
            arm(state);
        }
        Ok(PostAction::Continue)
    });
    added.map_err(|e| e.error.to_string())?;
    state.apps_watch.watch.watch = Some(watch);
    Ok(())
}

/// A folder linked into an applications directory may answer only after the walk.
fn rescan_when_links_answer(state: &mut State) {
    let (ping, source) = match make_ping() {
        Ok(made) => made,
        Err(e) => return log::warn!("app index: no wake for linked folders: {e}"),
    };
    let added = state.handle.insert_source(source, |_, _, state| {
        sync(state);
        arm(state);
    });
    if let Err(e) = added {
        return log::warn!("app index: no wake for linked folders: {}", e.error);
    }
    reprisefs::apps::when_linked_folder_answers(move |_| ping.ping());
}

impl State {
    pub(crate) fn app_file(&self, id: &reprisefs::apps::DesktopId) -> Option<PathBuf> {
        self.app_files.get(id).map(|f| f.path.clone())
    }

    /// [`State::app_file`] of an entry in the user's own folder, which Remove may trash.
    pub(crate) fn own_entry(&self, id: &reprisefs::apps::DesktopId) -> Option<PathBuf> {
        (self.app_files.get(id))
            .filter(|f| reprisefs::apps::is_users_entry(f))
            .map(|f| f.path.clone())
    }

    /// The entries, with their files, in the Start menu folder Wine made for `id`'s program, `id`
    /// among them.
    pub(crate) fn wine_entries_beside(
        &self,
        id: &reprisefs::apps::DesktopId,
    ) -> Vec<(reprisefs::apps::AppEntry, PathBuf)> {
        let folder = |id| (self.app_files.get(id)).and_then(reprisefs::wine::program_folder);
        let Some(of) = folder(id) else {
            return Vec::new();
        };
        (self.app_index.iter())
            .filter(|a| folder(&a.id).as_ref() == Some(&of))
            .filter_map(|a| Some((a.clone(), self.app_file(&a.id)?)))
            .collect()
    }
}

/// Watches `bins` for a Wine coming or going, and nothing else.
fn wine_wants(bins: Vec<PathBuf>) -> impl Iterator<Item = Want> {
    bins.into_iter().map(|dir| Want {
        dir,
        mask: WatchMask::CREATE | WatchMask::DELETE | WatchMask::MOVED_FROM | WatchMask::MOVED_TO,
        only: reprisefs::wine::NAMES.map(Into::into).to_vec(),
    })
}

fn sync(state: &mut State) {
    sync_with(state, watched);
}

fn watched() -> Vec<Want> {
    let mut want = wants(&reprisefs::apps::default_dirs());
    want.extend(wine_wants(reprisefs::wine::watched_folders()));
    want
}

/// `find` runs on a file job: a mount that stopped answering holds the job, never the loop.
fn sync_with<F>(state: &mut State, find: F)
where
    F: Fn() -> Vec<Want> + Send + 'static,
{
    let Some(job) = state.apps_watch.watch.start() else {
        return;
    };
    state.spawn_fs_job(move || {
        let (want, added) = job.adder.run_tree(find);
        Box::new(move |state: &mut State| {
            if state.apps_watch.watch.landed(&want, added) {
                if state.apps_watch.watch.hit_pending() {
                    arm(state);
                }
                sync(state);
            } else if std::mem::take(&mut state.apps_watch.scan_again) {
                rescan(state);
            }
        })
    });
}

/// Rescans after [`SETTLE`] without another change.
pub(crate) fn arm(state: &mut State) {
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
        Err(_) => rescan(state),
    }
}

fn rescan(state: &mut State) {
    let w = &mut state.apps_watch;
    if w.watch.syncing() || w.scanning {
        w.scan_again = true;
        return;
    }
    w.scanning = true;
    state.spawn_fs_job(|| {
        let (mut apps, files) = reprisefs::apps::scan_files(&reprisefs::apps::default_dirs());
        reprisefs::wine::add(&mut apps, reprisefs::wine::entry());
        let uninstall = crate::startmenu::uninstall_offers(&files);
        let providers =
            reprisefs::searchproviders::scan(&reprisefs::searchproviders::default_dirs());
        let tools = Tools::find();
        Box::new(move |state: &mut State| {
            log::info!("app index rescanned ({} entries)", apps.len());
            state.app_files = files;
            state.app_uninstall = uninstall;
            state.search_providers = providers;
            indexed(state, apps);
            let w = &mut state.apps_watch;
            w.tools = tools;
            w.scanning = false;
            if std::mem::take(&mut w.scan_again) {
                rescan(state);
            }
        })
    });
}

/// Also starts the session restore that waited for the apps. Icon files are read again: an entry
/// may have been asked for before its icon was there.
pub(crate) fn indexed(state: &mut State, apps: Vec<reprisefs::apps::AppEntry>) {
    (state.icons).read_files_again(apps.iter().filter_map(|a| a.icon.as_deref()));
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
    fn a_stopped_folder_linked_into_the_applications_folder_holds_only_itself() {
        if !crate::harness::in_child_with_mounts(
            "appindex::tests::a_stopped_folder_linked_into_the_applications_folder_holds_only_itself",
        ) {
            return;
        }
        let entry =
            |name: &str| format!("[Desktop Entry]\nType=Application\nName={name}\nExec=true\n");
        let apps = reprisexdg::data_home()
            .expect("a data home")
            .join("applications");
        let remote = crate::harness::scratch().join("appindex-linked/remote");
        std::fs::create_dir_all(&apps).expect("mkdir");
        std::fs::create_dir_all(&remote).expect("mkdir");
        std::fs::write(remote.join("jukebox.desktop"), entry("Jukebox")).expect("write");
        std::os::unix::fs::symlink(&remote, apps.join("remote")).expect("link");
        let stopped = crate::harness::StoppedMount::over(&remote);
        std::fs::write(apps.join("fresh.desktop"), entry("Fresh Player")).expect("write");

        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        h.state.apps_watch = AppIndexWatch::new(true);
        setup(&mut h.state);
        let indexed = |h: &crate::harness::Harness, id: &str| {
            h.state.app_index.iter().any(|a| a.id.as_str() == id)
        };
        let until = |h: &mut crate::harness::Harness, id: &str| {
            let end = std::time::Instant::now() + Duration::from_secs(10);
            while !indexed(h, id) && std::time::Instant::now() < end {
                h.run_for(20);
            }
        };
        until(&mut h, "fresh.desktop");
        assert!(
            indexed(&h, "fresh.desktop"),
            "the program beside the stopped folder is indexed"
        );
        assert!(!indexed(&h, "remote-jukebox.desktop"));

        drop(stopped);
        until(&mut h, "remote-jukebox.desktop");
        assert!(
            indexed(&h, "remote-jukebox.desktop"),
            "the linked folder's program is indexed once it answers"
        );
    }

    #[test]
    fn a_linked_folder_that_answered_then_stopped_never_holds_a_walk() {
        if !crate::harness::in_child_with_mounts(
            "appindex::tests::a_linked_folder_that_answered_then_stopped_never_holds_a_walk",
        ) {
            return;
        }
        let base = crate::harness::scratch().join("appindex-late");
        let (apps, remote) = (base.join("applications"), base.join("remote"));
        std::fs::create_dir_all(&apps).expect("mkdir");
        std::fs::create_dir_all(&remote).expect("mkdir");
        let text = "[Desktop Entry]\nType=Application\nName=Jukebox\nExec=true\n";
        std::fs::write(remote.join("jukebox.desktop"), text).expect("write");
        let link = apps.join("remote");
        std::os::unix::fs::symlink(&remote, &link).expect("link");
        let (tx, answered) = std::sync::mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        let watched = link.clone();
        reprisefs::apps::when_linked_folder_answers(move |p| {
            if p == watched {
                let _ = reprisebus::mutex::lock(&tx).send(());
            }
        });
        // What the compositor's rescan reads.
        let listed = || {
            let (apps, files) = reprisefs::apps::scan_files(std::slice::from_ref(&apps));
            crate::startmenu::uninstall_offers(&files);
            apps.iter()
                .any(|a| a.id.as_str() == "remote-jukebox.desktop")
        };

        let late = crate::harness::StoppedMount::over(&remote);
        assert!(!listed(), "a walk goes on without the late folder");
        drop(late);
        answered
            .recv_timeout(Duration::from_secs(5))
            .expect("the late answer runs the hooks");
        assert!(listed(), "a walk lists it again once it answers");

        let stopped = crate::harness::StoppedMount::over(&remote);
        let started = std::time::Instant::now();
        assert!(listed(), "a walk takes the last answer");
        assert!(listed(), "so does the next");
        assert_eq!(
            reprisefs::apps::entry_folders(&apps),
            std::slice::from_ref(&apps),
            "no folder below a link is watched"
        );
        assert!(
            started.elapsed() < reprisexdg::worker::WAIT * 2,
            "only the first walk waits"
        );
        drop(stopped);
    }

    #[test]
    fn a_scan_reads_an_entrys_icon_file_again_missing_or_held() {
        use crate::raster::Canvas;
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        let file = crate::harness::scratch().join("appindex-own-icon.png");
        let icon = file.to_str().unwrap();
        let entry =
            format!("[Desktop Entry]\nType=Application\nName=Cad\nExec=true\nIcon={icon}\n");
        let app = reprisefs::apps::parse_desktop(&entry, &"cad.desktop".parse().unwrap()).unwrap();
        let shown = |h: &mut crate::harness::Harness| {
            let icon = h.state.icons.get_unread(icon, 16);
            icon.map(|c| c.map(|c| c.pixels[0]))
        };
        assert_eq!(shown(&mut h), None);
        crate::icon::land(&mut h);
        assert_eq!(shown(&mut h), Some(None), "no such file yet");

        let mut held = None;
        for colour in [0xffff_0000, 0xff00_00ff] {
            let mut art = Canvas::new(16, 16);
            art.pixels.fill(colour);
            std::fs::write(&file, crate::raster::to_png(&art)).expect("write");
            indexed(&mut h.state, vec![app.clone()]);
            assert_eq!(shown(&mut h), Some(held), "what was held, until the read");
            crate::icon::land(&mut h);
            held = Some(colour);
            assert_eq!(shown(&mut h), Some(held));
        }
        std::fs::remove_file(&file).expect("remove");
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
    fn a_wine_coming_or_going_in_a_program_folder_is_seen_and_no_other_program() {
        let bin = crate::harness::scratch().join("appindex-wine");
        std::fs::create_dir_all(&bin).unwrap();
        let mut w = DirWatch::new().unwrap();
        w.sync(&wine_wants(vec![bin.clone()]).collect::<Vec<_>>());
        std::fs::write(bin.join("winecfg"), "").unwrap();
        std::fs::write(bin.join("wine-stable.dpkg-new"), "").unwrap();
        assert!(!w.drain(), "another program");
        let wine = bin.join("wine-stable");
        std::fs::rename(bin.join("wine-stable.dpkg-new"), &wine).unwrap();
        assert!(w.drain(), "as a package puts it in place");
        std::os::unix::fs::symlink(&wine, bin.join("wine")).unwrap();
        assert!(w.drain(), "its common name");
        std::fs::remove_file(&wine).unwrap();
        assert!(w.drain(), "gone again");
    }

    #[test]
    fn a_session_watches_the_program_folders_for_a_wine() {
        let mut h = crate::harness::Harness::new();
        setup(&mut h.state);
        h.until("the watch is synced", |s| !s.apps_watch.watch.syncing());
        let watch = h.state.apps_watch.watch.watch.as_ref().unwrap();
        let bins = reprisefs::wine::watched_folders();
        assert!(!bins.is_empty(), "PATH has a system folder");
        for want in wine_wants(bins) {
            assert!(watch.wants().contains(&want), "{want:?}");
        }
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

    #[test]
    fn a_folder_made_after_its_parent_was_listed_is_watched() {
        let root = crate::harness::scratch().join("appindex-gap/applications");
        let deep = root.join("wine/Programs/Npp");
        std::fs::create_dir_all(root.join("wine")).unwrap();
        let mut h = crate::harness::Harness::new();
        h.state.apps_watch.watch.watch = Some(DirWatch::new().unwrap());
        let (dirs, made) = ([root.clone()], deep.clone());
        sync_with(&mut h.state, move || {
            let want = wants(&dirs);
            std::fs::create_dir_all(&made).unwrap();
            want
        });
        let watch = h.state.apps_watch.watch.watch.as_mut().unwrap();
        watch.drain();
        std::fs::write(deep.join("Npp.desktop"), "").unwrap();
        assert!(watch.drain(), "the entry written");
        std::fs::remove_file(deep.join("Npp.desktop")).unwrap();
        assert!(watch.drain(), "the entry deleted");
    }

    #[test]
    fn a_folder_tree_that_went_and_came_again_is_watched_anew() {
        let base = crate::harness::scratch().join("appindex-again");
        let root = base.join("applications");
        let (top, deep) = (root.join("wine"), root.join("wine/Programs/Npp"));
        std::fs::create_dir_all(&deep).unwrap();
        let mut w = DirWatch::new().unwrap();
        let dirs = [root.clone()];
        w.sync(&wants(&dirs));

        let ways: [(&str, &dyn Fn() -> std::io::Result<()>); 4] = [
            ("the folder deleted", &|| std::fs::remove_dir_all(&deep)),
            ("the tree deleted", &|| std::fs::remove_dir_all(&top)),
            ("the tree moved away", &|| {
                std::fs::rename(&top, base.join("bin"))
            }),
            ("the applications folder moved away", &|| {
                std::fs::rename(&root, base.join("old"))
            }),
        ];
        let mut missed = Vec::new();
        for (how, leave) in ways {
            // Held open, a folder reports its own deletion only once it is closed.
            let _open = std::fs::File::open(&deep).unwrap();
            leave().unwrap();
            std::fs::create_dir_all(&deep).unwrap();
            assert!(w.drain(), "{how}");
            w.sync(&wants(&dirs));
            w.drain();
            let entry = deep.join("Npp.desktop");
            std::fs::write(&entry, "").unwrap();
            if !w.drain() {
                missed.push((how, "an entry written"));
            }
            std::fs::remove_file(&entry).unwrap();
            if !w.drain() {
                missed.push((how, "an entry deleted"));
            }
        }
        assert_eq!(missed, [], "in the folder made again");
    }

    #[test]
    fn an_entry_that_goes_before_the_first_sync_lands_is_scanned_for() {
        let root = crate::harness::scratch().join("appindex-first/applications");
        std::fs::create_dir_all(&root).unwrap();
        let entry = root.join("Npp.desktop");
        std::fs::write(&entry, "").unwrap();
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        h.state.apps_watch.watch.watch = Some(DirWatch::new().unwrap());
        let (went, gone) = std::sync::mpsc::channel();
        let (land, held) = std::sync::mpsc::channel::<()>();
        let (dirs, looks) = ([root], std::cell::Cell::new(0));
        sync_with(&mut h.state, move || {
            looks.set(looks.get() + 1);
            if looks.get() == 2 {
                std::fs::remove_file(&entry).unwrap();
                went.send(()).unwrap();
                let _ = held.recv();
            }
            wants(&dirs)
        });
        gone.recv_timeout(Duration::from_secs(30)).unwrap();
        assert!(!h.state.apps_watch.watch.drain(), "no watch is taken in");
        drop(land);
        h.until("a scan is due", |s| {
            s.apps_watch.settle.is_some() || s.apps_watch.scanning
        });
    }

    #[test]
    fn entries_three_folders_down_leave_the_index_each_time_they_go() {
        let apps = reprisexdg::data_home()
            .expect("a data home")
            .join("applications");
        let top = apps.join("wine-again");
        let deep = top.join("Programs/Npp");
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        setup(&mut h.state);
        h.until("the watch is synced", |s| !s.apps_watch.watch.syncing());
        let indexed =
            |s: &State| (s.app_index.iter()).any(|a| a.id.as_str().starts_with("wine-again-"));
        for round in ["the first time", "made again"] {
            std::fs::create_dir_all(&deep).unwrap();
            let text = "[Desktop Entry]\nType=Application\nName=Npp\nExec=true\n";
            std::fs::write(deep.join("Npp.desktop"), text).unwrap();
            h.until(&format!("{round}: indexed"), indexed);
            std::fs::remove_file(deep.join("Npp.desktop")).unwrap();
            h.until(&format!("{round}: the entry gone"), |s| !indexed(s));
            std::fs::write(deep.join("Npp.desktop"), text).unwrap();
            h.until(&format!("{round}: indexed again"), indexed);
            std::fs::remove_dir_all(&top).unwrap();
            h.until(&format!("{round}: the folders gone"), |s| !indexed(s));
        }
    }

    #[test]
    fn removing_an_entry_that_is_gone_already_scans_again() {
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        let id = "wine-Programs-Gone-Gone.desktop".parse().unwrap();
        let text = "[Desktop Entry]\nType=Application\nName=Gone\nExec=true\n";
        let app = reprisefs::apps::parse_desktop(text, &id).unwrap();
        let file = crate::harness::scratch().join("appindex-gone/Gone.desktop");
        let left = reprisefs::wine::Leftover {
            name: "Gone".into(),
            file: file.clone(),
        };
        let ways: [fn(&mut State, reprisefs::wine::Leftover); 2] = [
            |s, left| s.recycle_leftovers(vec![left]),
            |s, left| s.recycle_icon(left.file),
        ];
        for remove in ways {
            h.state.app_index = vec![app.clone()];
            remove(&mut h.state, left.clone());
            h.until("the entry left the index", |s| {
                !s.app_index.iter().any(|a| a.id == id)
            });
            assert!(h.state.dialogs.views.is_empty(), "nothing more is asked");
        }
        let link = crate::harness::scratch().join("appindex-dead-link.desktop");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        let gone = crate::desktopview::entry_gone;
        assert!(gone(&file) && !gone(&link), "a dead link goes to the bin");
    }

    /// The hanging lookup stands in for a stat on a mount that stopped answering.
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

        drop(answer);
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
