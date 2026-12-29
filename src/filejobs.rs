//! The desktop's file jobs, each in a `reprise-explorer` process that asks, shows progress, says
//! why it stopped and records its own undo entry.
//!
//! The desktop only selects the icons a job lands and puts them in their cells. The New > Shortcut
//! wizard alone knows its launcher's name, so the first new `.desktop` icon a scan finds counts as
//! its.

use std::collections::{BTreeSet, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use reprisefs::dropdata;
use reprisefs::names::numbered_as;
use reprisefs::ops::{self, DropOp};
use reprisefs::undo::EntryId;
use reprisekit::tr;

use crate::compositor::State;
use crate::desktopview::DeskCell;
use crate::dragview::Found;

const EXPLORER: &str = "reprise-explorer";
const EXPLORER_APP: reprisefs::apps::AppId = reprisefs::apps::AppId::from_static(EXPLORER);

/// The scan that finds a job's last icons can come after its exit.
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
    Undo { redo: bool },
    Rotate,
    NewShortcut,
}

impl What {
    pub(crate) fn failure_title(self) -> String {
        match self {
            What::Put(op) => op.failure_title(),
            What::Delete | What::Empty => reprisekit::kit_tr!("error-deleting"),
            What::Zip | What::AddToZip | What::ZipPassword => reprisefs::compress::failure_title(),
            What::Extract => reprisefs::extract::failure_title(),
            What::Undo { redo: false } => tr!("dlg-job-undo"),
            What::Undo { redo: true } => tr!("dlg-job-redo"),
            What::Rotate => tr!("dlg-job-rotate-failed"),
            What::NewShortcut => tr!("dlg-job-new-shortcut"),
        }
    }
}

pub struct Job {
    pub pid: u32,
    pub what: What,
    /// Without the program's name.
    pub args: Vec<OsString>,
    /// The desktop icons the job makes, each with its cell when it was put onto one.
    landings: Vec<(String, Option<DeskCell>)>,
    /// Where the rename it takes back left an icon and where from, until the icon has its cell back.
    renamed: Option<(PathBuf, PathBuf)>,
    /// New > Shortcut's launcher until it lands, with its cell.
    launcher: Option<Option<DeskCell>>,
    /// One of `landings` has landed, so the next joins the selection.
    selected: bool,
    /// The desktop's selection when the job started; None once the person acted on the one shown.
    picked: Option<BTreeSet<String>>,
    /// Sources of a move, for [`State::cut_moved`] at its end.
    moving: Vec<PathBuf>,
    ended: Option<Instant>,
}

#[derive(Default)]
pub struct FileJobs {
    pub jobs: Vec<Job>,
    /// The selection after the last landing.
    landed: Option<BTreeSet<String>>,
    /// The selected icon that is being renamed, until the person picks one.
    pub(crate) renaming: Option<PathBuf>,
    /// Ctrl+Z, or Ctrl+Y when `true`, was pressed while the job of its kind ran on this entry, and
    /// starts the next one at its end.
    undo_after: Option<(bool, EntryId)>,
}

impl FileJobs {
    fn running(&self) -> impl Iterator<Item = &Job> {
        (self.jobs.iter()).filter(|j| crate::spawn::running(j.pid))
    }

    /// The person picked an icon or opened its menu: what lands from here on leaves the selection
    /// alone, also when they picked the one that stood.
    pub(crate) fn keep_selection(&mut self) {
        self.landed = None;
        self.renaming = None;
        self.jobs.iter_mut().for_each(|j| j.picked = None);
    }
}

/// The names Explorer will give `sources` in the desktop folder, so this must number as Explorer's
/// put does. A name Explorer asks about is taken as Keep Both; None for a bin item without a
/// readable record. Only a move of Recycle Bin items alone restores their old names.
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
        let first = numbered_as(name.as_ref(), found.folders.contains(src)).find(free);
        let name = first.map_or(name, |n| n.to_string_lossy().into_owned());
        taken.push(name.clone());
        name
    };
    let mut names = vec![None; sources.len()];
    // Keep Both numbers these last; Explorer does not ask again for a later one of the same name.
    let mut asked: Vec<(usize, String)> = Vec::new();
    for (i, src) in sources.iter().enumerate() {
        let name = match restores {
            true => found.binned[*src].clone(),
            false => landing_name(src, op, same_dir(src), &taken),
        };
        // A copy beside its source is numbered without a question.
        let asks = op != DropOp::Copy || !same_dir(src);
        match name {
            Some(name)
                if asks && existing.contains(&name) && asked.iter().all(|(_, n)| *n != name) =>
            {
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

fn source_args(sources: &[PathBuf]) -> impl Iterator<Item = OsString> {
    let mark = match sources.iter().any(|p| dropdata::keyed(p)) {
        true => dropdata::KEYED_SOURCES,
        false => "--",
    };
    std::iter::once(mark.into()).chain(sources.iter().map(OsString::from))
}

fn landing_name(src: &Path, op: DropOp, same_dir: bool, existing: &[String]) -> Option<String> {
    let file = src.file_name()?.to_string_lossy().into_owned();
    match op {
        DropOp::Shortcut => {
            Some(format!("{}.desktop", reprisefs::names::shortcut_name(&file, existing)))
        }
        DropOp::Copy if same_dir => {
            let copy = reprisefs::names::copy_name(file.as_ref());
            Some(copy.to_string_lossy().into_owned())
        }
        DropOp::Copy | DropOp::Move => Some(file),
    }
}

impl State {
    /// `landings`: the desktop icons it will make, with their cells.
    pub(crate) fn put_files(
        &mut self,
        into: ops::Target,
        op: DropOp,
        sources: Vec<PathBuf>,
        landings: Vec<(String, Option<DeskCell>)>,
    ) {
        if sources.is_empty() {
            return;
        }
        let mut args: Vec<OsString> = ["--put", op.name()].map(OsString::from).into();
        args.extend([into.shown.into(), into.real.into()]);
        args.extend(source_args(&sources));
        let moving = match op {
            DropOp::Move => sources,
            _ => Vec::new(),
        };
        self.file_job(What::Put(op), args, landings, moving);
    }

    /// Without a path there is no job.
    fn paths_job(&mut self, what: What, flags: &[&str], paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let paths = paths.into_iter().map(OsString::from);
        let args = flags.iter().map(OsString::from).chain(paths).collect();
        self.file_job(what, args, Vec::new(), Vec::new());
    }

    /// `erase`: Shift+Delete.
    pub(crate) fn delete_files(&mut self, paths: Vec<PathBuf>, erase: bool) {
        let flags = if erase { &["--delete", "--erase"][..] } else { &["--delete"] };
        self.paths_job(What::Delete, flags, paths);
    }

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

    /// Whether a window that `is_it`, given its process, came to the front.
    pub(crate) fn bring_up_of(
        &mut self,
        is_it: impl Fn(&crate::window::Window, i32) -> bool,
    ) -> bool {
        let shown = (self.windows.iter())
            .find(|w| w.mapped && self.client_pid(w.id).is_some_and(|pid| is_it(w, pid)))
            .map(|w| w.id);
        if let Some(w) = shown {
            self.bring_up(w);
        }
        shown.is_some()
    }

    /// One that already runs comes to the front instead.
    pub fn empty_bin(&mut self) {
        let running = self.filejobs.running().find(|j| j.what == What::Empty);
        if let Some(pid) = running.map(|j| j.pid as i32) {
            self.bring_up_of(|_, p| p == pid);
            return;
        }
        self.file_job(What::Empty, vec!["--empty-bin".into()], Vec::new(), Vec::new());
    }

    pub(crate) fn zip_files(&mut self, paths: Vec<PathBuf>) {
        self.paths_job(What::Zip, &["--zip"], paths);
    }

    pub(crate) fn extract_files(&mut self, at: reprisefs::extract::ExtractAt, paths: Vec<PathBuf>) {
        self.paths_job(What::Extract, &["--extract", at.name()], paths);
    }

    /// `cw`: clockwise.
    pub(crate) fn rotate_files(&mut self, paths: Vec<PathBuf>, cw: bool) {
        self.paths_job(What::Rotate, &["--rotate", if cw { "cw" } else { "ccw" }], paths);
    }

    pub(crate) fn zip_password(
        &mut self,
        rekey: reprisekit::controls::copyprogress::Rekey,
        zip: PathBuf,
    ) {
        let args = vec!["--zip-password".into(), rekey.name().into(), zip.into()];
        self.file_job(What::ZipPassword, args, Vec::new(), Vec::new());
    }

    pub(crate) fn add_to_zip(&mut self, zip: &Path, sources: Vec<PathBuf>) {
        if sources.is_empty() {
            return;
        }
        let mut args: Vec<OsString> = vec!["--add-to-zip".into(), zip.into()];
        args.extend(source_args(&sources));
        self.file_job(What::AddToZip, args, Vec::new(), Vec::new());
    }

    /// Ctrl+Z on the desktop, or Ctrl+Y with `redo`. One pressed while a job of its kind runs waits
    /// for its end.
    pub fn undo_icons_head(&mut self, redo: bool) {
        let undo = self.filejobs.running().find(|j| j.what == What::Undo { redo });
        if let Some(entry) = undo.and_then(|j| j.args.last()?.to_str()?.parse().ok()) {
            self.filejobs.undo_after = Some((redo, entry));
        } else if let Some(entry) = self.undo_head(redo) {
            self.undo_icons(entry, redo);
        }
    }

    fn undo_head(&self, redo: bool) -> Option<EntryId> {
        let (undo, redone) = self.desktop.as_ref()?.undos.heads();
        Some(if redo { redone } else { undo }?.0)
    }

    /// The icons `restored` land selected. `renamed` as [`Job::renamed`].
    pub(crate) fn undo_in_explorer(
        &mut self,
        entry: EntryId,
        redo: bool,
        restored: Vec<String>,
        renamed: Option<(PathBuf, PathBuf)>,
    ) {
        if !self.undo_job_running() {
            let flag = if redo { "--redo" } else { "--undo" };
            let args = vec![flag.into(), entry.to_string().into()];
            let landings = restored.into_iter().map(|name| (name, None)).collect();
            self.file_job_at(What::Undo { redo }, args, landings, Vec::new(), None, renamed);
        }
    }

    /// The launcher lands in the cell under `at`.
    pub(crate) fn new_shortcut(&mut self, at: Option<(i32, i32)>) {
        if !self.config.desktop_icons {
            return;
        }
        let Some(dir) = self.desktop.as_ref().map(|v| v.dir.clone()) else {
            return;
        };
        let cell = at.and_then(|(x, y)| self.desk_cell_at(x, y));
        let args = vec!["--new-shortcut".into(), dir.into()];
        self.file_job_at(What::NewShortcut, args, Vec::new(), Vec::new(), cell, None);
    }

    /// A Rotate counts: its own entry comes on top of the history only at its end.
    pub(crate) fn undo_job_running(&self) -> bool {
        (self.filejobs.running()).any(|j| matches!(j.what, What::Undo { .. } | What::Rotate))
    }

    /// Only New > Shortcut has a `cell`, where its launcher lands.
    fn file_job(
        &mut self,
        what: What,
        args: Vec<OsString>,
        landings: Vec<(String, Option<DeskCell>)>,
        moving: Vec<PathBuf>,
    ) {
        self.file_job_at(what, args, landings, moving, None, None);
    }

    /// `cell` is for New > Shortcut's launcher, `renamed` for an Undo.
    fn file_job_at(
        &mut self,
        what: What,
        args: Vec<OsString>,
        landings: Vec<(String, Option<DeskCell>)>,
        moving: Vec<PathBuf>,
        cell: Option<DeskCell>,
        renamed: Option<(PathBuf, PathBuf)>,
    ) {
        let argv: Vec<&std::ffi::OsStr> =
            std::iter::once(EXPLORER.as_ref()).chain(args.iter().map(|a| a.as_os_str())).collect();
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
                    .map(selected_names);
                let launcher = (what == What::NewShortcut).then_some(cell);
                let job = Job {
                    pid,
                    what,
                    args,
                    landings,
                    renamed,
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
                let text = tr!("dlg-job-explorer-failed", error = reprisekit::ioerr::start_why(&e));
                self.open_dialog(crate::dialog::Dialog::error(&what.failure_title(), text));
            }
        }
    }

    /// A file still there after its move ended (cancelled or failed) stays cut.
    pub(crate) fn file_jobs_ended(&mut self) {
        if !self.filejobs.running().any(|j| matches!(j.what, What::Undo { .. }))
            && let Some((redo, ended)) = self.filejobs.undo_after.take()
            && let Some(top) = self.undo_head(redo)
            // One answered No is on top again, and one newer than the keypress was not meant.
            && top.before(ended)
        {
            self.undo_icons(top, redo);
        }
        let moving: Vec<PathBuf> = (self.filejobs.jobs.iter_mut())
            .filter(|j| !crate::spawn::running(j.pid))
            .flat_map(|j| std::mem::take(&mut j.moving))
            .collect();
        if moving.is_empty() {
            return;
        }
        self.spawn_fs_job(move || {
            let moved: Vec<PathBuf> =
                (moving.into_iter()).filter(|p| std::fs::symlink_metadata(p).is_err()).collect();
            Box::new(move |state: &mut State| state.cut_moved(&moved))
        });
    }

    /// The icons are selected only while the selection is the one their job started with, less the
    /// icons gone since, or the one the last landing left: the user's own selection stays.
    pub(crate) fn land_job_icons(&mut self, fresh: &[String], present: Option<&HashSet<String>>) {
        self.file_jobs_ended();
        // In the order they ran: an Undo before may give back the name that the next one moves on.
        while let Some(j) = self.filejobs.jobs.iter_mut().find(|j| j.renamed.is_some())
            && let Some((view, present)) = self.desktop.as_mut().zip(present)
            && let Some((to, from)) =
                j.renamed.take_if(|(to, _)| !present.contains(&reprisefs::names::of(to)))
        {
            crate::iconedit::follow_rename(view, &to, &from);
        }
        let shown = self.desktop.as_ref().map(selected_names).unwrap_or_default();
        let ours = self.filejobs.landed.as_ref() == Some(&shown);
        let entries = self.desktop.as_ref().map_or(&[][..], |v| &v.entries);
        let listed = |name: &&String| entries.iter().any(|e| e.name == **name);
        let mut landed = Vec::new();
        let now = Instant::now();
        for j in &mut self.filejobs.jobs {
            let first = !j.selected;
            let select = match first {
                true => (j.picked.as_ref()).is_some_and(|p| p.iter().filter(listed).eq(&shown)),
                false => ours,
            };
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
        (self.filejobs.jobs)
            .retain(|j| j.ended.is_none_or(|t| now.duration_since(t) < LAND_AFTER_END));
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

pub(crate) fn selected_names(view: &crate::desktopview::DesktopView) -> BTreeSet<String> {
    (view.selection.set.iter())
        .filter_map(|&i| view.entries.get(i))
        .map(|e| e.name.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_desktop_delete_has_a_task_button_only_behind_a_window_and_its_progress_window_always() {
        crate::spawn::record();
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.delete_files(vec![PathBuf::from("/tmp/a.txt")], false);
        let mut sleeper = std::process::Command::new("sleep").arg("30").spawn().expect("sleep");
        crate::spawn::adopt(sleeper.id() as libc::pid_t, "sleep");
        h.state.filejobs.jobs[0].pid = sleeper.id();
        let mut c = h.connect_as(sleeper.id() as i32);
        let button = |h: &crate::harness::Harness, id| {
            (h.state.win(id)).is_some_and(|w| h.state.has_task_button(w))
        };

        let confirm = h.map_modal_of(&mut c, "reprise-explorer", None, (300, 120));
        h.state.set_tag(confirm.id, "prompt");
        assert_eq!(h.state.focused, Some(confirm.id));
        assert!(!button(&h, confirm.id), "Confirm File Delete asks for the desktop");
        let (_other, over) = h.client("notepad", 400, 300);
        h.state.focus_window(over.id);
        let slot = |h: &crate::harness::Harness| {
            h.state.bars[0].slots.iter().position(|s| s.windows == [confirm.id])
        };
        let tree = h.state.bars[0].tree;
        let i = slot(&h).expect("a button while it lies behind a window");
        h.state.task_button_click(tree, i, false);
        assert_eq!(h.state.focused, Some(confirm.id), "a click brings it to the front");
        assert_eq!(slot(&h), None);
        c.destroy(confirm);
        h.roundtrip(&mut c);
        let progress = h.map_dialog(&mut c, "reprise-explorer", None, "prompt", (400, 160));
        assert!(button(&h, progress.id));

        let _ = sleeper.kill();
        let _ = sleeper.wait();
        crate::spawn::reap_children();
    }

    #[test]
    fn a_put_predicts_the_name_explorer_lands_the_icon_under() {
        let src = Path::new("/home/u/Documents/a.txt");
        assert_eq!(landing_name(src, DropOp::Move, false, &[]).as_deref(), Some("a.txt"));
        assert_eq!(
            landing_name(src, DropOp::Copy, true, &[]).as_deref(),
            Some("Copy of a.txt"),
            "a copy beside its source"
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
        let folder = Path::new("/home/u/Documents/photos.2024");
        let old = Path::new("/home/u/.local/share/Trash/files/photos.2024");
        let binned = std::collections::HashMap::from([
            (a2.to_path_buf(), Some("a.txt".to_string())),
            (b.to_path_buf(), Some("b.txt".to_string())),
            (lost.to_path_buf(), None),
            (old.to_path_buf(), Some("photos.2024".to_string())),
        ]);
        let found = Found {
            binned,
            folders: [folder, old].map(Path::to_path_buf).into(),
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
        let taken = ["Copy of a.txt", "Copy of photos.2024"].map(String::from);
        assert_eq!(
            landing_names(&[src, folder], DropOp::Copy, |_| true, &taken, &found),
            [Some("Copy of a (2).txt".into()), Some("Copy of photos.2024 (2)".into())],
            "a copy beside its source numbers past a taken name, a folder at its end"
        );
        for one in [folder, old] {
            assert_eq!(
                names(&[one], DropOp::Move, &["photos.2024".into()]),
                [Some("photos.2024 (2)".into())],
                "{}",
                one.display()
            );
        }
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
