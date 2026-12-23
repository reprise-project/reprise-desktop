//! The desktop's file jobs run in Explorer, each in a `reprise-explorer` process of its own that
//! asks, shows the progress dialog and says why it stopped: a drop's or paste's put (`--put`), a
//! drop onto a zip (`--add-to-zip`), a delete (`--delete`), Empty Recycle Bin (`--empty-bin`), Send To's zip (`--zip`), an archive's
//! Extract rows (`--extract`), the Rotate rows (`--rotate`), a zip's password rows (`--zip-password`), New >
//! Shortcut's wizard (`--new-shortcut`) and an Undo that is more than a desktop New or rename
//! (`--undo`). Each records its own undo entry.
//!
//! The desktop keeps the processes it started. A put onto the desktop names the icons it will
//! land; when the desktop's scan first finds one, it takes its cell (a put onto a cell) and is
//! selected: a scan's first landing in place of what was, the rest beside it. The wizard's
//! launcher, whose name only the wizard learns, is the first new `.desktop` icon a scan finds; it
//! lands selected, out of rename, as the wizard already named it. A landing leaves the
//! selection alone once the user changed it since the put started. A move's cut files leave the
//! clipboard once its process has ended, those it moved only.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use reprisefs::names::{numbered, numbered_folder, paren};
use reprisefs::ops::DropOp;
use reprisefs::undo::EntryId;
use reprisekit::tr;

use crate::compositor::State;
use crate::desktopview::DeskCell;
use crate::dragview::Found;

/// The program that runs the jobs.
const EXPLORER: &str = "reprise-explorer";
const EXPLORER_APP: reprisefs::apps::AppId = reprisefs::apps::AppId::from_static(EXPLORER);

/// How long a job's icons may still land once its process has ended: the desktop's scan that
/// finds the last of them can come after the exit.
const LAND_AFTER_END: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Put(DropOp),
    Delete,
    Empty,
    Zip,
    AddToZip,
    Extract,
    ZipPassword,
    Undo,
    Rotate,
    NewShortcut,
}

impl What {
    /// The title of the box that says the job did not start.
    fn failure_title(self) -> String {
        match self {
            What::Put(op) => op.failure_title(),
            What::Delete | What::Empty => tr!("dlg-job-delete-failed"),
            What::Zip | What::AddToZip => reprisefs::compress::failure_title(),
            What::Extract => reprisefs::extract::failure_title(),
            What::ZipPassword => reprisefs::compress::failure_title(),
            What::Undo => tr!("dlg-job-undo"),
            What::Rotate => tr!("dlg-job-rotate-failed"),
            What::NewShortcut => tr!("dlg-job-new-shortcut"),
        }
    }
}

pub struct Job {
    pub pid: u32,
    pub what: What,
    /// The command line after the program's name.
    pub args: Vec<OsString>,
    /// The desktop icons the job lands by name, each with its cell when it was put onto one.
    landings: Vec<(String, Option<DeskCell>)>,
    /// New > Shortcut's launcher, not landed yet, with its cell.
    launcher: Option<Option<DeskCell>>,
    /// One of `landings` has landed, so the next joins the selection.
    selected: bool,
    /// The desktop's selection, by name, when the put started.
    picked: BTreeSet<String>,
    /// A move's sources, handed to [`State::cut_moved`] once the process has ended.
    moving: Vec<PathBuf>,
    /// When the desktop first saw the process gone.
    ended: Option<Instant>,
}

#[derive(Default)]
pub struct FileJobs {
    pub jobs: Vec<Job>,
    /// The selection, by name, the last landing left.
    landed: Option<BTreeSet<String>>,
}

impl FileJobs {
    /// The jobs whose process still runs.
    fn running(&self) -> impl Iterator<Item = &Job> {
        (self.jobs.iter()).filter(|j| crate::spawn::running(j.pid))
    }
}

/// The names Explorer's put of `sources` lands them under in the desktop folder, numbered past
/// `existing` and each other; where it asks to replace, the name Keep Both gives it, and None for a
/// bin item whose record is missing or unreadable. A move of Recycle Bin items alone restores each
/// under the name `found` holds for it; a move with any other file moves every one plainly.
/// `same_dir` tells a source in the desktop folder.
pub(crate) fn landing_names(
    sources: &[&Path],
    op: DropOp,
    same_dir: impl Fn(&Path) -> bool,
    existing: &[String],
    found: &Found,
) -> Vec<Option<String>> {
    let restores = op == DropOp::Move && sources.iter().all(|s| found.binned.contains_key(*s));
    let mut taken = existing.to_vec();
    let number = |src: &Path, name: String, taken: &mut Vec<String>| {
        let free = |n: &OsString| taken.iter().all(|t| n != t.as_str());
        // A restore numbers a folder before its last dot, as it does a file.
        let first = match !restores && found.folders.contains(src) {
            true => numbered_folder(name.as_ref(), paren).find(free),
            false => numbered(name.as_ref(), paren).find(free),
        };
        let name = first.map_or(name, |n| n.to_string_lossy().into_owned());
        taken.push(name.clone());
        name
    };
    let mut names = vec![None; sources.len()];
    // Those asked about: Keep Both puts them last. A later one of the same name is not asked about.
    let mut asked: Vec<(usize, String)> = Vec::new();
    for (i, src) in sources.iter().enumerate() {
        let name = match restores {
            true => found.binned[*src].clone(),
            false => landing_name(src, op, same_dir(src), &taken),
        };
        match name {
            Some(name) if existing.contains(&name) && asked.iter().all(|(_, n)| *n != name) => {
                asked.push((i, name));
            }
            name => names[i] = name.map(|n| number(src, n, &mut taken)),
        }
    }
    for (i, name) in asked {
        names[i] = Some(number(sources[i], name, &mut taken));
    }
    names
}

/// The name Explorer's put of `src` lands under in the desktop folder: a shortcut or a copy beside
/// its source numbered past `existing`, a copy or move from elsewhere its own.
fn landing_name(src: &Path, op: DropOp, same_dir: bool, existing: &[String]) -> Option<String> {
    let file = src.file_name()?.to_string_lossy().into_owned();
    match op {
        DropOp::Shortcut => Some(format!(
            "{}.desktop",
            reprisefs::names::shortcut_name(&file, existing)
        )),
        DropOp::Copy if same_dir => Some(reprisefs::names::copy_name(&file, existing)),
        DropOp::Copy | DropOp::Move => Some(file),
    }
}

impl State {
    /// `sources` copied, moved or linked into `dir` by Explorer; `landings` are the desktop
    /// icons it will land and their cells.
    pub(crate) fn put_files(
        &mut self,
        dir: &Path,
        op: DropOp,
        sources: Vec<PathBuf>,
        landings: Vec<(String, Option<DeskCell>)>,
    ) {
        if sources.is_empty() {
            return;
        }
        let mut args: Vec<OsString> = ["--put", op.arg()].map(OsString::from).into();
        args.push(dir.into());
        args.push("--".into());
        args.extend(sources.iter().map(OsString::from));
        let moving = match op {
            DropOp::Move => sources,
            _ => Vec::new(),
        };
        self.file_job(What::Put(op), args, landings, moving);
    }

    /// Delete on `paths` in Explorer, asked first as the Recycle Bin settings say; Shift+Delete
    /// with `erase`.
    pub(crate) fn delete_files(&mut self, paths: Vec<PathBuf>, erase: bool) {
        if paths.is_empty() {
            return;
        }
        let mut args = vec![OsString::from("--delete")];
        if erase {
            args.push("--erase".into());
        }
        args.extend(paths.into_iter().map(OsString::from));
        self.file_job(What::Delete, args, Vec::new(), Vec::new());
    }

    /// Whether window `w` is one of a desktop delete or Empty Recycle Bin job, which asks and
    /// works for the desktop.
    pub(crate) fn delete_job_window(&self, w: crate::window::WindowId) -> bool {
        let mut jobs = (self.filejobs.running())
            .filter(|j| matches!(j.what, What::Delete | What::Empty))
            .peekable();
        if jobs.peek().is_none() {
            return false;
        }
        let pid = self.client_pid(w);
        jobs.any(|j| Some(j.pid as i32) == pid)
    }

    /// Empty Recycle Bin in Explorer, which asks first. While one runs, its window comes to the
    /// front instead.
    pub fn empty_bin(&mut self) {
        let running = self.filejobs.running().find(|j| j.what == What::Empty);
        if let Some(pid) = running.map(|j| j.pid as i32) {
            let shown = (self.windows.iter())
                .filter(|w| w.mapped)
                .map(|w| w.id)
                .find(|&w| self.client_pid(w) == Some(pid));
            if let Some(w) = shown {
                self.bring_up(w);
            }
            return;
        }
        self.file_job(
            What::Empty,
            vec!["--empty-bin".into()],
            Vec::new(),
            Vec::new(),
        );
    }

    /// Send To > Compressed (zipped) Folder on `paths` in Explorer.
    pub(crate) fn zip_files(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let args = std::iter::once("--zip".into())
            .chain(paths.into_iter().map(OsString::from))
            .collect();
        self.file_job(What::Zip, args, Vec::new(), Vec::new());
    }

    /// An archive's Extract All..., Extract Here or Extract to (`at`) on `paths`, in Explorer.
    pub(crate) fn extract_files(&mut self, at: reprisefs::extract::ExtractAt, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let args = ["--extract".into(), at.arg().into()]
            .into_iter()
            .chain(paths.into_iter().map(OsString::from))
            .collect();
        self.file_job(What::Extract, args, Vec::new(), Vec::new());
    }

    /// Rotate Clockwise (`cw`) or Counterclockwise on the pictures `paths` in Explorer.
    pub(crate) fn rotate_files(&mut self, paths: Vec<PathBuf>, cw: bool) {
        if paths.is_empty() {
            return;
        }
        let args = ["--rotate", if cw { "cw" } else { "ccw" }]
            .into_iter()
            .map(OsString::from)
            .chain(paths.into_iter().map(OsString::from))
            .collect();
        self.file_job(What::Rotate, args, Vec::new(), Vec::new());
    }

    /// Add a Password..., Remove Password... or Change Password... (`rekey`) on the zip `zip`, in
    /// Explorer, which says first why the zip cannot take it.
    pub(crate) fn zip_password(&mut self, rekey: reprisefs::zipwrite::Rekey, zip: PathBuf) {
        let args = vec!["--zip-password".into(), rekey.arg().into(), zip.into()];
        self.file_job(What::ZipPassword, args, Vec::new(), Vec::new());
    }

    /// Copies of `sources` dropped onto the zip `zip`, in Explorer.
    pub(crate) fn add_to_zip(&mut self, zip: &Path, sources: Vec<PathBuf>) {
        if sources.is_empty() {
            return;
        }
        let mut args: Vec<OsString> = vec!["--add-to-zip".into(), zip.into(), "--".into()];
        args.extend(sources.into_iter().map(OsString::from));
        self.file_job(What::AddToZip, args, Vec::new(), Vec::new());
    }

    /// Undo of `entry` in Explorer, which shows its progress and can cancel it; nothing once
    /// another entry is on top, or while one runs. The desktop icons named `restored` land
    /// selected, as a put's do.
    pub(crate) fn undo_in_explorer(&mut self, entry: EntryId, restored: Vec<String>) {
        if !self.undo_job_running() {
            let args = vec!["--undo".into(), entry.to_string().into()];
            let landings = restored.into_iter().map(|n| (n, None)).collect();
            self.file_job(What::Undo, args, landings, Vec::new());
        }
    }

    /// New > Shortcut's wizard in Explorer, writing into the desktop folder; the launcher lands in
    /// the cell under `at`.
    pub(crate) fn new_shortcut(&mut self, at: Option<(i32, i32)>) {
        if !self.config.desktop_icons {
            return;
        }
        let Some(dir) = self.desktop.as_ref().map(|v| v.dir.clone()) else {
            return;
        };
        let cell = at.and_then(|(x, y)| self.desk_cell_at(x, y));
        let args = vec!["--new-shortcut".into(), dir.into()];
        self.file_job_at(What::NewShortcut, args, Vec::new(), Vec::new(), cell);
    }

    /// Whether an Undo runs in Explorer, or a Rotate, whose own entry comes on top of the history
    /// only at its end.
    pub(crate) fn undo_job_running(&self) -> bool {
        (self.filejobs.running()).any(|j| matches!(j.what, What::Undo | What::Rotate))
    }

    fn file_job(
        &mut self,
        what: What,
        args: Vec<OsString>,
        landings: Vec<(String, Option<DeskCell>)>,
        moving: Vec<PathBuf>,
    ) {
        self.file_job_at(what, args, landings, moving, None);
    }

    /// [`Self::file_job`], New > Shortcut's launcher landing in `cell`.
    fn file_job_at(
        &mut self,
        what: What,
        args: Vec<OsString>,
        landings: Vec<(String, Option<DeskCell>)>,
        moving: Vec<PathBuf>,
        cell: Option<DeskCell>,
    ) {
        let argv: Vec<&std::ffi::OsStr> = std::iter::once(EXPLORER.as_ref())
            .chain(args.iter().map(|a| a.as_os_str()))
            .collect();
        let launch = self.new_launch();
        match crate::spawn::try_spawn_argv_in(
            &argv,
            Some(&EXPLORER_APP),
            None,
            &self.env,
            Some(&launch),
        ) {
            Ok(Some(pid)) => {
                let picked = (self.desktop.as_ref())
                    .filter(|_| !landings.is_empty() || what == What::NewShortcut)
                    .map(selected_names)
                    .unwrap_or_default();
                let launcher = (what == What::NewShortcut).then_some(cell);
                let job = Job {
                    pid,
                    what,
                    args,
                    landings,
                    launcher,
                    selected: false,
                    picked,
                    moving,
                    ended: None,
                };
                log::info!("desktop: file job in pid {pid}: {:?}", job.args);
                self.filejobs.jobs.push(job);
            }
            Ok(None) => {}
            Err(e) => {
                log::error!("desktop: {argv:?}: {e}");
                let text = tr!("dlg-job-explorer-failed", error = e.to_string());
                self.open_dialog(crate::dialog::Dialog::error(&what.failure_title(), text));
            }
        }
    }

    /// Moves whose process has ended hand their cut files to [`State::cut_moved`]: a file gone
    /// from where it was moved, and one still there (a cancelled or failed move) stays cut.
    pub(crate) fn file_jobs_ended(&mut self) {
        let moving: Vec<PathBuf> = (self.filejobs.jobs.iter_mut())
            .filter(|j| !crate::spawn::running(j.pid))
            .flat_map(|j| std::mem::take(&mut j.moving))
            .collect();
        if moving.is_empty() {
            return;
        }
        self.spawn_fs_job(move || {
            let moved: Vec<PathBuf> = (moving.into_iter())
                .filter(|p| std::fs::symlink_metadata(p).is_err())
                .collect();
            Box::new(move |state: &mut State| state.cut_moved(&moved))
        });
    }

    /// A desktop scan found `fresh`, names it did not list before: the jobs' icons among them
    /// take their cells and are selected while the selection is the one their put started with,
    /// or the one their last landing left. Jobs whose process ended a while ago are let go.
    pub(crate) fn land_job_icons(&mut self, fresh: &[String]) {
        self.file_jobs_ended();
        let shown = self
            .desktop
            .as_ref()
            .map(selected_names)
            .unwrap_or_default();
        let ours = self.filejobs.landed.as_ref() == Some(&shown);
        let mut landed = Vec::new();
        let now = Instant::now();
        for j in &mut self.filejobs.jobs {
            let first = !j.selected;
            let select = if first { j.picked == shown } else { ours };
            j.landings.retain(|(name, cell)| {
                let found = fresh.contains(name);
                if found {
                    landed.push((name.clone(), cell.clone(), select.then_some(first)));
                    j.selected = true;
                }
                !found
            });
            if let Some(cell) = j.launcher.clone()
                && let Some(name) =
                    (fresh.iter()).find(|n| reprisefs::apps::DesktopId::from_file_name(n).is_some())
            {
                landed.push((name.clone(), cell, select.then_some(first)));
                j.selected = true;
                j.launcher = None;
            }
            if j.ended.is_none() && !crate::spawn::running(j.pid) {
                j.ended = Some(now);
            }
        }
        (self.filejobs.jobs).retain(|j| {
            j.ended
                .is_none_or(|t| now.duration_since(t) < LAND_AFTER_END)
        });
        let mut replaced = false;
        for (name, cell, select) in landed {
            if let Some(cell) = cell {
                self.land_icon(&name, cell);
            }
            let Some(view) = self.desktop.as_mut() else {
                continue;
            };
            let (Some(first), Some(i)) = (select, view.entries.iter().position(|e| e.name == name))
            else {
                continue;
            };
            if first && !replaced {
                view.selection.set_only(Some(i));
                replaced = true;
            } else {
                view.selection.set.insert(i);
            }
            self.filejobs.landed = Some(selected_names(view));
        }
    }
}

/// The names of the desktop's selected icons.
fn selected_names(view: &crate::desktopview::DesktopView) -> BTreeSet<String> {
    (view.selection.set.iter())
        .filter_map(|&i| view.entries.get(i))
        .map(|e| e.name.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_desktop_delete_asks_without_a_task_button_and_its_progress_window_has_one() {
        crate::spawn::record();
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state
            .delete_files(vec![PathBuf::from("/tmp/a.txt")], false);
        let mut sleeper = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("sleep");
        crate::spawn::adopt(sleeper.id() as libc::pid_t, "sleep");
        h.state.filejobs.jobs[0].pid = sleeper.id();
        let mut c = h.connect_as(sleeper.id() as i32);
        let button = |h: &crate::harness::Harness, id| {
            (h.state.win(id)).is_some_and(|w| h.state.has_task_button(w))
        };

        let confirm = h.map_modal_of(&mut c, "reprise-explorer", None, (300, 120));
        h.state.set_tag(confirm.id, "prompt");
        assert!(
            !button(&h, confirm.id),
            "Confirm File Delete asks for the desktop"
        );
        c.destroy(confirm);
        h.roundtrip(&mut c);
        let progress = h.map_dialog(&mut c, "reprise-explorer", None, "prompt", (400, 160));
        assert!(
            button(&h, progress.id),
            "the progress window keeps its button"
        );

        let _ = sleeper.kill();
        let _ = sleeper.wait();
        crate::spawn::reap_children();
    }

    #[test]
    fn a_put_predicts_the_name_explorer_lands_the_icon_under() {
        let src = Path::new("/home/u/Documents/a.txt");
        let taken = ["Copy of a.txt".to_string()];
        assert_eq!(
            landing_name(src, DropOp::Move, false, &[]).as_deref(),
            Some("a.txt")
        );
        assert_eq!(
            landing_name(src, DropOp::Copy, true, &[]).as_deref(),
            Some("Copy of a.txt"),
            "a copy beside its source"
        );
        assert_eq!(
            landing_name(src, DropOp::Copy, true, &taken).as_deref(),
            Some("Copy of a (2).txt"),
            "a copy beside its source numbered past a taken name"
        );
        let link = Path::new("/home/u/Desktop/notes.desktop");
        assert_eq!(
            landing_name(link, DropOp::Shortcut, true, &[]).as_deref(),
            Some("Shortcut to notes.desktop")
        );
        let a2 = Path::new("/home/u/.local/share/Trash/files/a.2.txt");
        let b = Path::new("/home/u/.local/share/Trash/files/b.txt");
        let lost = Path::new("/home/u/.local/share/Trash/files/c.txt");
        let plain = Path::new("/home/u/Documents/d.txt");
        let binned = std::collections::HashMap::from([
            (a2.to_path_buf(), Some("a.txt".to_string())),
            (b.to_path_buf(), Some("b.txt".to_string())),
            (lost.to_path_buf(), None),
        ]);
        let found = Found {
            binned,
            ..Found::default()
        };
        let names = |sources: &[&Path], op, existing: &[String]| {
            landing_names(sources, op, |_| false, existing, &found)
        };
        assert_eq!(
            names(&[a2, lost], DropOp::Move, &[]),
            [Some("a.txt".into()), None],
            "a restore lands under the record's name, and one of an unreadable record fails"
        );
        assert_eq!(
            names(&[a2, b], DropOp::Move, &["b.txt".into()]),
            [Some("a.txt".into()), Some("b (2).txt".into())],
            "a restore onto a taken name lands there with Keep Both"
        );
        let numbered = Path::new("/home/u/Documents/d (2).txt");
        assert_eq!(
            names(&[plain, numbered], DropOp::Copy, &["d.txt".into()]),
            [Some("d (3).txt".into()), Some("d (2).txt".into())],
            "Keep Both numbers d.txt once the others have their names"
        );
        let other = Path::new("/home/u/Music/d.txt");
        assert_eq!(
            names(&[plain, other], DropOp::Copy, &["d.txt".into()]),
            [Some("d (3).txt".into()), Some("d (2).txt".into())],
            "a second d.txt is not asked about, so it takes the first number"
        );
        assert_eq!(
            names(&[a2, plain], DropOp::Move, &[]),
            [Some("a.2.txt".into()), Some("d.txt".into())],
            "a bin item moved with a plain file keeps its name in the bin"
        );
        assert_eq!(
            names(&[a2], DropOp::Copy, &[]),
            [Some("a.2.txt".into())],
            "a copy of a bin item keeps its name in the bin"
        );
    }
}
