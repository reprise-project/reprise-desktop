//! The documents a program opens and saves, added to the session's `recently-used.xbel` under
//! its own desktop entry, so Recent Items, its taskbar button's jump list and its File menu show
//! them.
//!
//! The File menu lists what the session's file holds, read on the worker thread that records:
//! after each record, on [`Recent::reread`] and, once the program's loop runs, whenever the file
//! changes. The program takes the read on its loop's `Event::Wake` through [`Recent::wake`].

use crate::Waker;
use reprisefs::apps::{AppEntry, DesktopId};
use reprisefs::folderwatch::{AllAdder, Watch};
use reprisefs::recent::RecentFiles;
use reprisekit::controls::menu::{MenuItem, MenuTree};
use reprisekit::text::escape_mnemonic;
use reprisekit::tr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, mpsc};
use std::time::Duration;

/// Records and reads on one worker thread, started at the first record or reread. Dropping it
/// waits up to [`EXIT_WAIT`] for the records queued, so a save made while the program closes
/// lands.
pub struct Recent {
    desktop: DesktopId,
    /// None records nothing.
    xbel: Option<PathBuf>,
    worker: Option<Worker>,
    reads: (mpsc::Sender<Vec<PathBuf>>, mpsc::Receiver<Vec<PathBuf>>),
    files: Vec<PathBuf>,
    /// Set once the program's loop runs.
    waker: Arc<OnceLock<Waker>>,
    watch: Option<Watch>,
}

impl std::fmt::Debug for Recent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recent")
            .field("desktop", &self.desktop)
            .field("xbel", &self.xbel)
            .field("files", &self.files)
            .finish_non_exhaustive()
    }
}

enum Job {
    Record(PathBuf),
    Read,
    /// Watch the xbel file: adding the watch walks its folders, which blocks on a dead mount.
    Watch(AllAdder),
}

#[derive(Debug)]
struct Worker {
    jobs: mpsc::Sender<Job>,
    /// Disconnects when the worker ends.
    done: mpsc::Receiver<()>,
}

/// Past the xbel lock's own two seconds, so a record waiting on the lock lands or gives up first.
const EXIT_WAIT: Duration = Duration::from_secs(3);

impl Recent {
    /// For the program of desktop file `desktop` (`reprise-notepad.desktop`), into the session's
    /// file.
    pub fn new(desktop: &str) -> Recent {
        Recent::at(desktop, reprisefs::recent::xbel_path())
    }

    /// [`Recent::new`] into the xbel file at `xbel`.
    pub fn at(desktop: &str, xbel: Option<PathBuf>) -> Recent {
        let desktop = DesktopId::named(desktop).expect("a desktop file name");
        Recent {
            desktop,
            xbel,
            worker: None,
            reads: mpsc::channel(),
            files: Vec::new(),
            waker: Arc::default(),
            watch: None,
        }
    }

    /// Wake the program's loop with each read from now on, read, and read again whenever the
    /// session's file changes. Nothing without a file.
    pub fn start(&mut self, waker: Waker) {
        let _ = self.waker.set(waker);
        if self.xbel.is_none() {
            return;
        }
        let wake = self.waker.clone();
        let watch = Watch::new(move || {
            if let Some(w) = wake.get() {
                w.wake();
            }
        });
        match watch {
            Ok(mut w) => {
                self.send(Job::Watch(w.watch_all_later()));
                self.watch = Some(w);
            }
            Err(e) => log::warn!("recent files: the file is not watched: {e}"),
        }
        self.reread();
    }

    /// Up to [`MENU_FILES`] existing files this program opened or saved, newest first, for its
    /// File menu, as last read: none while `[privacy] recent_files` is off.
    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }

    /// Read the session's file again, which another program may have written to or cleared.
    pub fn reread(&mut self) {
        self.send(Job::Read);
    }

    /// Take the latest read, and read again if the session's file changed; whether
    /// [`Recent::files`] changed.
    pub fn wake(&mut self) -> bool {
        if self.watch.as_mut().is_some_and(Watch::take_changed) {
            self.reread();
        }
        match self.reads.1.try_iter().last() {
            Some(files) if files != self.files => {
                self.files = files;
                true
            }
            _ => false,
        }
    }

    /// Queues `path`, unless `[privacy] recent_files` is off.
    pub fn record(&mut self, path: &Path) {
        if repriseconf::current().recent_files {
            self.send(Job::Record(path.to_path_buf()));
        }
    }

    fn send(&mut self, job: Job) {
        let Some(xbel) = &self.xbel else {
            return;
        };
        if self.worker.is_none() {
            let to = (self.reads.0.clone(), self.waker.clone());
            self.worker = spawn(xbel.clone(), self.desktop.clone(), to);
        }
        if let Some(w) = &self.worker
            && w.jobs.send(job).is_err()
        {
            log::warn!("recent files: the recording thread is gone");
            self.worker = None;
        }
    }

    /// Waits for the records and reads queued, and takes the last read.
    pub fn settle(&mut self) {
        self.finish(None);
        self.wake();
    }

    fn finish(&mut self, limit: Option<Duration>) {
        let Some(Worker { jobs, done }) = self.worker.take() else {
            return;
        };
        drop(jobs);
        let Some(limit) = limit else {
            let _ = done.recv();
            return;
        };
        if let Err(mpsc::RecvTimeoutError::Timeout) = done.recv_timeout(limit) {
            log::warn!("recent files: gave up waiting on the records queued");
        }
    }
}

/// The most files a File menu lists.
pub const MENU_FILES: usize = 4;

/// A File menu's recent files, listed above Exit with a separator after them: their rows start
/// at `first`, the row Exit takes while there are none.
#[derive(Debug)]
pub struct MenuFiles {
    first: usize,
    files: Vec<PathBuf>,
}

impl MenuFiles {
    pub fn new(first: usize) -> MenuFiles {
        MenuFiles {
            first,
            files: Vec::new(),
        }
    }

    /// The row Exit is on.
    pub fn exit_row(&self) -> usize {
        match self.files.len() {
            0 => self.first,
            n => self.first + n + 1,
        }
    }

    /// The file row `row` opens.
    pub fn file_at(&self, row: usize) -> Option<&Path> {
        let i = row.checked_sub(self.first)?;
        self.files.get(i).map(PathBuf::as_path)
    }

    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }

    /// List `files` in `menu`, the File menu, in place of those listed: "&1 letter.txt" and on,
    /// with the folder's name after a name two files share. Whether the rows changed.
    pub fn show(&mut self, menu: &mut MenuTree, files: &[PathBuf]) -> bool {
        if self.files == files {
            return false;
        }
        let names: Vec<String> = files.iter().map(|p| shown(p)).collect();
        let rows = (files.iter().zip(&names).enumerate())
            .map(|(i, (p, name))| {
                let n = i as i64 + 1;
                let twins = names.iter().filter(|o| *o == name).count();
                let name = escape_mnemonic(name);
                let label = match twins {
                    1 => tr!("menu-recent-file", n = n, name = name),
                    _ => {
                        let folder = escape_mnemonic(&p.parent().map(shown).unwrap_or_default());
                        tr!("menu-recent-file-in", n = n, name = name, folder = folder)
                    }
                };
                MenuItem::item(&label)
            })
            .chain((!files.is_empty()).then_some(MenuItem::Separator))
            .collect();
        menu.splice(self.first..self.exit_row(), rows);
        self.files = files.to_vec();
        true
    }
}

/// The last part of `p` as a menu shows it, without control characters.
fn shown(p: &Path) -> String {
    let last = p.file_name().unwrap_or(p.as_os_str());
    last.to_string_lossy()
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}

impl Drop for Recent {
    fn drop(&mut self) {
        self.finish(Some(EXIT_WAIT));
    }
}

/// Where the worker sends each read: the program's channel and its loop's waker.
type ReadsTo = (mpsc::Sender<Vec<PathBuf>>, Arc<OnceLock<Waker>>);

fn spawn(xbel: PathBuf, desktop: DesktopId, (reads, waker): ReadsTo) -> Option<Worker> {
    let (jobs, queued) = mpsc::channel::<Job>();
    let (ended, done) = mpsc::channel::<()>();
    let spawned = std::thread::Builder::new()
        .name("recent files".into())
        .spawn(move || {
            let _ended = ended;
            let entry = own_entry(&desktop);
            let mut globs = None;
            let mut list = RecentFiles::at(Some(xbel.clone()));
            while let Ok(first) = queued.recv() {
                let mut batch: Vec<PathBuf> = Vec::new();
                for job in std::iter::once(first).chain(queued.try_iter()) {
                    match job {
                        Job::Record(p) => {
                            batch.retain(|q| *q != p);
                            batch.push(p);
                        }
                        Job::Read => {}
                        Job::Watch(add) => {
                            let dir = xbel.parent().map(Path::to_path_buf).unwrap_or_default();
                            add.run(&[(dir, xbel.file_name().map(Into::into))]);
                        }
                    }
                }
                if !batch.is_empty() {
                    let globs = globs.get_or_insert_with(reprisefs::apps::mime_globs);
                    let mimes: Vec<_> = (batch.iter())
                        .map(|p| reprisefs::apps::mime_of_in(globs, p))
                        .collect();
                    let opened: Vec<_> = (batch.iter().zip(&mimes))
                        .map(|(p, m)| (p.as_path(), Some(&entry), m.as_deref()))
                        .collect();
                    if let Err(e) = reprisefs::recent::record_at(&xbel, &opened) {
                        log::warn!("recent files: could not record {batch:?}: {e}");
                    }
                }
                let files = match repriseconf::current().recent_files {
                    true => list.for_app(MENU_FILES, &entry),
                    false => Vec::new(),
                };
                if reads.send(files).is_ok()
                    && let Some(w) = waker.get()
                {
                    w.wake();
                }
            }
        });
    match spawned {
        Ok(_) => Some(Worker { jobs, done }),
        Err(e) => {
            log::warn!("recent files: no thread to record with ({e})");
            None
        }
    }
}

/// The installed entry of `desktop`, else one named and run as the file's stem, the program the
/// installed one runs.
fn own_entry(desktop: &DesktopId) -> AppEntry {
    let installed = reprisefs::apps::find_file(desktop)
        .and_then(|f| reprisefs::apps::read_desktop_file(&f).ok())
        .and_then(|text| reprisefs::apps::parse_desktop_any(&text, desktop));
    installed.unwrap_or_else(|| {
        let stem = desktop.stem().to_string();
        AppEntry {
            plain_name: None,
            exec_line: format!("{stem} %f"),
            name: stem,
            terminal: false,
            id: desktop.clone(),
            icon: None,
            startup_wm_class: None,
            categories: Vec::new(),
            mime_types: Vec::new(),
            shown: true,
            path: None,
            actions: Vec::new(),
            dbus_activatable: false,
            origin: None,
            added_from: None,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(menu: &MenuTree) -> Vec<String> {
        (menu.items().iter())
            .map(|i| match i {
                MenuItem::Entry { label, .. } => label.clone(),
                _ => "-".into(),
            })
            .collect()
    }

    /// `names` written in `dir` and recorded by Notepad one after another, each record read back.
    fn recorded(recent: &mut Recent, dir: &Path, names: &[&str]) -> Vec<PathBuf> {
        (names.iter())
            .map(|n| {
                let p = dir.join(n);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(&p, "").unwrap();
                recent.record(&p);
                recent.settle();
                p
            })
            .collect()
    }

    #[test]
    fn the_file_menu_lists_the_program_s_four_newest_files_above_exit() {
        let dir = tempfile::tempdir().unwrap();
        let xbel = dir.path().join("recently-used.xbel");
        let other = dir.path().join("other.txt");
        std::fs::write(&other, "").unwrap();
        let theirs = own_entry(&DesktopId::named("org.example.Other.desktop").unwrap());
        reprisefs::recent::record_at(&xbel, &[(&other, Some(&theirs), None)]).unwrap();
        let mut recent = Recent::at("reprise-notepad.desktop", Some(xbel.clone()));
        let names = ["a.txt", "b.txt", "c.txt", "d.txt", "e & f.txt"];
        let docs = recorded(&mut recent, dir.path(), &names);
        let newest: Vec<_> = docs.iter().rev().take(4).cloned().collect();
        assert_eq!(recent.files(), newest, "newest first, without other.txt");
        recorded(&mut recent, dir.path(), &["b.txt"]);
        assert_eq!(recent.files()[..2], [docs[1].clone(), docs[4].clone()]);

        let mut menu = MenuTree::flat(vec![
            MenuItem::item("&Open"),
            MenuItem::Separator,
            MenuItem::item("E&xit"),
        ]);
        let mut rows = MenuFiles::new(2);
        assert!(rows.show(&mut menu, &newest[..2]));
        assert_eq!(
            labels(&menu),
            ["Open", "-", "1 e & f.txt", "2 d.txt", "-", "Exit"]
        );
        assert_eq!(
            (rows.exit_row(), rows.file_at(3)),
            (5, Some(newest[1].as_path()))
        );
        assert_eq!(rows.file_at(4), None);
        assert!(
            !rows.show(&mut menu, &newest[..2]),
            "the same files leave the rows"
        );
        rows.show(&mut menu, &[]);
        assert_eq!(labels(&menu), ["Open", "-", "Exit"]);
        assert_eq!(rows.exit_row(), 2);
    }

    #[test]
    fn clear_recent_items_empties_the_list_at_the_next_reread() {
        let dir = tempfile::tempdir().unwrap();
        let xbel = dir.path().join("recently-used.xbel");
        let mut recent = Recent::at("reprise-notepad.desktop", Some(xbel.clone()));
        let docs = recorded(&mut recent, dir.path(), &["a.txt"]);
        assert_eq!(recent.files(), docs);
        reprisefs::recent::clear_at(&xbel).unwrap();
        recent.reread();
        recent.settle();
        assert_eq!(recent.files(), [] as [PathBuf; 0]);
    }

    #[test]
    fn once_started_a_cleared_file_empties_the_list_without_a_reread() {
        let dir = tempfile::tempdir().unwrap();
        let xbel = dir.path().join("recently-used.xbel");
        let mut recent = Recent::at("reprise-notepad.desktop", Some(xbel.clone()));
        recorded(&mut recent, dir.path(), &["a.txt"]);
        recent.start(Waker::noop());
        recent.settle();
        assert_eq!(recent.files().len(), 1);
        reprisefs::recent::clear_at(&xbel).unwrap();
        let by = std::time::Instant::now() + Duration::from_secs(10);
        while !recent.files().is_empty() && std::time::Instant::now() < by {
            std::thread::sleep(Duration::from_millis(20));
            recent.wake();
        }
        assert_eq!(recent.files(), [] as [PathBuf; 0]);
    }

    #[test]
    fn a_copy_out_of_a_compressed_folder_is_left_out_and_a_dotted_path_listed_once() {
        let dir = tempfile::tempdir().unwrap();
        let xbel = dir.path().join("recently-used.xbel");
        let mut recent = Recent::at("reprise-notepad.desktop", Some(xbel));
        let scratch = reprisefs::archive::scratch(&reprisefs::archive::Store::Cache).unwrap();
        recorded(&mut recent, &scratch, &["inside.txt"]);
        let docs = recorded(&mut recent, dir.path(), &["a.txt"]);
        let dotted = dir.path().join("sub/../a.txt");
        std::fs::create_dir_all(dir.path().join("sub")).unwrap();
        recent.record(&dotted);
        recent.settle();
        std::fs::remove_dir_all(&scratch).unwrap();
        assert_eq!(recent.files(), docs);
    }

    #[test]
    fn two_files_of_one_name_show_their_folders_and_no_control_characters() {
        let mut menu = MenuTree::flat(vec![MenuItem::item("E&xit")]);
        let files = [
            "/home/u/a/notes.txt",
            "/home/u/b/notes.txt",
            "/tmp/x\ty.txt",
        ];
        let files: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
        MenuFiles::new(0).show(&mut menu, &files);
        assert_eq!(
            labels(&menu),
            [
                "1 notes.txt (a)",
                "2 notes.txt (b)",
                "3 xy.txt",
                "-",
                "Exit"
            ]
        );
    }

    #[test]
    fn a_record_queued_as_the_program_ends_lands() {
        let dir = tempfile::tempdir().unwrap();
        let xbel = dir.path().join("recently-used.xbel");
        let docs: Vec<_> = (0..20)
            .map(|i| dir.path().join(format!("{i}.txt")))
            .collect();
        let mut recent = Recent::at("reprise-notepad.desktop", Some(xbel.clone()));
        for d in &docs {
            std::fs::write(d, "").unwrap();
            recent.record(d);
            recent.record(d);
        }
        drop(recent);
        let mut got = reprisefs::recent::RecentFiles::at(Some(xbel)).current(100);
        got.sort();
        let mut want = docs;
        want.sort();
        assert_eq!(got, want);
    }
}
