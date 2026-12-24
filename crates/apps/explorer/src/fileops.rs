//! The file operations behind Explorer's menus. The work is `reprisefs`'s; every operation ends in
//! a re-listing so view, status bar and Details box agree with disk.

use crate::acting::{Action, Deadline, Entries};
use crate::dialogs::{ChooseProgram, ConfirmKind, Dialog, ReplaceAsk, SheetId, TRASH_ICON};
use crate::icons::IconSlot;
use crate::pane::Plays;
use crate::place::Place;
use crate::{Explorer, Focus};
use repriseapp::iconjobs::IconWaits;
use repriseapp::openwith::ChooserInput;
use repriseapp::{Ctx, CutId, CutMoved, FileClip, Reply};
use reprisefs::apps::{self, Launch};
use reprisefs::bincap::BinLack;
use reprisefs::deadline::Gate;
use reprisefs::jobs::{PutEvent, PutItem, PutJob, With};
use reprisefs::names;
use reprisefs::ops::{DropOp, Reason};
use reprisefs::progress::{self, Look};
use reprisefs::props::Editor;
use reprisefs::replace::{self, Answer, Asker, Clash, KeepBoth, Step, Verdict};
use reprisefs::sendto::{self, SendTo, SendToRow};
use reprisefs::stillfile;
use reprisefs::trash::{Arrival, Bins};
use reprisefs::undo::{Hold, Label, Undoable};
use reprisekit::controls::copyprogress::Kind;
use reprisekit::controls::menu::{ContextBitmaps, MenuStyle};
use reprisekit::controls::msgbox::Message;
use reprisekit::controls::openwith::{Check, OpenWith, Program, Target};
use reprisekit::controls::replacebox;
use reprisekit::raster::Canvas;
use reprisekit::theme::Theme;
use reprisekit::tr;
use std::path::{Path, PathBuf};

/// The chooser's "Always use" writes of `mimeapps.list`, run in the order they were chosen, so
/// the last choice for a type is the one that stays.
static DEFAULT_WRITES: std::sync::LazyLock<reprisexdg::worker::Worker> =
    std::sync::LazyLock::new(|| reprisexdg::worker::Worker::new("default-app"));

/// The icon size of the Open With and Send To menus' rows: the menu's icon column at the text size.
pub(crate) fn menu_icon_px(theme: &Theme) -> i32 {
    MenuStyle::context(theme, ContextBitmaps::Icons).icon_px()
}

/// An item picked in the Recycle Bin: its entry under `files/` and the record it was listed with,
/// which Restore re-checks ([`reprisefs::trash::check_listed`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BinItem {
    pub path: PathBuf,
    pub record: Option<reprisefs::trash::Trashed>,
}

/// An item that Delete in the Recycle Bin asks about, as the question found it: Yes erases that one
/// alone. None for one that was not as listed any more ([`Arrival::of`]).
pub type AskedItem = (BinItem, Option<Arrival>);

/// Where a paste goes.
#[derive(Clone, Debug)]
pub enum PasteTo {
    /// The place on view; dropped if the window has left it by the answer.
    Place { dir: PathBuf, shortcut: bool },
    /// A folder entry's Paste.
    Folder(PathBuf),
    /// A launcher's Paste: its program opens the clipboard's files, the launcher itself left out.
    App {
        app: Box<apps::AppEntry>,
        launcher: PathBuf,
    },
    /// A zip's Paste, or a Paste in a compressed folder of one: the clipboard's files go into the
    /// zip or that folder of it ([`Explorer::zip_into`]).
    Zip(PathBuf),
}

pub(crate) struct Put {
    pub(crate) job: PutJob,
    pub(crate) dir: PathBuf,
    pub(crate) ops: Vec<ItemOp>,
    batch: Vec<Undoable>,
    /// A file an item replaced is gone for good: the put cannot be undone, and its end leaves
    /// nothing earlier to undo.
    gone: bool,
    /// What Undo calls the put, where its steps do not tell.
    label: Option<Label>,
    /// The cut read the batch pastes ([`PendingPut::cut`]).
    cut: Option<CutId>,
    /// The cut's files a move took whole from their source, which the job's end takes off the
    /// clipboard.
    cut_moved: Vec<PathBuf>,
    /// Each item that landed ([`Put::note_landed`]): its path to select, or None.
    landed: Vec<Option<PathBuf>>,
    /// A folder landed, so the Folders tree refills.
    landed_folder: bool,
    select_landed: bool,
    /// The last failure; `Failed` and `Finished` can arrive in different polls.
    failed: Option<(String, String)>,
    /// What the items that landed left out and the failures Skip All passed over.
    pub(crate) left_out: reprisefs::ops::Told,
    pub(crate) progress: crate::copydlg::Progress,
}

impl Put {
    /// Counts an item landed at `dest`, kept to select unless another client removed or saved over
    /// the moved file since (`overtaken`): `dest` then holds another file.
    pub(crate) fn note_landed(&mut self, dest: PathBuf, overtaken: bool) {
        self.landed.push((!overtaken).then_some(dest));
    }
}

/// A put that finished with its stuck call still out, with what it was putting, so an item that
/// lands after all ([`PutJob::late`]) is told and can be undone.
pub(crate) struct Unsettled {
    pub(crate) job: PutJob,
    dir: PathBuf,
    ops: Vec<ItemOp>,
    /// [`Put::label`].
    label: Option<Label>,
}

/// The Folders tree nodes to read again once a folder landed in `dir`: `dir`, and the folders the
/// `moved` sources left.
fn tree_refills<'a>(dir: &Path, moved: impl IntoIterator<Item = &'a Path>) -> Vec<PathBuf> {
    let mut dirs = vec![dir.to_path_buf()];
    for parent in moved.into_iter().filter_map(Path::parent) {
        if !dirs.iter().any(|d| d == parent) {
            dirs.push(parent.to_path_buf());
        }
    }
    dirs
}

pub(crate) type JobDone = Box<dyn FnOnce(&mut Explorer, &mut Ctx) -> Reply + Send>;

/// Work on the session's undo history for [`Explorer::edit_undos`].
pub(crate) type UndoEdit = Box<dyn FnOnce(&reprisefs::undo::SharedUndo) -> JobDone + Send>;

/// An item of a put: its source, op, display name and whether it is a folder ([`Checked`]).
pub(crate) type ItemOp = (PathBuf, DropOp, String, bool);

/// Whether a put of `op` that left `left` took its whole source away.
fn moved_whole(op: DropOp, left: &reprisefs::ops::LeftOut) -> bool {
    op == DropOp::Move && left.is_empty() && left.stayed == reprisefs::ops::Stayed::Nothing
}

/// Wake the window once a job just started may have run long enough to show its dialog.
pub(crate) fn wake_to_show(ctx: &Ctx) {
    let wake = ctx.wake.clone();
    std::thread::spawn(move || {
        std::thread::sleep(reprisekit::controls::copyprogress::SHOW_AFTER);
        wake.wake();
    });
}

/// What File > New makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum New {
    Folder,
    TextDocument,
    /// An empty zip.
    CompressedFolder,
}

pub struct PendingPut {
    pub(crate) items: Vec<PutItem>,
    /// Whether each of `items` is a folder, as [`Checked`] read it.
    folders: Vec<bool>,
    pub(crate) dir: PathBuf,
    select_landed: bool,
    /// The cut read the batch pastes: once a move of it lands, the clipboard empties.
    cut: Option<CutId>,
    /// The listing of the zip `dir` names and the folder of it the items go into, when they go
    /// into a zip ([`Explorer::put_in_zip`]).
    pub(crate) zip: Option<crate::intozip::IntoZip>,
    /// What stays out of that zip, as an earlier item of the batch has its name.
    pub(crate) taken: reprisefs::ops::LeftOut,
    /// The files left out as the ones there hold the same contents ([`Asker::skip_same`]).
    same: Vec<replace::Same>,
    /// What its progress says it does, also once every item is skipped.
    kind: Kind,
    label: Option<Label>,
    /// Where the files it replaces go, as read with its clashes.
    bins: Option<Box<Bins>>,
}

/// `batch` as the history takes it, under `label` where its steps do not tell what was done.
fn named(label: Option<Label>, batch: Vec<Undoable>) -> Vec<Undoable> {
    match label {
        Some(label) if !batch.is_empty() => vec![Undoable::Named(label, batch)],
        _ => batch,
    }
}

/// What a put of `items` does.
fn kind_of(items: &[PutItem]) -> Kind {
    let all = |op| items.iter().all(|it| it.op == op);
    match () {
        _ if items.is_empty() => Kind::Copy,
        _ if all(DropOp::Move) => Kind::Move,
        _ if all(DropOp::Shortcut) => Kind::Shortcut,
        _ => Kind::Copy,
    }
}

impl PendingPut {
    pub(crate) fn new(
        items: Vec<PutItem>,
        folders: Vec<bool>,
        dir: PathBuf,
        zip: Option<crate::intozip::IntoZip>,
    ) -> PendingPut {
        let kind = kind_of(&items);
        PendingPut {
            label: matches!(kind, Kind::Shortcut).then_some(Label::Shortcut),
            kind,
            items,
            folders,
            dir,
            select_landed: true,
            cut: None,
            zip,
            taken: Default::default(),
            same: Vec::new(),
            bins: None,
        }
    }

    /// The photos `items` moving into folders of `dir` by date, each a [`PutItem::sub`].
    pub(crate) fn sorting(
        items: Vec<PutItem>,
        dir: PathBuf,
        bins: Option<Box<Bins>>,
    ) -> PendingPut {
        let folders = vec![false; items.len()];
        PendingPut {
            select_landed: false,
            label: Some(Label::Sort),
            bins,
            ..PendingPut::new(items, folders, dir, None)
        }
    }

    pub(crate) fn ops(&self) -> Vec<ItemOp> {
        self.items
            .iter()
            .zip(&self.folders)
            .map(|(it, &folder)| (it.src.clone(), it.op, it.display_name.clone(), folder))
            .collect()
    }

    /// Tells the first file that moves of each photo with some skipped of those: the answers of a
    /// photo's files differ only where the ones there are the same ([`Asker::skip_same`]).
    fn note_there(&mut self, verdicts: &[Verdict]) {
        let mut at = 0;
        while at < self.items.len() {
            let files = self.items[at + 1..].iter();
            let unit = at..at + 1 + files.take_while(|it| it.goes_along()).count();
            at = unit.end;
            let (skipped, moved): (Vec<_>, Vec<_>) =
                unit.partition(|&i| verdicts.get(i) == Some(&Verdict::Skip));
            if let (Some(&first), false) = (moved.first(), skipped.is_empty()) {
                let there = skipped.iter().map(|&i| self.items[i].src.clone());
                self.items[first].with = Some(With::There(there.collect()));
            }
        }
    }

    /// The batch as answered: skipped items dropped, kept-both ones moved last.
    pub(crate) fn apply(&mut self, verdicts: &[Verdict]) {
        self.note_there(verdicts);
        let mut v = verdicts.iter();
        let mut folders = std::mem::take(&mut self.folders).into_iter();
        let mut beside = Vec::new();
        for mut it in std::mem::take(&mut self.items) {
            let folder = folders.next().unwrap_or(false);
            match v.next() {
                Some(Verdict::Skip) => continue,
                Some(Verdict::Beside) => {
                    beside.push((it, folder));
                    continue;
                }
                Some(Verdict::Replace(r)) => it.replace = Some(r.clone()),
                Some(Verdict::Put) | None => {}
            }
            self.items.push(it);
            self.folders.push(folder);
        }
        for (it, folder) in beside {
            self.items.push(it);
            self.folders.push(folder);
        }
        if !self.items.is_empty() {
            self.kind = kind_of(&self.items);
        }
    }
}

/// What the replace prompt asks for: a paste, or a Restore from the Recycle Bin.
pub(crate) enum Pending {
    Put(PendingPut),
    Restore(PendingRestore),
}

/// A Restore whose items asked about their taken names: each bin item and the path it goes to.
/// `into`: the folder a paste put them in, else where each came from; `read`: the paste's cut.
/// `after_close`: started from a sheet a closed window left, and asked all the same.
pub(crate) struct PendingRestore {
    items: Vec<(BinItem, PathBuf)>,
    into: Option<PathBuf>,
    read: Option<CutId>,
    after_close: bool,
}

impl PendingRestore {
    /// The restore as answered: skipped items dropped, a Yes restoring over what the prompt saw,
    /// kept-both ones last, numbered past the names the rest took.
    fn apply(self, verdicts: &[Verdict]) -> crate::removing::PendingRemoval {
        let mut v = verdicts.iter();
        let (mut items, mut beside) = (Vec::new(), Vec::new());
        for (item, _) in self.items {
            match v.next() {
                Some(Verdict::Skip) => {}
                Some(Verdict::Beside) => beside.push((item, None)),
                Some(Verdict::Replace(r)) => items.push((item, Some(r.clone()))),
                Some(Verdict::Put) | None => items.push((item, None)),
            }
        }
        items.extend(beside);
        crate::removing::PendingRemoval::restore(items, self.into, self.read, self.after_close)
    }
}

impl Pending {
    fn after_close(&self) -> bool {
        matches!(self, Pending::Restore(r) if r.after_close)
    }

    /// Item `index` where it is now: a put's source, a restore's entry in the bin.
    fn incoming(&self, index: usize) -> &Path {
        match self {
            Pending::Put(p) => &p.items[index].src,
            Pending::Restore(r) => &r.items[index].0.path,
        }
    }

    /// Where item `index` lands under the name it asks about.
    fn landing(&self, index: usize) -> PathBuf {
        match self {
            Pending::Put(p) => {
                let it = &p.items[index];
                it.folder(&p.dir)
                    .join(it.src.file_name().unwrap_or_default())
            }
            Pending::Restore(r) => r.items[index].1.clone(),
        }
    }

    /// The folder of the batch's own that item `index` goes to ([`PutItem::sub`]).
    fn sub(&self, index: usize) -> Option<&str> {
        match self {
            Pending::Put(p) => p.items[index].sub.as_deref(),
            Pending::Restore(_) => None,
        }
    }

    /// The file `at` coming in and the one it asks about.
    pub(crate) fn files(&self, (index, inside): &replace::FileAt) -> [PathBuf; 2] {
        let (item, landing) = (self.incoming(*index), self.landing(*index));
        match inside {
            Some(under) => [item.join(under), landing.join(under)],
            None => [item.to_path_buf(), landing],
        }
    }

    /// The check box that skips the later files with the same contents, where a file question of
    /// `asker` has later ones to compare: not in a zip, whose files are packed, nor in a Restore.
    fn skip_same(&self, asker: &Asker) -> Option<replacebox::SkipSame> {
        let Pending::Put(p) = self else {
            return None;
        };
        (p.zip.is_none() && !asker.skips_same() && asker.repeats()).then(|| replacebox::SkipSame {
            ticked: false,
            moves: p.items.iter().any(|it| it.op == DropOp::Move),
        })
    }

    /// What Cancel at a question of the prompt stops, `inside` a merge or about an item of its own:
    /// all of it, since nothing is put before the last answer. None for a single item, where Skip
    /// does the same.
    fn cancels(&self, inside: bool) -> Option<replacebox::Work> {
        use replacebox::Work;
        let (many, work) = match self {
            Pending::Restore(r) => (r.items.len() > 1, Work::Restore),
            Pending::Put(p) => {
                let all = |op| p.items.iter().all(|it| it.op == op);
                let work = match p.zip.is_some() {
                    true => Work::Zip,
                    false if all(DropOp::Copy) => Work::Copy,
                    false if all(DropOp::Move) => Work::Move,
                    false => Work::CopyMove,
                };
                (p.items.len() > 1, work)
            }
        };
        (many || inside).then_some(work)
    }

    fn zip(&self) -> Option<&crate::intozip::IntoZip> {
        match self {
            Pending::Put(p) => p.zip.as_ref(),
            Pending::Restore(_) => None,
        }
    }

    /// The title of the box saying the prompt's files did not answer.
    fn failure_title(&self) -> String {
        match self {
            Pending::Put(p) => (p.items.first()).map_or_else(
                || tr!("fileops-asking-landed-paste"),
                |it| it.op.failure_title().to_string(),
            ),
            Pending::Restore(_) => tr!("removing-poll-removal-error-restoring-file-or-folder"),
        }
    }
}

/// A batch's items as (source, op, is a folder, is a program, the program's desktop-file id) and
/// their clashes in the target folder, read on a listing thread before the replace prompt.
/// `into_itself` is the first item that would land inside its own tree, which refuses the whole
/// batch.
pub struct Checked {
    puts: Vec<CheckedPut>,
    clashes: replace::Clashes,
    into_itself: Option<usize>,
}

/// One item of a batch: the program an entry's copy stands for in place of `src`, with its id.
struct CheckedPut {
    src: PathBuf,
    op: DropOp,
    is_dir: bool,
    /// Its shortcut stands for a file that runs when opened.
    runs: bool,
    is_app: bool,
    id: Option<apps::DesktopId>,
}

/// What a paste does with one path, or `None` to ignore it (a cut file pasted back into its own
/// folder).
pub fn plan_paste(cut: bool, shortcut: bool, src: &Path, dir: &Path) -> Option<DropOp> {
    if shortcut {
        return Some(DropOp::Shortcut);
    }
    if !cut {
        return Some(DropOp::Copy);
    }
    (src.parent() != Some(dir)).then_some(DropOp::Move)
}

/// A file and the program picked to open it in ([`Explorer::open_file_in`]).
pub(crate) struct FileIn {
    pub app: reprisefs::apps::AppEntry,
    pub file: PathBuf,
}

/// What starts once a box about it is closed ([`Explorer::warning_before`]).
pub(crate) enum Next {
    Open(Box<FileIn>),
    /// Songs of this type, played or with `enqueue` added to the playlist.
    Play {
        mime: String,
        paths: Vec<PathBuf>,
        enqueue: bool,
    },
}

pub(crate) fn file_label(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Whether `paths` are all Recycle Bin items, which a move restores.
pub(crate) fn all_bin_entries(paths: &[PathBuf]) -> bool {
    paths.iter().all(|p| reprisefs::trash::names_bin_entry(p))
}

/// Why a paste of bin `items` into `dir` is refused: `dir` lies in a trash, or an item is in a
/// drive's trash and `dir` is off that drive. Reads the disk.
fn bin_paste_refused(items: &[BinItem], dir: &Path) -> Option<String> {
    let shown = |p: &Path| reprisefs::trash::trashed(p).map_or_else(|_| file_label(p), |t| t.name);
    if reprisefs::trash::within_bin(dir) {
        let name = shown(&items.first()?.path);
        return Some(tr!("fileops-bin-paste-into-bin", name = name));
    }
    let off_drive = (items.iter()).find(|it| {
        reprisefs::trash::entry_drive(&it.path).is_some_and(|top| !dir.starts_with(top))
    })?;
    Some(tr!(
        "fileops-bin-paste-off-drive",
        name = shown(&off_drive.path)
    ))
}

/// The path `make` made an item at, with its undo entry, for [`Explorer::act_undoably`].
pub(crate) fn new_undoably(
    make: impl FnOnce() -> std::io::Result<PathBuf>,
) -> (std::io::Result<PathBuf>, Entries) {
    let made = make();
    let entry = (made.as_ref().ok())
        .map(|path| vec![Undoable::New(path.clone(), reprisefs::undo::file_id(path))]);
    (made, entry.into_iter().collect())
}

/// The title of a delete's error boxes.
pub(crate) fn delete_title() -> String {
    tr!("fileops-delete-title-error-deleting-file-or-folder")
}

/// What a Delete's question is put together from.
struct Fates {
    /// Each path's fate in the session's Recycle Bins.
    fates: Vec<reprisefs::bincap::Fate>,
    /// Whether a delete asks first: it does when files of others go with it.
    confirm: bool,
    others: reprisefs::owners::Others,
}

/// Reads the paths, everything in them and their mounts, so it runs off the loop.
fn read_fates(paths: &[PathBuf]) -> Fates {
    use reprisefs::bincap::Fate;
    let others = reprisefs::owners::others(paths);
    let bins = reprisefs::trash::Bins::system();
    let fates = (paths.iter())
        .map(|p| bins.as_ref().map_or(Fate::NoBin, |b| b.fate(p)))
        .collect();
    let confirm = bins.as_ref().is_none_or(|b| b.policy.confirm) || others.ask();
    Fates {
        fates,
        confirm,
        others,
    }
}

/// A Delete's work on its job: each path trashed into `bins` or erased, stopping at the first
/// failure. The loop pushes trashed items as one undo and drops undos for items the bin's cap
/// erased.
fn delete_planned(
    bins: Option<reprisefs::trash::Bins>,
    plan: Vec<(PathBuf, reprisefs::bincap::Plan)>,
    from: String,
) -> JobDone {
    Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| {
        let p = crate::removing::PendingRemoval::delete(plan, bins, from);
        ex.remove(p, ctx);
        Reply::none()
    })
}

/// Whether `it` is a document of a type that prints with `lp` there, not a launcher or a script.
fn prints(it: &reprisefs::listing::Item, lp: bool) -> bool {
    let launcher = matches!(
        it.shortcut.as_deref(),
        Some(reprisefs::apps::Shortcut::App(_))
    );
    let script = matches!(it.program, Some(reprisefs::program::Program::Script));
    !it.is_dir && !launcher && !script && reprisefs::props::prints(it.mime.as_deref(), lp)
}

impl Explorer {
    pub fn clipboard(&mut self, cut: bool, ctx: &mut Ctx) -> Reply {
        if matches!(self.place, Place::Archive(..)) {
            // Its entries come out first; cutting one would change a read-only place.
            return match cut {
                true => Reply::none(),
                false => match self.archive_picks(&self.selection_paths()) {
                    Some(picks) => self.copy_out(picks, crate::extracting::Then::Clipboard, ctx),
                    None => Reply::none(),
                },
            };
        }
        let paths = self.selected_paths();
        // A Recycle Bin item is cut, never copied: its paste is a Restore into the folder.
        if paths.is_empty() || self.place == Place::RecycleBin && !cut {
            return Reply::none();
        }
        let picked: Vec<usize> = self.picked().map(|(i, _)| i).collect();
        for ((i, e), it) in self.sv.entries.iter_mut().enumerate().zip(&self.items) {
            e.cut = cut && picked.contains(&i) || self.looked_through.contains(&it.path);
        }
        let bin_cut = if self.place == Place::RecycleBin {
            (self.picked())
                .filter_map(|(_, it)| Some((it.path.clone(), (**it.trashed.as_ref()?).clone())))
                .collect()
        } else {
            Vec::new()
        };
        let reply = self.clipboard_paths(cut, paths, ctx);
        self.bin_cut = bin_cut;
        reply
    }

    /// Copy as Path: the selection's paths as text, when every one is a local path.
    pub fn copy_as_path(&self) -> Reply {
        let Some(items) = self.selected_local() else {
            return Reply::none();
        };
        Reply {
            copy: Some(reprisefs::ops::shell_paths(
                items.iter().map(|it| it.path.as_path()),
            )),
            ..Default::default()
        }
    }

    /// The selected items, when there are some and each stands at a path of its own: an item in
    /// the Recycle Bin or an unmounted volume (listed by its device) has none to copy.
    pub(crate) fn selected_local(&self) -> Option<Vec<&reprisefs::listing::Item>> {
        let items: Vec<_> = self.picked().map(|(_, it)| it).collect();
        let local =
            |it: &&reprisefs::listing::Item| it.trashed.is_none() && crate::place::on_disk(it);
        (self.place != Place::RecycleBin && !items.is_empty() && items.iter().all(local))
            .then_some(items)
    }

    /// Whether item `i` offers Print, on its menu and the command bar: a document of a type that
    /// prints, not a launcher or a script, picked in a local folder.
    pub(crate) fn offers_print(&self, i: usize) -> bool {
        (self.items.get(i)).is_some_and(|it| prints(it, reprisefs::props::has_lp()))
            && self.selected_local().is_some()
    }

    /// Whether every item picked offers Print ([`Explorer::offers_print`]).
    pub(crate) fn selection_prints(&self) -> bool {
        let lp = reprisefs::props::has_lp();
        lp && (self.selected_local()).is_some_and(|items| items.iter().all(|it| prints(it, lp)))
    }

    /// Whether item `i` offers Edit: a local file [`editor_of`] has an editor for.
    pub(crate) fn offers_edit(&self, i: usize) -> bool {
        self.items.get(i).and_then(editor_of).is_some() && self.selected_local().is_some()
    }

    /// Whether the selection offers Rotate: local pictures, one or several, with one
    /// among them of a type that turns in its file ([`reprisefs::turn::turns`]).
    pub(crate) fn offers_rotate(&self) -> bool {
        self.selected_local().is_some_and(|items| {
            (items.iter()).all(|it| it.is_image() && it.shortcut.is_none())
                && (items.iter()).any(|it| it.mime.as_deref().is_some_and(reprisefs::turn::turns))
        })
    }

    /// Rotate Clockwise (`cw`) or Counterclockwise on the picked pictures, each in its file.
    /// The turned ones are one Undo; a box names those left as they are and why.
    pub(crate) fn rotate(&mut self, cw: bool, ctx: &mut Ctx) -> Reply {
        let Some(items) = self.selected_local() else {
            return Reply::none();
        };
        let paths: Vec<PathBuf> = items.iter().map(|it| it.path.clone()).collect();
        self.rotate_paths(paths, cw, ctx)
    }

    /// [`Explorer::rotate`] of the pictures `paths` in the folder shown.
    pub(crate) fn rotate_paths(&mut self, paths: Vec<PathBuf>, cw: bool, ctx: &mut Ctx) -> Reply {
        let from = self.place.title_in(&self.shares.shares);
        self.remove(
            crate::removing::PendingRemoval::rotate(paths, cw, from),
            ctx,
        );
        Reply::redraw()
    }

    /// Whether item `i` offers Set as Desktop Background: the one local picture picked, of a
    /// type the desktop shows.
    pub(crate) fn offers_background(&self, i: usize) -> bool {
        let Some(it) = self.items.get(i) else {
            return false;
        };
        !it.is_dir
            && it.shortcut.is_none()
            && self.sv.selection.len() == 1
            && reprisefs::pictures::is_picture(&it.path)
            && self.selected_local().is_some()
    }

    /// Set as Desktop Background on the picked picture, as Image Viewer's command runs it, off the
    /// loop as a by-hand action: it may copy the picture out of a compressed folder, and writes the
    /// config. A box tells why it failed.
    pub(crate) fn set_background(&mut self, ctx: &mut Ctx) -> Reply {
        self.set_background_in(repriseconf::config_path(), ctx)
    }

    /// [`Explorer::set_background`] written to the config file `config`.
    pub(crate) fn set_background_in(&mut self, config: PathBuf, ctx: &mut Ctx) -> Reply {
        let picked = self.selected_local().filter(|items| items.len() == 1);
        let Some(path) = picked.map(|items| items[0].path.clone()) else {
            return Reply::none();
        };
        let title = tr!("background-failed-title");
        let work = move |g: &Gate| {
            let desktop = &repriseconf::wallpaper::Screens::Desktop;
            let set = repriseconf::wallpaper::set_background(&config, &path, desktop, g);
            if let Err(e) = &set {
                log::warn!("set {} as the background: {e}", path.display());
            }
            set
        };
        self.act(
            ctx,
            Action::changes(&title),
            work,
            move |ex, set, ctx| match set {
                Ok(()) => Reply::none(),
                Err(error) => {
                    let text = tr!("background-failed", error = error);
                    ex.message_box(&title, text, ctx)
                }
            },
        )
    }

    /// View as a slide show: the Image Viewer's slideshow walking the folder in this window's sort
    /// ([`Explorer::sort_arg`]) from the first picture shown; without one (grouped), by name from
    /// the first picture by name.
    pub(crate) fn slide_show(&self) -> Reply {
        let mut pictures =
            (self.items.iter()).filter(|it| !it.is_dir && repriseapp::decode::is_image(&it.path));
        let sort = self.sort_arg();
        let first = match sort {
            Some(_) => pictures.next(),
            None => pictures.min_by_key(|it| reprisekit::names::natural_key(&it.name)),
        };
        let Some(first) = first else {
            return Reply::none();
        };
        let mut argv: Vec<std::ffi::OsString> =
            vec![Self::SORTED_VIEWER.into(), "--slideshow".into()];
        argv.extend(sort.map(Into::into));
        argv.push(first.path.clone().into());
        Reply {
            spawn: vec![argv],
            spawn_app: Some(apps::AppId::from_static(Self::SORTED_VIEWER)),
            ..Reply::none()
        }
    }

    /// The listed files `plays` takes, playlists left out: what Play all plays.
    pub(crate) fn playable(&self, plays: Plays) -> impl Iterator<Item = &reprisefs::listing::Item> {
        self.items.iter().filter(move |it| is_playable(it, plays))
    }

    /// The picked files `plays` takes: what Play selection plays.
    pub(crate) fn picked_playable(
        &self,
        plays: Plays,
    ) -> impl Iterator<Item = &reprisefs::listing::Item> {
        (self.picked().map(|(_, it)| it)).filter(move |it| is_playable(it, plays))
    }

    /// Play all: the folder's songs or videos in the order the view shows them, else those in its
    /// subfolders, through [`Explorer::play`].
    pub(crate) fn play_all(&mut self, ctx: &mut Ctx) -> Reply {
        let Some(plays) = Plays::of(&self.roots, &self.place) else {
            return Reply::none();
        };
        let below = self
            .playable_below_here()
            .map(|(mime, paths)| (mime.to_string(), paths.to_vec()));
        match playlist(self.playable(plays)).or(below) {
            Some((mime, paths)) => self.play(&mime, &paths, ctx),
            None => Reply::none(),
        }
    }

    /// The first file's type and the files of [`Explorer::read_playable_below`] while its folder is
    /// shown.
    pub(crate) fn playable_below_here(&self) -> Option<(&str, &[PathBuf])> {
        let below = &self.playable_below;
        let ((_, dir, _), (mime, paths)) = (below.walked.as_ref()?, below.found.as_ref()?);
        (self.place.path().as_ref() == Some(dir)).then_some((mime.as_str(), paths.as_slice()))
    }

    /// The Music or Videos folder shown and its subfolders, when it holds subfolders and nothing
    /// to play itself.
    fn playable_below_wanted(&self) -> Option<PlayableWalk> {
        let plays = Plays::of(&self.roots, &self.place)?;
        let Place::Folder(dir) = &self.place else {
            return None;
        };
        let mut subfolders: Vec<_> = (self.items.iter().filter(|it| it.is_folder()))
            .map(|it| (it.path.clone(), it.modified))
            .collect();
        subfolders.sort();
        (self.playable(plays).next().is_none() && !subfolders.is_empty())
            .then(|| (plays, dir.clone(), subfolders))
    }

    /// At each listing: reads what Play all plays below the Music or Videos folder shown when it
    /// holds subfolders and nothing to play itself ([`playable_below`]); the pane and command bar
    /// follow once they land. A listing with the same subfolders as the last walk's (the folder watch relists
    /// unasked) keeps that walk, unless [`PlayableBelow::rewalk`] asked for another; any other drops
    /// its files and stops it.
    pub(crate) fn read_playable_below(&mut self, ctx: &mut Ctx) {
        use std::sync::atomic::Ordering::SeqCst;
        let want = self.playable_below_wanted();
        let below = &mut self.playable_below;
        let rewalk = std::mem::take(&mut below.rewalk);
        if !rewalk && want.is_some() && want == below.walked {
            return;
        }
        let generation = below.generation.fetch_add(1, SeqCst) + 1;
        below.found = None;
        below.walked = want.clone();
        let Some((plays, dir, _)) = want else {
            return;
        };
        let (globs, now) = (self.globs.clone(), below.generation.clone());
        self.spawn_read_job(ctx, move || {
            let found = playable_below(plays, &dir, &globs, &|| now.load(SeqCst) != generation);
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| {
                if ex.playable_below.generation.load(SeqCst) != generation {
                    return Reply::none();
                }
                ex.playable_below.found = found.files;
                ex.pane_key = None;
                ex.refresh_chrome(ctx);
                Reply::redraw_all()
            })
        });
    }

    /// What the selection plays: its songs or its videos when it is those alone, all local, or
    /// what Play selection shows for, whatever else is picked with them. Its menu has Play.
    pub(crate) fn picked_plays(&self) -> Option<Plays> {
        let items = self.selected_local()?;
        let pane = || self.pane_play().filter(|t| t.picked).map(|t| t.plays);
        ([Plays::Songs, Plays::Videos].into_iter())
            .find(|p| items.iter().all(|it| is_playable(it, *p)))
            .or_else(pane)
    }

    /// The one folder picked, when it is in Music: its menu has Play Songs.
    pub(crate) fn picked_song_folder(&self) -> Option<PathBuf> {
        let picked = self.selected_local().filter(|items| items.len() == 1)?;
        let dir = Some(picked[0]).filter(|it| it.is_dir)?.path.clone();
        let songs = Plays::of(&self.roots, &Place::Folder(dir.clone())) == Some(Plays::Songs);
        songs.then_some(dir)
    }

    /// Play selection and the item menu's Play: the picked songs or videos in the order the view
    /// shows them, through [`Explorer::play`], or the picked folder's songs.
    pub(crate) fn play_selection(&mut self, ctx: &mut Ctx) -> Reply {
        if let Some(dir) = self.picked_song_folder() {
            return self.play_folder(dir, false, ctx);
        }
        let picked = (self.picked_plays()).and_then(|p| playlist(self.picked_playable(p)));
        match picked {
            Some((mime, paths)) => self.play(&mime, &paths, ctx),
            None => Reply::none(),
        }
    }

    /// The default program of the picked songs' or videos' first type, as the entry that adds files
    /// to its playlist ([`enqueues`]). None for several files when its command takes one a start, as
    /// the starts would race for the playlist's order. For a folder's songs, not read yet, the
    /// player of MP3s.
    pub(crate) fn enqueuer(&mut self, ctx: &Ctx) -> Option<reprisefs::apps::AppEntry> {
        if self.picked_song_folder().is_some() {
            return self.enqueuer_of("audio/mpeg", 2, ctx);
        }
        let (mime, paths) = playlist(self.picked_playable(self.picked_plays()?))?;
        self.enqueuer_of(&mime, paths.len(), ctx)
    }

    /// [`reprisefs::media::enqueuer`] by the lists and programs this window reads.
    fn enqueuer_of(&mut self, mime: &str, files: usize, ctx: &Ctx) -> Option<apps::AppEntry> {
        self.app_index.ready();
        reprisefs::media::enqueuer(&self.defaults(ctx), &self.app_index, mime, files)
    }

    /// Add to Playlist: the picked songs or videos in the order the view shows them, or the picked
    /// folder's songs, added to their player's playlist.
    pub(crate) fn add_to_playlist(&mut self, ctx: &mut Ctx) -> Reply {
        if let Some(dir) = self.picked_song_folder() {
            return self.play_folder(dir, true, ctx);
        }
        let picked = (self.picked_plays()).and_then(|p| playlist(self.picked_playable(p)));
        match (self.enqueuer(ctx), picked) {
            (Some(app), Some((_, paths))) => self.enqueue(&app, &paths, ctx),
            _ => Reply::none(),
        }
    }

    /// The songs in `dir` and below it ([`playable_below`]), played or with `enqueue` added to
    /// their player's playlist once a listing thread has found them.
    fn play_folder(&mut self, dir: PathBuf, enqueue: bool, ctx: &mut Ctx) -> Reply {
        let globs = self.globs.clone();
        let name = file_label(&dir);
        let work = move |_: &Gate| playable_below(Plays::Songs, &dir, &globs, &|| false);
        let title = play_title(enqueue);
        self.act(
            ctx,
            Action::reads(title.clone()),
            work,
            move |ex, found, ctx| {
                let Some((mime, paths)) = found.files else {
                    let text = match found.unread {
                        Some((folder, why)) => tr!(
                            "play-folder-unread",
                            folder = file_label(&folder),
                            why = reprisekit::ioerr::why(&why)
                        ),
                        None if found.more => tr!(
                            "play-folder-none-among",
                            folder = name.as_str(),
                            count = ENTRIES_BELOW
                        ),
                        None => tr!("play-folder-no-songs", folder = name.as_str()),
                    };
                    return ex.warning_over(None, &title, text, ctx);
                };
                let to = if enqueue { "yes" } else { "no" };
                let part = found.more.then(|| {
                    tr!(
                        "play-folder-part",
                        folder = name.as_str(),
                        enqueue = to,
                        count = paths.len()
                    )
                });
                let shut = found.unread.map(|(folder, why)| {
                    tr!(
                        "play-folder-shut",
                        folder = file_label(&folder),
                        enqueue = to,
                        why = reprisekit::ioerr::why(&why)
                    )
                });
                let left_out: Vec<String> = part.into_iter().chain(shut).collect();
                if left_out.is_empty() {
                    return ex.play_read(&mime, &paths, enqueue, ctx);
                }
                let next = Next::Play {
                    mime,
                    paths,
                    enqueue,
                };
                ex.warning_before(Some(next), &title, left_out.join("\n\n"), ctx)
            },
        )
    }

    /// `paths`, songs or videos in playing order, added to the playlist of `app`
    /// ([`Explorer::enqueuer`]).
    fn enqueue(&mut self, app: &apps::AppEntry, paths: &[PathBuf], ctx: &mut Ctx) -> Reply {
        match apps::launch_plan(app, &repriseconf::current().terminal) {
            Ok(plan) => {
                let argvs = plan.open_argvs(paths);
                self.start_app(argvs, Some(plan.app_id()), plan.dir.clone(), &app.name)
            }
            Err(refused) => self.exec_refused(&refused, ctx),
        }
    }

    /// The desktop's Play, or its Add to Playlist with `enqueue`, on `paths`, all songs or all
    /// videos, once a listing thread has read the first one's type.
    pub(crate) fn play_paths(
        &mut self,
        paths: Vec<PathBuf>,
        enqueue: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        let globs = self.globs.clone();
        let work = move |_: &Gate| {
            let mime = (paths.first()).and_then(|p| reprisefs::apps::mime_of_in(&globs, p));
            (paths, mime.unwrap_or_default())
        };
        let action = Action::reads(play_title(enqueue));
        self.act(ctx, action, work, move |ex, (paths, mime), ctx| {
            ex.play_read(&mime, &paths, enqueue, ctx)
        })
    }

    /// [`Explorer::play`], or with `enqueue` [`Explorer::enqueue`] where `mime`'s player takes it: a
    /// box says which player does not.
    fn play_read(&mut self, mime: &str, paths: &[PathBuf], enqueue: bool, ctx: &mut Ctx) -> Reply {
        if !enqueue {
            return self.play(mime, paths, ctx);
        }
        if let Some(app) = self.enqueuer_of(mime, paths.len(), ctx) {
            return self.enqueue(&app, paths, ctx);
        }
        match self.defaults(ctx).default_app(mime, &self.app_index) {
            Some(player) => {
                let program = self.app_index[player].name.as_str();
                let text = tr!("play-cannot-enqueue", program = program);
                self.warning_over(None, &play_title(true), text, ctx)
            }
            None => self.no_player(&play_title(true), mime, ctx),
        }
    }

    fn no_player(&mut self, title: &str, mime: &str, ctx: &mut Ctx) -> Reply {
        let text = match reprisefs::media::is_video(mime) {
            true => tr!("play-no-player-videos"),
            false => tr!("play-no-player-music"),
        };
        self.warning_over(None, title, text, ctx)
    }

    /// `paths`, songs or videos in playing order, in the first one's default program for `mime`,
    /// started once ([`play_argvs`]). With no program for them, a box says so.
    fn play(&mut self, mime: &str, paths: &[PathBuf], ctx: &mut Ctx) -> Reply {
        self.app_index.ready();
        let defaults = self.defaults(ctx);
        let found = defaults.default_app(mime, &self.app_index);
        let Some(app) = found.map(|i| self.app_index[i].clone()) else {
            return self.no_player(&tr!("play-no-player-title"), mime, ctx);
        };
        if let Some(image) = reprisefs::appimage::of_entry(&app) {
            return self.open_in_image(image, paths.to_vec(), run_question(), ctx);
        }
        let terminal = repriseconf::current().terminal.clone();
        let plan = match apps::launch_plan(&app, &terminal) {
            Ok(plan) => plan,
            Err(refused) => return self.exec_refused(&refused, ctx),
        };
        let played = play_argvs(&app, &plan, paths, || {
            let runtime = (std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from))
                .filter(|d| d.is_absolute())
                .ok_or_else(|| std::io::Error::other("no XDG_RUNTIME_DIR"))?;
            write_playlist(&runtime, paths)
        });
        match played {
            Ok(argvs) => self.start_app(argvs, Some(plan.app_id()), plan.dir.clone(), &app.name),
            Err(refused) => self.exec_refused(&refused, ctx),
        }
    }

    /// The one item selected, when Add to Start Menu takes it and it is at a local path.
    pub(crate) fn lone_startable(&self) -> Option<PathBuf> {
        let picked = self.selected_local().filter(|items| items.len() == 1)?;
        (reprisefs::startentry::takes(picked[0])).then(|| picked[0].path.clone())
    }

    /// Add to Start Menu (`add`) or Remove from Start Menu on the item selected.
    pub(crate) fn put_in_start_menu(&mut self, add: bool, ctx: &mut Ctx) -> Reply {
        let Some(path) = self.lone_startable() else {
            return Reply::none();
        };
        self.spawn_job(ctx, move || {
            let done = match add {
                true => reprisefs::startentry::add(&path).map(Some),
                false => reprisefs::startentry::remove(&path).map(|()| None),
            };
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| match done {
                Ok(added) => ex.start_menu_changed(path, added, ctx),
                Err(e) => {
                    let (title, text) = reprisefs::appimage::failed_box(&path, &e);
                    ex.message_box(&title, text, ctx)
                }
            })
        });
        Reply::none()
    }

    /// Say where the Start menu `added` the AppImage at `path`: in the status bar while one shows
    /// and the file stays selected, else in a box. None takes the word back.
    pub(crate) fn start_menu_changed(
        &mut self,
        path: PathBuf,
        added: Option<reprisefs::appimage::Added>,
        ctx: &mut Ctx,
    ) -> Reply {
        let said = added.map(|a| {
            tr!(
                "start-menu-added",
                name = a.name.as_str(),
                folder = a.folder
            )
        });
        self.start_menu_said = None;
        match said {
            Some(text)
                if self.layout(ctx).status.is_none()
                    || self.lone_startable().as_ref() != Some(&path) =>
            {
                return self.warning_over(None, &tr!("start-menu-added-title"), text, ctx);
            }
            Some(text) => self.start_menu_said = Some((path, text)),
            None => {}
        }
        self.refresh_chrome(ctx);
        Reply::redraw()
    }

    /// Whether item `i` is an application launcher Allow Launching applies to, as its listing read.
    pub(crate) fn offers_allow_launching(&self, i: usize) -> bool {
        self.items.get(i).is_some_and(|it| it.allow_launching) && self.selected_local().is_some()
    }

    pub fn clipboard_paths(&mut self, cut: bool, paths: Vec<PathBuf>, ctx: &mut Ctx) -> Reply {
        // The copies a compressed folder's Copy put on the clipboard are let go with it.
        self.clip_scratch.0 = None;
        self.bin_cut.clear();
        self.refresh_chrome(ctx);
        Reply {
            redraw: true,
            copy_files: Some(FileClip { cut, paths }),
            ..Default::default()
        }
    }

    pub fn begin_paste(&mut self, shortcut: bool) -> Reply {
        if let Some((zip, inner)) = self.zip_view().filter(|_| !shortcut) {
            self.paste = Some(PasteTo::Zip(crate::place::in_archive(zip, inner)));
            return Reply {
                paste_files: true,
                ..Default::default()
            };
        }
        if self.place.read_only() {
            return Reply::none();
        }
        let Some(dir) = self.place.path() else {
            return Reply::none();
        };
        self.paste = Some(PasteTo::Place { dir, shortcut });
        // A picture alone on the clipboard saves as a file of its own.
        let image =
            !shortcut && !repriseapp::clipboard_has_files() && repriseapp::clipboard_has_image();
        Reply {
            paste_files: !image,
            paste_image: image,
            ..Default::default()
        }
    }

    /// The clipboard's picture for a Paste into the place on view or a folder's item, saved there
    /// in `[screenshot] format` ([`stillfile::pasted_file`]), then selected and renamed as a new
    /// file is. The
    /// encode runs on a read job: a JPEG XL takes seconds, past the listing wait.
    pub fn pasted_image(&mut self, bytes: Vec<u8>, ctx: &mut Ctx) -> Reply {
        let dir = match self.paste.take() {
            Some(PasteTo::Place { dir, .. }) if self.place.path() == Some(dir.clone()) => dir,
            Some(PasteTo::Folder(dir)) => dir,
            _ => return Reply::none(),
        };
        if bytes.is_empty() {
            return Reply::none();
        }
        let how = repriseconf::current().screenshot.still();
        self.spawn_read_job(ctx, move || {
            let file = stillfile::pasted_file(&bytes, None, &how);
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| ex.write_pasted(dir, file, ctx))
        });
        Reply::none()
    }

    fn write_pasted(
        &mut self,
        dir: PathBuf,
        file: std::io::Result<(Vec<u8>, &'static str)>,
        ctx: &mut Ctx,
    ) -> Reply {
        let secs = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH))
            .map_or(0, |d| d.as_secs() as i64);
        let work = move |gate: &Gate| {
            new_undoably(|| {
                let (file, ext) = file?;
                if !gate.change(&dir) {
                    return Err(std::io::ErrorKind::Interrupted.into());
                }
                stillfile::write_pasted(&dir, &file, ext, secs)
            })
        };
        self.act_undoably(
            ctx,
            Action::changes(tr!("fileops-write-pasted-paste")),
            work,
            move |ex, made, ctx| {
                ex.item_made(
                    &tr!("fileops-write-pasted-the-pasted-picture"),
                    made,
                    true,
                    ctx,
                )
            },
        )
    }

    /// Paste on the folder or launcher the item menu was opened on.
    pub fn begin_paste_on_item(&mut self) -> Reply {
        if self.menu_paste.is_none() {
            return Reply::none();
        }
        self.paste = self.menu_paste.clone();
        let image = matches!(self.paste, Some(PasteTo::Folder(_)))
            && !repriseapp::clipboard_has_files()
            && repriseapp::clipboard_has_image();
        Reply {
            paste_files: !image,
            paste_image: image,
            ..Default::default()
        }
    }

    /// A file paste as the tests deliver it: a cut as read 1.
    #[cfg(test)]
    pub(crate) fn pasted(&mut self, clip: FileClip, ctx: &mut Ctx) -> Reply {
        let read = clip.cut.then_some(CutId(1));
        self.pasted_read(clip, read, ctx)
    }

    /// Opens `paths` in launcher `app`'s program, as a Paste or a drop onto it does. The launch
    /// plan stats the program, which may sit on a mount that never answers: read off the loop.
    pub(crate) fn open_in_app(
        &mut self,
        app: &apps::AppEntry,
        paths: &[PathBuf],
        ctx: &mut Ctx,
    ) -> Reply {
        if let Some(image) = reprisefs::appimage::of_entry(app) {
            return match paths {
                [] => Reply::none(),
                _ => self.open_in_image(image, paths.to_vec(), run_question(), ctx),
            };
        }
        let terminal = repriseconf::current().terminal.clone();
        let (app, paths) = (app.clone(), paths.to_vec());
        self.spawn_read_job(ctx, move || {
            let plan = apps::launch_plan(&app, &terminal);
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| match plan {
                Ok(plan) => match plan.open_argvs(&paths) {
                    argvs if argvs.is_empty() => Reply::none(),
                    argvs => ex.start_app(argvs, Some(plan.app_id()), plan.dir.clone(), &app.name),
                },
                Err(refused) => ex.exec_refused(&refused, ctx),
            })
        });
        Reply::none()
    }

    /// The clipboard's files landed for a paste; `read` names a cut's read.
    pub fn pasted_read(&mut self, clip: FileClip, read: Option<CutId>, ctx: &mut Ctx) -> Reply {
        let (dir, shortcut) = match self.paste.take() {
            None => return Reply::none(),
            Some(PasteTo::App { app, launcher }) => {
                let mut paths = clip.paths;
                paths.retain(|p| !reprisefs::ops::same_file(p, &launcher));
                return match paths.is_empty() {
                    true => Reply::none(),
                    false => self.open_in_app(&app, &paths, ctx),
                };
            }
            Some(PasteTo::Folder(dir)) => (dir, false),
            Some(PasteTo::Zip(dir)) => {
                return match self.zip_into(&dir) {
                    Some((zip, inner)) => self.put_in_zip(&clip.paths, (&zip, &inner), ctx),
                    None => Reply::none(),
                };
            }
            Some(PasteTo::Place { dir, shortcut }) => {
                if self.place.read_only() || self.place.path() != Some(dir.clone()) {
                    log::info!("explorer: the paste's folder is gone, dropping it");
                    return Reply::none();
                }
                (dir, shortcut)
            }
        };
        if clip.paths.is_empty() {
            return Reply::none();
        }
        let cut = clip.cut;
        if cut && all_bin_entries(&clip.paths) {
            return self.paste_from_bin(clip.paths, dir, read, ctx);
        }
        let plan = |src: &Path| plan_paste(cut, shortcut, src, &dir);
        self.put_batch(&clip.paths, &dir, &plan, true, read, ctx)
    }

    /// A paste of items cut in the Recycle Bin: a Restore into `dir`, which Undo sends back to
    /// the bin. The restored items of cut `read` leave the clipboard when the Restore ends. While
    /// the clipboard holds this window's cut, an item restores only while it holds the record it
    /// was cut with ([`Explorer::bin_cut`]). A drive's item pastes only onto its drive, and none
    /// into a trash.
    fn paste_from_bin(
        &mut self,
        paths: Vec<PathBuf>,
        dir: PathBuf,
        read: Option<CutId>,
        ctx: &mut Ctx,
    ) -> Reply {
        if !repriseapp::clipboard_files_offered_here() {
            self.bin_cut.clear();
        }
        let items = (paths.into_iter())
            .map(|path| {
                let cut = self.bin_cut.iter().find(|(p, _)| *p == path);
                BinItem {
                    record: cut.map(|(_, t)| t.clone()),
                    path,
                }
            })
            .collect();
        self.restore_into(items, Some(dir), read, ctx)
    }

    /// Copy, move or link `paths` into `dir` on a `PutJob`; `plan` picks each op (`None` skips).
    /// One undo, re-list and error box per batch; a batch started while one runs waits in
    /// `put_queue`. Which items are folders and which names clash is read on a listing thread
    /// ([`Checked`]); a later answer (a dead mount) lands through [`Explorer::take_clashes`]. A
    /// batch putting a folder inside its own tree is refused whole with a message box.
    pub(crate) fn put_all(
        &mut self,
        paths: &[PathBuf],
        dir: &Path,
        plan: &dyn Fn(&Path) -> Option<DropOp>,
        select_landed: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        self.put_batch(paths, dir, plan, select_landed, None, ctx)
    }

    /// [`Explorer::put_all`] for a paste of the cut read `cut`, whose moved files the job's end
    /// takes off the clipboard ([`Reply::cut_moved`]).
    fn put_batch(
        &mut self,
        paths: &[PathBuf],
        dir: &Path,
        plan: &dyn Fn(&Path) -> Option<DropOp>,
        select_landed: bool,
        cut: Option<CutId>,
        ctx: &mut Ctx,
    ) -> Reply {
        if let Some((zip, inner)) = self.zip_into(dir) {
            return self.put_in_zip(paths, (&zip, &inner), ctx);
        }
        let puts: Vec<(PathBuf, DropOp)> = paths
            .iter()
            .filter_map(|src| Some((src.clone(), plan(src)?)))
            .collect();
        if puts.is_empty() {
            return Reply::none();
        }
        for (src, _) in &puts {
            if !self.put_holds.iter().any(|h| src.starts_with(h.path()))
                && let Some(held) = reprisefs::archive::Scratch::hold(src)
            {
                self.put_holds.push(held);
            }
        }
        let title = puts[0].1.failure_title();
        let into = dir.to_path_buf();
        let apps_dirs = apps::default_dirs();
        let read = move || {
            let puts: Vec<_> = puts
                .into_iter()
                .take_while(|_| progress::go_on())
                .map(|(src, op)| {
                    // A link put as a link is never read through (its target may be a dead mount),
                    // so any link counts as a folder and the tree refills either way.
                    let is_dir = match op {
                        DropOp::Shortcut => src.is_dir(),
                        _ => std::fs::symlink_metadata(&src)
                            .is_ok_and(|m| m.is_dir() || m.is_symlink()),
                    };
                    let program = (op == DropOp::Copy)
                        .then(|| apps::program_source(&apps_dirs, &src, &into))
                        .flatten();
                    let is_app = program.is_some();
                    let id = (program.as_deref()).and_then(|p| apps::program_id(&apps_dirs, p));
                    CheckedPut {
                        runs: op == DropOp::Shortcut
                            && std::fs::metadata(&src)
                                .is_ok_and(|m| reprisefs::program::is_program(&src, &m)),
                        src: program.unwrap_or(src),
                        op,
                        is_dir,
                        is_app,
                        id,
                    }
                })
                .collect();
            let into_itself = (puts.iter())
                .position(|p| reprisefs::ops::into_own_tree(&p.src, &into, p.op, p.is_app));
            let clashes = replace::clashes(
                puts.iter().map(|p| (p.src.as_path(), p.op, p.is_app)),
                &into,
            );
            let sources = puts.iter().map(|p| (p.src.as_path(), p.op));
            let clashes = replace::Clashes::read(clashes, sources, |_| into.clone());
            Checked {
                into_itself,
                clashes,
                puts,
            }
        };
        let to = (dir.to_path_buf(), select_landed);
        let check = move || -> JobDone {
            let checked = read();
            Box::new(move |ex, ctx| ex.checked_put(to, cut, checked, ctx))
        };
        self.check_put(dir, &title, check, ctx)
    }

    /// Runs `check`, which reads what a put into `dir` would meet there, on a listing thread as a
    /// [`Look`] and what it gives on the window. The window is busy until then, and `title`'s box
    /// says so when the look is given up ([`Explorer::take_clashes`]).
    pub(crate) fn check_put(
        &mut self,
        dir: &Path,
        title: &str,
        check: impl FnOnce() -> JobDone + Send + 'static,
        ctx: &mut Ctx,
    ) -> Reply {
        let look = Look::default();
        let check = look.over(check);
        let job = if self.clashing.is_empty() {
            match self.read_job(ctx, check) {
                Ok(done) => return done.map_or_else(Reply::none, |done| done(self, ctx)),
                Err(job) => job,
            }
        } else {
            // Behind a batch still being checked, so the prompts come in the order pasted.
            repriseapp::listjob::Job::spawn(Some(&ctx.wake), check)
        };
        let wake = ctx.wake.clone();
        look.give_up_after(self.action_deadline, move || wake.wake());
        self.clashing.push_back(Clashing {
            dir: dir.to_path_buf(),
            job,
            look,
            title: title.to_string(),
        });
        Reply::none()
    }

    /// Asks about the batches whose check ([`Explorer::check_put`]) answered late, in order; one
    /// given up is dropped with an error box.
    pub(crate) fn take_clashes(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let mut reply: Option<Reply> = None;
        while let Some(front) = self.clashing.front() {
            if let Some(Some(done)) = front.job.take() {
                self.clashing.pop_front();
                let put = done(self, ctx);
                reply = Some(reply.unwrap_or_default().and(put));
            } else if front.look.gave_up() {
                let c = self.clashing.pop_front()?;
                log::warn!("explorer: a put's check into {} gave up", c.dir.display());
                self.message_box(
                    &c.title,
                    reprisefs::deadline::not_responding(false, false),
                    ctx,
                );
            } else {
                break;
            }
            reply = Some(reply.unwrap_or_default().and(Reply::redraw_all()));
        }
        reply
    }

    fn checked_put(
        &mut self,
        (dir, select_landed): (PathBuf, bool),
        cut: Option<CutId>,
        c: Checked,
        ctx: &mut Ctx,
    ) -> Reply {
        if let Some(p) = c.into_itself.and_then(|i| c.puts.get(i)) {
            let (title, text) =
                (p.op).failure(&file_label(&p.src), &reprisefs::ops::PutError::Subfolder);
            return self.message_box(&title, text, ctx);
        }
        let folders = c
            .puts
            .iter()
            .map(|p| p.is_dir && p.op != DropOp::Shortcut)
            .collect();
        if c.puts.iter().any(|p| p.id.is_some()) {
            self.app_index.ready();
        }
        let items = c
            .puts
            .into_iter()
            .map(|p| {
                let icon = match p.runs {
                    true => self.program_icon_name(&p.src, ctx),
                    false => self.icon_name_as(&p.src, p.is_dir, ctx),
                };
                let CheckedPut {
                    src,
                    op,
                    is_app,
                    id,
                    ..
                } = p;
                let command = apps::open_command_as(&src, p.is_dir);
                let index = &self.app_index;
                let entry = id.and_then(|id| index.iter().find(|a| a.id == id));
                PutItem {
                    display_name: file_label(&src),
                    src,
                    is_app,
                    tell: entry.and_then(|a| apps::shown_tell(index, a)),
                    op,
                    shortcut: Box::new(move |label| {
                        apps::launcher_text(label, Some(&icon), Launch::Exec(command.as_deref()?))
                    }),
                    replace: None,
                    sub: None,
                    with: None,
                }
            })
            .collect();
        let pending = PendingPut {
            select_landed,
            cut,
            bins: c.clashes.bins,
            ..PendingPut::new(items, folders, dir, None)
        };
        let asker = Asker::new(c.clashes.found).losing(c.clashes.gone);
        self.ask_replace(Pending::Put(pending), asker, ctx)
    }

    /// Whether `pending`'s clashes answer No unasked: the window closed on it, and no one is
    /// there to ask.
    pub(crate) fn answers_unasked(&self, pending: &Pending) -> bool {
        self.closing && !pending.after_close()
    }

    /// Asks about the next clash of `pending`. A closed window has no one to ask, so it answers
    /// No to each ([`Explorer::answers_unasked`]): nothing is replaced and the rest is put. Behind
    /// a box up the paste waits its turn, except behind a busy Connect to Server, whose place the
    /// prompt takes ([`Explorer::raise`]).
    pub(crate) fn ask_replace(
        &mut self,
        pending: Pending,
        mut asker: Asker,
        ctx: &mut Ctx,
    ) -> Reply {
        while self.answers_unasked(&pending) && matches!(asker.step(), Step::Ask { .. }) {
            asker.answer(Answer::No);
        }
        let waits = !self.dialogs.is_empty() && !self.answered && !self.connecting_up();
        let step = asker.step();
        if matches!(step, Step::Cancelled | Step::Done(_)) {
            // The drop's put asks nothing more: a later box is not the drop's.
            self.dropped_at = None;
        }
        match step {
            Step::Cancelled => Reply::none(),
            Step::Ask { .. } if waits => self.raise(Dialog::Paste(Box::new((pending, asker)))),
            Step::Ask { clash, .. } => {
                let files: Vec<_> = (asker.asked().into_iter())
                    .map(|at| (at.0, pending.files(&at)))
                    .collect();
                let held = pending.zip().cloned();
                let ask = Asking {
                    pending,
                    asker,
                    focus: None,
                };
                let read = move || {
                    let is_12h = reprisefs::locale::is_12h();
                    let existing = |path: PathBuf| match &held {
                        Some(into) => {
                            let name = path.file_name().unwrap_or_default().to_owned();
                            let held = crate::intozip::held(into, &name);
                            let modified = held.as_ref().and_then(|c| c.modified);
                            let size = held.map(|c| c.size);
                            ReadSide {
                                path,
                                size: size.map(replace::size_text).unwrap_or_default(),
                                modified: modified
                                    .map(|t| reprisefs::props::format_time(t, is_12h))
                                    .unwrap_or_default(),
                                is_dir: false,
                                held: size.map(|size| (into.inner.join(&name), size)),
                            }
                        }
                        None => ReadSide::of(path, is_12h),
                    };
                    (clash == Clash::File).then(|| AskedFiles {
                        alike: replace::alike(&files),
                        sides: (files.into_iter())
                            .map(|(i, [src, dest])| {
                                (i, [existing(dest), ReadSide::of(src, is_12h)])
                            })
                            .collect(),
                    })
                };
                match self.read_job(ctx, read) {
                    Ok(read) => self.open_replace(ask, read, ctx),
                    Err(job) => {
                        let deadline = Deadline::start(self.action_deadline, ctx);
                        self.raise(Dialog::Reading(Box::new((ask, job, deadline))));
                        Reply::none()
                    }
                }
            }
            Step::Done(verdicts) => {
                let mut pending = match pending {
                    Pending::Put(p) => p,
                    Pending::Restore(r) => {
                        self.remove(r.apply(&verdicts), ctx);
                        return Reply::none();
                    }
                };
                pending.apply(&verdicts);
                pending.same = asker.into_skipped();
                if pending.zip.is_some() {
                    return self.start_zip_add(pending, ctx);
                }
                if !pending.items.is_empty() || !pending.same.is_empty() {
                    if self.put.is_some() {
                        self.put_queue.push_back(pending);
                    } else {
                        let ops = pending.ops();
                        self.start_put(pending, ops, ctx);
                    }
                }
                Reply::none()
            }
        }
    }

    /// Raises the replace prompt for `ask` on its files as `read`, None for a folder's.
    fn open_replace(&mut self, ask: Asking, read: Option<AskedFiles>, ctx: &mut Ctx) -> Reply {
        let Asking {
            pending,
            mut asker,
            focus,
        } = ask;
        let mut sides = Vec::new();
        if let Some(read) = read {
            asker.compared(read.alike);
            sides = read.sides;
        }
        let Step::Ask { index, inside, .. } = asker.step() else {
            return self.ask_replace(pending, asker, ctx);
        };
        let sides = (sides.into_iter()).find_map(|(i, sides)| (i == index).then_some(sides));
        let folder = match inside.as_deref() {
            Some(under) => Some(replace::merge_folder(&pending.landing(index), under)),
            None => match &pending {
                Pending::Put(_) => pending.sub(index).map(String::from),
                // The window in front shows the bin, not the folder the item goes back to.
                Pending::Restore(_) => pending.landing(index).parent().map(crate::place::shown),
            },
        };
        let cancels = pending.cancels(inside.is_some());
        let [_, dest] = pending.files(&(index, inside));
        let (count, taken) = asker.others();
        let (differ, unread) = asker.others_differing();
        let differ = differ.into_iter();
        let others = replacebox::Others {
            count,
            taken,
            differ: differ.map(|i| file_label(&pending.landing(i))).collect(),
            unread,
        };
        let side = |s: ReadSide, ex: &Self, ctx: &mut Ctx| {
            let pick = crate::icons::file_pick(&ex.globs, &s.path, s.is_dir);
            let icon = IconSlot::new(&mut ctx.icons, pick, 32);
            let side = replacebox::Side {
                size: s.size,
                dims: None,
                modified: s.modified,
                icon: icon.icon(),
                picture: None,
            };
            (Box::new(side), icon)
        };
        let (look, pictures) = match &sides {
            Some(sides) => self.look_at(sides, ctx),
            None => (None, false),
        };
        let (subject, sides) = match sides {
            Some([existing, incoming]) => {
                let (existing, a) = side(existing, self, ctx);
                let (incoming, b) = side(incoming, self, ctx);
                let subject = replacebox::Subject::File { existing, incoming };
                (subject, Some([a, b]))
            }
            None => {
                let inside = inside_of(&asker, pending.zip().is_some());
                (replacebox::Subject::Folder(inside), None)
            }
        };
        let icon = IconSlot::chrome(&mut ctx.icons, &["folder"], 32);
        let op = match pending {
            Pending::Put(_) => replacebox::Op::Put,
            Pending::Restore(_) => replacebox::Op::Restore,
        };
        let skip_same = (sides.is_some())
            .then(|| pending.skip_same(&asker))
            .flatten();
        let fields = replacebox::Fields {
            op,
            name: file_label(&dest),
            folder,
            subject,
            icon: icon.icon(),
            others,
            for_all: asker.repeats().then_some(false),
            skip_same,
            comparing: None,
            cancels,
            keep_both: asker.takes_both(),
            for_good: asker.for_good(),
            pictures,
            same: false,
        };
        self.raise(Dialog::Replace(Box::new(ReplaceAsk {
            fields,
            icons: (icon, sides),
            asker,
            pending,
            focus,
            look,
            comparing: None,
        })))
    }

    /// Raises the replace prompt whose sides ([`Explorer::ask_replace`]) were read late. A window
    /// closed meanwhile asks again, which answers No, and so do the pastes waiting behind it.
    pub(crate) fn take_asking(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let reply = self.asking_landed(ctx);
        self.answer_ends();
        reply
    }

    fn asking_landed(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let Some(Dialog::Reading(r)) = self.dialogs.up() else {
            return None;
        };
        let (ask, job, deadline) = &**r;
        let unasked = self.answers_unasked(&ask.pending);
        let Some(read) = job.take() else {
            if !deadline.passed(std::time::Instant::now()) {
                return None;
            }
            let title = ask.pending.failure_title();
            log::warn!("explorer: a replace prompt's files gave up");
            self.take_up();
            if unasked {
                return Some(Reply::none());
            }
            let text = reprisefs::deadline::not_responding(false, false);
            return Some(self.message_box(&title, text, ctx));
        };
        let Some(Dialog::Reading(r)) = self.take_up() else {
            return None;
        };
        let (mut ask, ..) = *r;
        if unasked {
            return Some(self.ask_replace(ask.pending, ask.asker, ctx));
        }
        if ask.asker.others().0 > 0 {
            // The box comes up by itself once a photo's files are compared: an Enter typed before it
            // is seen must not be its Yes.
            ask.focus = Some(replacebox::CANCEL);
        }
        Some(self.open_replace(ask, read, ctx))
    }

    pub(crate) fn start_put(&mut self, pending: PendingPut, ops: Vec<ItemOp>, ctx: &Ctx) {
        let wake = ctx.wake.clone();
        let from = (ops.first().map(|(src, ..)| src))
            .or(pending.same.first().map(|s| &s.src))
            .and_then(|src| src.parent())
            .map(|p| self.title_of(&Place::from_path(p)))
            .unwrap_or_default();
        let batch = reprisefs::jobs::Batch {
            items: pending.items,
            same: pending.same,
            bins: pending.bins.map(|b| *b),
            history: Some(self.undos.clone()),
        };
        let job = PutJob::start_asking(
            batch,
            pending.dir.clone(),
            self.action_deadline,
            move || wake.wake(),
        );
        wake_to_show(ctx);
        let to = self.title_of(&Place::from_path(&pending.dir));
        let progress = crate::copydlg::Progress::new(job.meter().clone(), pending.kind, from, to);
        self.put = Some(Put {
            job,
            dir: pending.dir,
            ops,
            batch: Vec::new(),
            gone: false,
            label: pending.label,
            cut: pending.cut,
            cut_moved: Vec::new(),
            landed: Vec::new(),
            landed_folder: false,
            select_landed: pending.select_landed,
            failed: None,
            left_out: Default::default(),
            progress,
        });
    }

    pub(crate) fn poll_put(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let put = self.poll_running_put(ctx);
        match (put, self.poll_unsettled(ctx)) {
            (Some(put), Some(late)) => Some(put.and(late)),
            (put, late) => put.or(late),
        }
    }

    /// Tells each item an unsettled put landed after all, and records its undo, or clears the
    /// history where it left a file gone for good; lets go of the puts that settled.
    fn poll_unsettled(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let mut told = Vec::new();
        // What did not land as it should have, in one box.
        let mut amiss = reprisefs::ops::Told::default();
        let mut batch = Vec::new();
        let mut replaced_any = false;
        let mut folders = Vec::new();
        let mut filled = Vec::new();
        self.unsettled.retain_mut(|u| {
            // Settled read first: everything the thread sent is in by then.
            let settled = u.job.settled();
            let before = batch.len();
            for ev in u.job.late() {
                if let PutEvent::Did(over) = ev {
                    replaced_any |= over.gone;
                    batch.extend(over.steps);
                    continue;
                }
                match &ev {
                    PutEvent::Unfinished { paths } => amiss.unfinished(paths),
                    PutEvent::Beside {
                        path,
                        name,
                        changed,
                    } => amiss.beside(path, name, *changed),
                    PutEvent::OldBeside { path, name } => amiss.old_beside(path, name),
                    PutEvent::Apart { index, how } => {
                        if let Some((src, ..)) = u.ops.get(*index) {
                            amiss.apart(src, &u.dir, how);
                        }
                    }
                    PutEvent::StaysSame { src } => amiss.stays_same(src),
                    _ => {}
                }
                if let PutEvent::Made { sub, id } = ev {
                    batch.push(Undoable::Folder(u.dir.join(sub), id));
                    if !folders.contains(&u.dir) {
                        folders.push(u.dir.clone());
                    }
                    continue;
                }
                let PutEvent::Landed {
                    index,
                    landed,
                    id,
                    copied,
                    replaced: _,
                    overtaken,
                    unlisted,
                    left,
                    over,
                    relinked,
                } = ev
                else {
                    continue;
                };
                let Some((src, op, name, folder)) = u.ops.get(index) else {
                    continue;
                };
                if moved_whole(*op, &left) {
                    self.departures.removed(src.clone());
                }
                let dest = u.dir.join(&landed);
                let (title, text) = op.landed_late(&landed.to_string_lossy());
                let mut text = Message::from(text);
                if !left.is_empty() {
                    text = text.then(op.left_out(name, &left).1);
                }
                told.push((title, text));
                if *folder {
                    let moved = (*op == DropOp::Move).then_some(src.as_path());
                    for d in tree_refills(&u.dir, moved) {
                        if !folders.contains(&d) {
                            folders.push(d);
                        }
                    }
                }
                replaced_any |= over.gone;
                batch.extend(over.steps);
                if !over.merge && !overtaken {
                    batch.push(Undoable::landed(
                        (src, *op == DropOp::Move),
                        dest,
                        unlisted,
                        id,
                        copied,
                        left.stayed,
                        relinked,
                    ));
                }
            }
            let own = batch.split_off(before);
            batch.extend(named(u.label, own));
            if settled {
                filled.extend(u.job.filled());
            }
            !settled
        });
        told.extend(amiss.into_box());
        let nothing = told.is_empty() && batch.is_empty() && !replaced_any;
        if replaced_any {
            self.record_undos(ctx, |undos| undos.clear());
        } else if !batch.is_empty() {
            self.record_undos(ctx, move |undos| undos.push_all(batch));
        }
        for filled in filled {
            self.make_room(filled, ctx);
        }
        if nothing {
            return None;
        }
        for d in folders {
            self.refill_tree_node(&Place::from_path(&d), ctx);
        }
        // A closing window too: the box keeps it up till it is answered ([`Explorer::owe_boxes`]).
        let mut reply = self.refresh(ctx);
        for (title, text) in told {
            reply = reply.and(self.warning_over(None, &title, text, ctx));
        }
        Some(reply)
    }

    fn poll_running_put(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let put = self.put.as_mut()?;
        let mut finished = false;
        let mut ask = None;
        for ev in put.job.poll() {
            match ev {
                PutEvent::Made { sub, id } => {
                    put.landed_folder = true;
                    put.batch.push(Undoable::Folder(put.dir.join(sub), id));
                }
                PutEvent::Landed {
                    index,
                    landed,
                    id,
                    copied,
                    replaced: _,
                    overtaken,
                    unlisted,
                    left,
                    over,
                    relinked,
                } => {
                    let dest = put.dir.join(&landed);
                    put.note_landed(dest.clone(), overtaken);
                    let (src, op, name, folder) = &put.ops[index];
                    put.landed_folder |= folder;
                    if moved_whole(*op, &left) {
                        self.departures.removed(src.clone());
                        if put.cut.is_some() {
                            put.cut_moved.push(src.clone());
                        }
                    }
                    if !left.is_empty() {
                        let failed = |why| Reason::Put(*op, why);
                        let told = op.left_out(name, &left);
                        put.left_out.left_out(told, name, &left, failed);
                    }
                    put.gone |= over.gone;
                    put.batch.extend(over.steps);
                    if over.merge || overtaken {
                        continue;
                    }
                    put.batch.push(Undoable::landed(
                        (src, *op == DropOp::Move),
                        dest,
                        unlisted,
                        id,
                        copied,
                        left.stayed,
                        relinked,
                    ));
                }
                PutEvent::Did(over) => {
                    put.gone |= over.gone;
                    put.batch.extend(over.steps);
                }
                PutEvent::Failed {
                    index,
                    error,
                    merged,
                    inside,
                } => {
                    let (_, op, name, _) = &put.ops[index];
                    let failure = match merged || inside {
                        true => op.failure(name, &error),
                        false => op.whole_failure(name, &error),
                    };
                    let why = Reason::Put(*op, error.to_string());
                    let meter = &put.progress.meter;
                    if meter.cancelled() {
                        put.failed = Some(failure);
                    } else if meter.skips_all() {
                        put.left_out.failed(failure, name, why);
                        meter.decide(reprisefs::progress::Decision::Skip);
                    } else {
                        let item = (!inside).then(|| (failure.clone(), name.clone(), why));
                        put.left_out.asks(item);
                        ask = Some(failure);
                    }
                }
                PutEvent::Unflushed { error } => {
                    let op = put.ops.first().map_or(DropOp::Copy, |o| o.1);
                    put.failed.get_or_insert(op.unflushed(&error));
                }
                PutEvent::Beside {
                    path,
                    name,
                    changed,
                } => put.left_out.beside(&path, &name, changed),
                PutEvent::OldBeside { path, name } => put.left_out.old_beside(&path, &name),
                PutEvent::Apart { index, how } => {
                    put.left_out.apart(&put.ops[index].0, &put.dir, &how);
                }
                PutEvent::StaysSame { src } => put.left_out.stays_same(&src),
                PutEvent::Differs { src } => put.left_out.differs(&src),
                PutEvent::Unchecked => {
                    put.failed.get_or_insert(DropOp::unchecked());
                }
                PutEvent::Unfinished { paths } => put.left_out.unfinished(&paths),
                PutEvent::Undated => {
                    if put.landed.iter().any(Option::is_some) {
                        put.left_out.undated();
                    }
                }
                PutEvent::Finished => finished = true,
            }
        }
        if !finished && let Some((title, text)) = ask {
            let meter = put.progress.meter.clone();
            return Some(self.ask_failed(
                reprisefs::progress::Asked::new(meter),
                &title,
                text,
                ctx,
            ));
        }
        // A job that ended does not wait for an answer: its end tells the failure.
        if let Some(failure) = ask {
            put.failed = Some(failure);
        }
        if !finished {
            return Some(Reply::none());
        }
        let mut put = self.put.take()?;
        self.job_ended(&put.progress.meter, ctx);
        // Kept even when settled: what landed late may be waiting in it.
        self.unsettled.push(Unsettled {
            job: put.job,
            dir: put.dir.clone(),
            ops: put.ops.clone(),
            label: put.label,
        });
        let failed = put.failed.take();
        let failed = failed.map(|(title, text)| (title, reprisefs::ops::on_a_line(&text)));
        let first = (put.landed.iter().flatten().next())
            .or(put.ops.first().map(|(src, ..)| src))
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy())
            .unwrap_or_default();
        let told = failed.as_ref().map(|(t, x)| (&**t, &**x));
        put.progress.ended(&first, put.landed.len(), told);
        self.publish_task_progress();
        let batch = named(put.label, std::mem::take(&mut put.batch));
        match put.gone {
            true => self.record_undos(ctx, |undos| undos.clear()),
            false => self.record_undos(ctx, move |undos| undos.push_all(batch)),
        }
        if put.landed_folder {
            let moved = (put.ops.iter())
                .filter(|(_, op, ..)| *op == DropOp::Move)
                .map(|(src, ..)| src.as_path());
            for d in tree_refills(&put.dir, moved) {
                self.refill_tree_node(&Place::from_path(&d), ctx);
            }
        }
        let mut reply = self.refresh(ctx);
        let landed: Vec<PathBuf> = put.landed.into_iter().flatten().collect();
        if put.select_landed
            && self.place.path().as_deref() == Some(&*put.dir)
            && !landed.is_empty()
        {
            self.select_once_listed(self.place.clone(), landed, ctx);
        }
        match (failed, put.left_out.into_box()) {
            (Some((title, text)), Some((_, left))) => {
                reply = self.message_box(&title, Message::from(text).then(left), ctx);
            }
            (Some((title, text)), None) => reply = self.message_box(&title, text, ctx),
            (None, Some((title, text))) => reply = self.warning_over(None, &title, text, ctx),
            (None, None) => {}
        }
        if let Some(next) = self.put_queue.pop_front() {
            let ops = next.ops();
            self.start_put(next, ops, ctx);
        }
        Some(Reply {
            cut_moved: (put.cut)
                .filter(|_| !put.cut_moved.is_empty())
                .map(|read| CutMoved {
                    read,
                    moved: put.cut_moved,
                })
                .into_iter()
                .collect(),
            ..reply
        })
    }

    /// Run `edit` on the session's undo history on a thread off the loop, after every edit this
    /// window queued before it: each edit rewrites the whole history, which may run to megabytes.
    /// Its result runs on the window like a job's, which a close waits for. The Undo rows stay
    /// greyed till then ([`Explorer::sync_undo`]).
    pub(crate) fn edit_undos(
        &mut self,
        ctx: &Ctx,
        edit: impl FnOnce(&reprisefs::undo::SharedUndo) -> JobDone + Send + 'static,
    ) {
        let mut edit: UndoEdit = Box::new(move |undos| {
            // A panic still takes the edit off the window's count, and the edits behind it run.
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| edit(undos)));
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| {
                ex.undo_edits_pending -= 1;
                match done {
                    Ok(done) => done(ex, ctx),
                    Err(_) => {
                        ex.sync_undo();
                        Reply::redraw()
                    }
                }
            })
        });
        self.jobs_pending += 1;
        self.undo_edits_pending += 1;
        if let Some(tx) = &self.undo_edits {
            match tx.send(edit) {
                Ok(()) => return,
                Err(e) => edit = e.0,
            }
        }
        let (tx, rx) = std::sync::mpsc::channel::<UndoEdit>();
        let (undos, done, wake) = (self.undos.clone(), self.jobs_tx.clone(), ctx.wake.clone());
        let spawned = std::thread::Builder::new()
            .name("reprise-explorer-undo".into())
            .spawn(move || {
                for edit in rx {
                    if done.send(edit(&undos)).is_ok() {
                        wake.wake();
                    }
                }
            });
        if let Err(e) = spawned {
            log::warn!("explorer: no thread for the undo history ({e}); editing it on the window");
            let _ = self.jobs_tx.send(edit(&self.undos));
            ctx.wake.wake();
            return;
        }
        let _ = tx.send(edit);
        self.undo_edits = Some(tx);
    }

    /// [`Explorer::edit_undos`] for an edit the window learns of through its Undo rows alone.
    pub(crate) fn record_undos(
        &mut self,
        ctx: &Ctx,
        edit: impl FnOnce(&reprisefs::undo::SharedUndo) + Send + 'static,
    ) {
        self.edit_undos(ctx, move |undos| {
            edit(undos);
            Box::new(|ex: &mut Explorer, _: &mut Ctx| {
                ex.sync_undo();
                Reply::redraw()
            })
        });
    }

    /// Cuts the bins that a put or an undo `filled` back to their limits, off the loop, once every
    /// edit queued before is in the history ([`reprisefs::undo::SharedUndo::make_all_room`]).
    pub(crate) fn make_room(&mut self, filled: reprisefs::undo::Filled, ctx: &Ctx) {
        self.edit_undos(ctx, move |undos| {
            let undos = undos.clone();
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| {
                ex.sync_undo();
                ex.spawn_job(ctx, move || {
                    if let Some(bins) = reprisefs::trash::Bins::system() {
                        undos.make_all_room(&bins, filled);
                    }
                    Box::new(|ex: &mut Explorer, _: &mut Ctx| {
                        ex.sync_undo();
                        Reply::redraw()
                    })
                });
                Reply::redraw()
            })
        });
    }

    /// Run `work` on a thread; its result runs on the window at the next wake. Used for slow work
    /// that changes files or drives (deletes, Empty, mounts), which a close waits for. False when
    /// no thread could start: the work is dropped.
    pub(crate) fn spawn_job(
        &mut self,
        ctx: &Ctx,
        work: impl FnOnce() -> JobDone + Send + 'static,
    ) -> bool {
        let tx = self.jobs_tx.clone();
        let wake = ctx.wake.clone();
        self.jobs_pending += 1;
        let spawned = std::thread::Builder::new()
            .name("reprise-explorer-job".into())
            .spawn(move || {
                if tx.send(work()).is_ok() {
                    wake.wake();
                }
            });
        if let Err(e) = &spawned {
            self.jobs_pending -= 1;
            log::warn!("explorer: cannot spawn a job thread ({e}); the work was dropped");
        }
        spawned.is_ok()
    }

    /// [`Explorer::spawn_job`] for work that only reads, on a listing thread
    /// ([`Explorer::spawn_read`]) a close does not wait for: a FIFO or a dead mount it hangs on
    /// never holds the closed window's process.
    pub(crate) fn spawn_read_job(
        &mut self,
        ctx: &Ctx,
        read: impl FnOnce() -> JobDone + Send + 'static,
    ) {
        let job = self.spawn_read(ctx, read);
        self.reads.push(job);
    }

    /// The reads [`Explorer::spawn_read_job`] started that have answered, run on the window.
    pub(crate) fn take_reads(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let mut done = Vec::new();
        self.reads.retain(|j| match j.take() {
            Some(d) => {
                done.push(d);
                false
            }
            None => true,
        });
        done.into_iter().map(|d| d(self, ctx)).reduce(Reply::and)
    }

    pub(crate) fn poll_jobs(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let mut reply: Option<Reply> = None;
        while let Ok(done) = self.jobs_rx.try_recv() {
            self.jobs_pending = self.jobs_pending.saturating_sub(1);
            let r = done(self, ctx);
            self.answer_ends();
            reply = Some(match reply {
                Some(was) => was.and(r),
                None => r,
            });
        }
        reply
    }

    /// Whether no put is running, queued, being checked or asking about a clash.
    pub(crate) fn puts_idle(&self) -> bool {
        self.put.is_none()
            && self.put_queue.is_empty()
            && self.clashing.is_empty()
            && self.unsettled.iter().all(|u| u.job.settled())
            && !(self.dialogs.iter()).any(|d| {
                matches!(
                    d,
                    Dialog::Paste(_) | Dialog::Reading(_) | Dialog::Replace(_)
                )
            })
    }

    pub(crate) fn busy(&self) -> bool {
        self.put.is_some()
            || self.unsettled.iter().any(|u| !u.job.settled())
            || !self.clashing.is_empty()
            || self.removing.is_some()
            || self.extracting.is_some()
            || self.jobs_pending > 0
            || !self.opening.is_empty()
            || !self.picks.is_empty()
            || !self.launches.is_empty()
            || self.dialogs.iter().any(|d| matches!(d, Dialog::Reading(_)))
            || !self.acting.is_empty()
            || !self.send.sends.is_empty()
            || self.drag_copies.iter().any(crate::drag::DragCopy::holds)
            || !self.browse_left.is_empty()
            || self.favorites_busy()
            || self.pins.as_ref().is_some_and(|p| p.has_failed())
    }

    /// File > Close or the close box. With work in flight or a Properties sheet up the window
    /// hides, its view stops ([`Explorer::stop_view`]), and the process quits once
    /// [`Explorer::closed_out`]. The hidden window asks nothing: the box up (the taskbar's Close
    /// passes it) and those waiting are dismissed ([`Explorer::dismiss`]), which ends a job held
    /// on a failed item, and every replace prompt answers No, so the rest of its paste is put. A
    /// Properties sheet stays, ownerless, with its boxes, and a Restore started from it later
    /// asks; Folder Options and the preview go with the window.
    pub fn close(&mut self, ctx: &mut Ctx) -> Reply {
        self.flush_settings(ctx);
        if crate::settings::writes_stuck() {
            // Writes run in order, so this holds the close until the newest is written.
            let written = crate::settings::queued_done();
            self.spawn_job(ctx, move || {
                let _ = written.wait(repriseapp::CLOSE_WAIT);
                Box::new(|_: &mut Explorer, _: &mut Ctx| Reply::none())
            });
        }
        // A password check is a job the close would wait for.
        self.archives.cancel();
        self.archives.close_beside();
        self.closing = self
            .dialogs
            .iter()
            .any(|d| !matches!(d, Dialog::Reading(_)));
        // A paste's work stays: behind a prompt whose files are being read, `take_asking` and
        // `ask_pastes` answer them in turn.
        let kept = self.kept_sheets();
        let dropped = |d: &Dialog| d.shows() && !d.sheet().is_some_and(|s| kept.contains(&s));
        for d in self.dialogs.withdraw(dropped) {
            self.dismiss(d, ctx);
        }
        self.ask_pastes(ctx);
        self.answer_ends();
        (self.preview, self.folder_opts) = (None, None);
        if self.busy() || self.sheets_left() {
            self.closing = true;
            self.stop_view();
            return Reply::none();
        }
        Reply {
            quit: true,
            ..Default::default()
        }
    }

    /// The closed window's turn after an event ([`Explorer::owe_boxes`]), quitting its process
    /// once no box is owed, no work is in flight and no Properties sheet is left.
    pub(crate) fn closed_out(&mut self, ctx: &mut Ctx) -> Reply {
        if !self.closing {
            return Reply::none();
        }
        let asked = self.owe_boxes(ctx);
        let quit = self.dialog().is_none() && !self.busy() && !self.sheets_left();
        Reply { quit, ..asked }
    }

    /// Keeps the boxes the closed window owes, up with no folder window till answered: an error,
    /// a kept sheet's question, the replace prompt of a Restore started from one, or the question
    /// before a change of permissions that Undo has no room for. Any other
    /// question raised since the close is dismissed unasked, and a paste it held up asks next.
    fn owe_boxes(&mut self, ctx: &mut Ctx) -> Reply {
        let kept = self.kept_sheets();
        let question = |d: &Dialog| {
            d.shows()
                && !matches!(d, Dialog::Message { .. })
                && !matches!(d, Dialog::Replace(r) if r.pending.after_close())
                && !matches!(d, Dialog::Confirm(c) if c.no_undo.is_some())
                && !d.sheet().is_some_and(|s| kept.contains(&s))
        };
        for d in self.dialogs.withdraw(question) {
            self.dismiss(d, ctx);
        }
        let asked = self.ask_pastes(ctx);
        self.answer_ends();
        asked
    }

    /// The title and text of the box a failed item raised ([`Explorer::ask_failed`]), answered
    /// `d` through its button, then the jobs run out.
    #[cfg(test)]
    pub(crate) fn answer_failed(
        &mut self,
        d: reprisefs::progress::Decision,
        ctx: &mut Ctx,
    ) -> Option<(String, String)> {
        use reprisefs::progress::Decision;
        let Some(Dialog::Confirm(c)) = self.dialogs.up() else {
            return None;
        };
        c.job.as_ref()?;
        let said = (c.title.to_string(), c.text.clone());
        let button = match d {
            Decision::Skip => 0,
            Decision::Retry => 2,
            Decision::Pending | Decision::Abort => 3,
        };
        let id = reprisekit::controls::dlgtemplate::BUTTON_IDS[button];
        self.dialog_outcome(reprisekit::controls::form::Event::Pressed(id), ctx);
        self.finish_puts(ctx);
        Some(said)
    }

    #[cfg(test)]
    pub(crate) fn finish_puts(&mut self, ctx: &mut Ctx) -> Reply {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let mut reply = Reply::none();
        while (self.busy() && !self.holds_a_job()) || self.tip_walk_out() || !self.reads.is_empty()
        {
            assert!(
                std::time::Instant::now() < until,
                "the jobs run out; a job waits for an answer behind the box up: {}",
                self.job_waits_behind()
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
            if let Some(r) = self.take_reads(ctx) {
                reply = reply.and(r);
            }
            if let Some(r) = self.poll_put(ctx) {
                reply = reply.and(r);
            }
            if let Some(r) = self.poll_removal(ctx) {
                reply = reply.and(r);
            }
            if self.poll_tip_walk(ctx) {
                reply = reply.and(Reply::redraw());
            }
            if let Some(r) = self.poll_jobs(ctx) {
                reply = reply.and(r);
            }
            if let Some(r) = self.take_acting(ctx) {
                reply = reply.and(r);
            }
            if let Some(r) = self.take_send_reads(ctx) {
                reply = reply.and(r);
            }
        }
        reply
    }

    /// Delete (or Shift+Delete): a Confirm box per [`reprisefs::bincap::delete_mode`]. Items with
    /// no Recycle Bin, or already in one, are erased (the latter always asked about). Each item's
    /// fate is read on a listing thread: it stats the item and its mount.
    pub fn confirm_delete(&mut self, erase: bool, ctx: &mut Ctx) -> Reply {
        use reprisefs::bincap::delete_mode;
        if self.zip_view().is_some() {
            return self.confirm_zip_delete(ctx);
        }
        if let Some(zip) = self.locked_zip_view()
            && !self.sv.selection.is_empty()
        {
            let why = reprisefs::archive::refusal(None);
            let text = reprisefs::zipwrite::failure(&zip, &why);
            return self.message_box(&delete_title(), text, ctx);
        }
        let in_bin = self.place == Place::RecycleBin;
        if self.place.read_only() && !in_bin {
            return Reply::none();
        }
        let paths = self.selected_paths();
        if paths.is_empty() {
            return Reply::none();
        }
        let single = match self.picked().collect::<Vec<_>>()[..] {
            [(i, _)] => Some(i),
            _ => None,
        };
        let only = single.and_then(|i| self.items.get(i));
        let is_dir = only.is_some_and(|it| it.is_dir && !it.is_link);
        let name = only.map(|it| it.label().to_string()).unwrap_or_default();
        let kind = ConfirmKind::of(paths.len(), is_dir);
        let selected = single.and_then(|i| self.sv.entries.get(i));
        let own_icon = selected
            .and_then(|e| {
                e.icon32
                    .as_ref()
                    .or(e.icon.as_ref())
                    .or(e.icon48.as_ref())
                    .or(e.thumb_icon.as_ref())
            })
            .and_then(|worn| self.list_icons.name_of(worn))
            .map(str::to_string);
        let picked = in_bin.then(|| self.selected_bin_items());
        let read = paths.clone();
        let work = move |_: &Gate| {
            let asked = |it: BinItem| {
                let now = Arrival::of(&it.path, it.record.as_ref());
                (it, now)
            };
            let bin = picked.map(|items| items.into_iter().map(asked).collect());
            (read_fates(&read), bin)
        };
        let action = Action::reads(delete_title());
        self.act(ctx, action, work, move |ex, (read, bin), ctx| {
            let mode = delete_mode(read.confirm, &read.fates, erase);
            if !in_bin && !mode.ask {
                return ex.delete_now(&paths, &mode.erase, ctx);
            }
            let no_bin = if in_bin { BinLack::None } else { mode.no_bin };
            let erase = in_bin || mode.erases();
            let own = own_icon.as_deref().filter(|_| erase);
            let names: Vec<&str> = own.into_iter().chain(TRASH_ICON.iter().copied()).collect();
            let icon = IconSlot::chrome(&mut ctx.icons, &names, 32);
            let mut c = ex.delete_question(kind, &name, paths, erase, no_bin, icon, None, bin);
            c.text = read.others.lead(kind, c.text);
            if !in_bin {
                c.erase_each = mode.erase;
            }
            ex.raise(Dialog::Confirm(c))
        })
    }

    /// The Folders tree's Delete, or Shift+Delete (`erase`), on the folder `path` labelled
    /// `name`, its fate read on a listing thread as [`Explorer::confirm_delete`] reads a
    /// selection's. It asks with the confirmation off too: the tree goes to the folder above once
    /// a folder went, so a held key would delete its way up.
    pub(crate) fn confirm_node_delete(
        &mut self,
        path: PathBuf,
        name: String,
        erase: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        let read = vec![path.clone()];
        let work = move |_: &Gate| read_fates(&read);
        let action = Action::reads(delete_title());
        self.act(ctx, action, work, move |ex, read, ctx| {
            let mode = reprisefs::bincap::delete_mode(read.confirm, &read.fates, erase);
            let icon = IconSlot::chrome(&mut ctx.icons, TRASH_ICON, 32);
            let erase = mode.erases();
            let (kind, no_bin) = (ConfirmKind::Folder, mode.no_bin);
            let paths = vec![path];
            let mut c = ex.delete_question(kind, &name, paths, erase, no_bin, icon, None, None);
            c.text = read.others.lead(kind, c.text);
            ex.raise(Dialog::Confirm(c))
        })
    }

    /// Delete, or Shift+Delete, in a compressed folder of a zip that takes files
    /// ([`Explorer::zip_view`]): always asked, as for a drive with no Recycle Bin, worded as a
    /// plain removal that Undo takes back, led by why Undo cannot when the listing shows it cannot
    /// ([`reprisefs::zipwrite::delete_undo`]). Yes rewrites the zip without the selection.
    fn confirm_zip_delete(&mut self, ctx: &mut Ctx) -> Reply {
        let Some((zip, _)) = self.zip_view() else {
            return Reply::none();
        };
        let zip = zip.to_path_buf();
        // `picked` leaves a compressed folder's entries out, as they are not on disk.
        let paths = self.selection_paths();
        let roots: Vec<PathBuf> = (paths.iter())
            .filter_map(|p| Some(self.place.archive_entry(p)?.1))
            .filter(|r| !r.as_os_str().is_empty())
            .collect();
        if roots.is_empty() || roots.len() != paths.len() {
            return Reply::none();
        }
        let single = self.sv.selection.single();
        let only = single.and_then(|i| self.items.get(i));
        let is_dir = only.is_some_and(|it| it.is_dir);
        let name = only.map(|it| it.label().to_string()).unwrap_or_default();
        let kind = ConfirmKind::of(roots.len(), is_dir);
        let own_icon = (single.and_then(|i| self.sv.entries.get(i)))
            .and_then(|e| {
                e.icon32
                    .as_ref()
                    .or(e.icon.as_ref())
                    .or(e.icon48.as_ref())
                    .or(e.thumb_icon.as_ref())
            })
            .and_then(|worn| self.list_icons.name_of(worn))
            .map(str::to_string);
        let names: Vec<&str> = (own_icon.as_deref().into_iter())
            .chain(TRASH_ICON.iter().copied())
            .collect();
        let icon = IconSlot::chrome(&mut ctx.icons, &names, 32);
        let entries = self.archives.kept(&zip).unwrap_or_default();
        let no_undo = reprisefs::zipwrite::delete_undo(&entries, &roots).err();
        self.zip_delete_box((zip, roots), (kind, &name, icon), no_undo.as_ref())
    }

    /// The Confirm box of a Delete of the entries `roots` of `zip`, which removes them for good
    /// when `no_undo` says why Undo cannot take it back.
    fn zip_delete_box(
        &mut self,
        (zip, roots): (PathBuf, Vec<PathBuf>),
        (kind, name, icon): (ConfirmKind, &str, IconSlot),
        no_undo: Option<&reprisefs::zipwrite::NoUndo>,
    ) -> Reply {
        let count = roots.len();
        let none = BinLack::None;
        let mut c = self.delete_question(kind, name, roots, true, none, icon, None, None);
        (c.title, c.text) = reprisefs::bincap::zip_delete_prompt(kind, name, count, no_undo);
        c.in_zip = Some((zip, no_undo.is_some()));
        self.raise(Dialog::Confirm(c))
    }

    /// A Delete of `roots` in `zip` that deleted nothing, as Undo could not take it back
    /// (`no_undo`): its Confirm box again, saying why, Yes deleting for good.
    pub(crate) fn ask_delete_for_good(
        &mut self,
        (zip, roots): (PathBuf, Vec<PathBuf>),
        no_undo: &reprisefs::zipwrite::NoUndo,
        ctx: &mut Ctx,
    ) -> Reply {
        let entries = self.archives.kept(&zip).unwrap_or_default();
        let is_dir = match &roots[..] {
            [root] => {
                (entries.iter()).any(|e| e.path.starts_with(root) && e.path != *root)
                    || (entries.iter())
                        .any(|e| e.path == *root && e.kind == reprisefs::archive::Kind::Folder)
            }
            _ => false,
        };
        let name = roots
            .first()
            .map(|r| reprisefs::bincap::label(r))
            .unwrap_or_default();
        let kind = ConfirmKind::of(roots.len(), is_dir);
        let icon = IconSlot::chrome(&mut ctx.icons, TRASH_ICON, 32);
        self.zip_delete_box((zip, roots), (kind, &name, icon), Some(no_undo))
    }

    /// Empty Recycle Bin, with or without a folder window: asks over what the bins hold, hidden
    /// items too, and nothing when they hold none. Yes erases what was read here and no more. A
    /// drive whose bin could not be read is named, in a box of its own when there is nothing to ask.
    pub fn confirm_empty_bin(&mut self, ctx: &mut Ctx) -> Reply {
        let work = |_: &Gate| {
            let counted = Bins::system()
                .map(|bins| bins.counted())
                .unwrap_or_default();
            let one = counted.only().map(|f| {
                let meta = std::fs::symlink_metadata(&f).ok();
                let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
                let name = match meta.and_then(|m| apps::shortcut_at(&f, &m)) {
                    Some(shortcut) => shortcut.name().to_string(),
                    None => {
                        reprisefs::trash::trashed(&f).map_or_else(|_| file_label(&f), |t| t.name)
                    }
                };
                (name, is_dir)
            });
            (counted, one)
        };
        self.act(
            ctx,
            Action::reads(delete_title()),
            work,
            |ex, (counted, one), ctx| {
                let count = counted.count();
                if count == 0 {
                    return match counted.left_out() {
                        Some(text) => ex.message_box(&delete_title(), text, ctx),
                        None => Reply::none(),
                    };
                }
                let (name, is_dir) = one.unwrap_or_default();
                let kind = ConfirmKind::of(count, is_dir);
                let icon = IconSlot::chrome(&mut ctx.icons, TRASH_ICON, 32);
                let (paths, none) = (Vec::new(), BinLack::None);
                let asked = Some(counted.clone());
                let mut c = ex.delete_question(kind, &name, paths, true, none, icon, asked, None);
                c.text = counted.lead(c.text, ex.folders.show_hidden);
                ex.raise(Dialog::Confirm(c))
            },
        )
    }

    /// `--delete`: Delete, or Shift+Delete with `erase`, on `paths` with no folder window, asked
    /// as [`Explorer::confirm_delete`] asks of a selection outside the Recycle Bin.
    pub(crate) fn confirm_delete_paths(
        &mut self,
        paths: Vec<PathBuf>,
        erase: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        self.ask_delete_paths(paths, erase, None, ctx)
    }

    /// [`Explorer::confirm_delete_paths`]; with `undo`, the question before that Undo entry takes
    /// back the copies `paths`, whose Yes, or no question, runs the Undo instead of a Delete.
    fn ask_delete_paths(
        &mut self,
        paths: Vec<PathBuf>,
        erase: bool,
        undo: Option<reprisefs::undo::EntryId>,
        ctx: &mut Ctx,
    ) -> Reply {
        let read = paths.clone();
        let work = move |_: &Gate| {
            // A link to a folder deletes as a file: only the link goes.
            let one = match read.as_slice() {
                [p] => {
                    let meta = std::fs::symlink_metadata(p).ok();
                    let shortcut = meta.and_then(|m| apps::shortcut_at(p, &m));
                    let label = shortcut.map(|s| s.name().to_string());
                    Some((label, p.is_dir() && !p.is_symlink()))
                }
                _ => None,
            };
            (read_fates(&read), one)
        };
        self.act(
            ctx,
            Action::reads(delete_title()),
            work,
            move |ex, read, ctx| {
                let (read, one) = read;
                let mode = reprisefs::bincap::delete_mode(read.confirm, &read.fates, erase);
                match (mode.ask, undo) {
                    (false, Some(entry)) => {
                        return ex.reverse_entry(entry, mode.erases(), false, ctx);
                    }
                    (false, None) => return ex.delete_now(&paths, &mode.erase, ctx),
                    (true, _) => {}
                }
                let is_dir = one.as_ref().is_some_and(|(_, d)| *d);
                let name = match (paths.as_slice(), one) {
                    ([p], Some((label, _))) => label.unwrap_or_else(|| file_label(p)),
                    _ => String::new(),
                };
                let own = match paths.as_slice() {
                    [p] if mode.erases() => Some(ex.icon_name_as(p, is_dir, ctx)),
                    _ => None,
                };
                let names: Vec<&str> = (own.as_deref().into_iter())
                    .chain(TRASH_ICON.iter().copied())
                    .collect();
                let icon = IconSlot::chrome(&mut ctx.icons, &names, 32);
                let kind = ConfirmKind::of(paths.len(), is_dir);
                let erase = mode.erases();
                // Said of the shortcuts, as what they open may be selected in the window under it.
                let shortcuts = undo.is_some() && ex.undo == Some(Label::Shortcut) && !erase;
                let shortcuts = shortcuts.then(|| {
                    tr!(
                        "fileops-undo-shortcuts",
                        count = paths.len(),
                        name = name.as_str()
                    )
                });
                let mut c =
                    ex.delete_question(kind, &name, paths, erase, mode.no_bin, icon, None, None);
                if let Some(text) = shortcuts {
                    c.text = text;
                }
                c.text = read.others.lead(kind, c.text);
                c.erase_each = mode.erase;
                c.undo = undo.map(|entry| (entry, erase));
                ex.raise(Dialog::Confirm(c))
            },
        )
    }

    /// `--put`: `sources` copied, moved or linked into `dir` as a paste puts them, with no folder
    /// window; a source moved into the folder that holds it stays. A move of Recycle Bin items
    /// restores them as a paste of a bin cut does.
    pub(crate) fn put_paths(
        &mut self,
        op: DropOp,
        sources: &[PathBuf],
        dir: &Path,
        ctx: &mut Ctx,
    ) -> Reply {
        if op == DropOp::Move && all_bin_entries(sources) {
            return self.paste_from_bin(sources.to_vec(), dir.to_path_buf(), None, ctx);
        }
        let (cut, shortcut) = (op == DropOp::Move, op == DropOp::Shortcut);
        let plan = |src: &Path| plan_paste(cut, shortcut, src, dir);
        self.put_all(sources, dir, &plan, false, ctx)
    }

    /// Yes on [`Explorer::confirm_empty_bin`]'s question: what it `counted` goes, and with it the
    /// undos that would put it back. A bin that fails keeps its undos.
    pub(crate) fn empty_bin_now(
        &mut self,
        counted: &reprisefs::trash::Counted,
        ctx: &mut Ctx,
    ) -> Reply {
        self.remove(crate::removing::PendingRemoval::empty(counted), ctx);
        Reply::none()
    }

    /// The Recycle Bin's Restore: the selection (or every item) back where `.trashinfo` says
    /// ([`Explorer::restore_items`]). Runs on a job; the first failure stops the rest.
    pub fn restore(&mut self, ctx: &mut Ctx) -> Reply {
        if self.place != Place::RecycleBin {
            return Reply::none();
        }
        let mut items = self.selected_bin_items();
        if items.is_empty() {
            items = (0..self.items.len())
                .filter_map(|i| self.bin_item(i))
                .collect();
        }
        self.restore_items(items, ctx)
    }

    /// Restore of `items`. An item whose original name is taken asks first, as a paste does
    /// ([`replace::restore_clashes`]); the names are read off the loop.
    pub(crate) fn restore_items(&mut self, items: Vec<BinItem>, ctx: &mut Ctx) -> Reply {
        self.restore_into(items, None, None, ctx)
    }

    /// [`Explorer::restore_items`] into folder `into` instead of where each came from: a paste of
    /// items cut in the Recycle Bin as `read`, the records it lacks read here. A paste
    /// [`bin_paste_refused`] is told in a box. The check and the record reads run off the loop.
    fn restore_into(
        &mut self,
        mut items: Vec<BinItem>,
        into: Option<PathBuf>,
        read: Option<CutId>,
        ctx: &mut Ctx,
    ) -> Reply {
        if items.is_empty() {
            return Reply::none();
        }
        let after_close = self.closing;
        let to_dir = into.clone();
        let work = move |_: &Gate| {
            if let Some(dir) = &to_dir {
                if let Some(refused) = bin_paste_refused(&items, dir) {
                    return Err(refused);
                }
                let bare = items.iter_mut().filter(|it| it.record.is_none());
                for it in bare.take_while(|_| progress::go_on()) {
                    it.record = reprisefs::trash::trashed(&it.path).ok();
                }
            }
            // An item no longer the one listed asks nothing: its restore fails.
            let to: Vec<Option<PathBuf>> = (items.iter())
                .take_while(|_| progress::go_on())
                .map(|it| {
                    let listed = reprisefs::trash::check_listed(&it.path, it.record.as_ref());
                    let t = it.record.as_ref().filter(|_| listed.is_ok())?;
                    Some(match &to_dir {
                        Some(dir) => dir.join(t.original.file_name()?),
                        None => t.original.clone(),
                    })
                })
                .collect();
            let paths =
                || (items.iter().zip(&to)).map(|(it, to)| (it.path.as_path(), to.as_deref()));
            let clashes = replace::restore_clashes(paths());
            let gone = replace::restore_losses(&clashes, paths());
            Ok((items, to, clashes, gone))
        };
        let title = tr!("removing-poll-removal-error-restoring-file-or-folder");
        self.act(
            ctx,
            Action::looks(title.clone()),
            work,
            move |ex, done, ctx| {
                let (items, to, clashes, gone) = match done {
                    Ok(done) => done,
                    Err(text) => return ex.message_box(&title, text, ctx),
                };
                if clashes.iter().all(Option::is_none) {
                    let items = items.into_iter().map(|it| (it, None)).collect();
                    let restore =
                        crate::removing::PendingRemoval::restore(items, into, read, after_close);
                    ex.remove(restore, ctx);
                    return Reply::none();
                }
                let items = (items.into_iter().zip(to))
                    .map(|(it, to)| (it, to.unwrap_or_default()))
                    .collect();
                let pending = Pending::Restore(PendingRestore {
                    items,
                    into,
                    read,
                    after_close,
                });
                // A merge sends what it replaces to the bin with no numbered name to take.
                let asker = Asker::new(clashes).keeping(KeepBoth::Items).losing(gone);
                ex.ask_replace(pending, asker, ctx)
            },
        )
    }

    /// Yes on the Confirm box: on a job, remove each path `erase` marks and trash the rest as one
    /// undo. Items too big for their Recycle Bin are asked about one at a time first
    /// ([`Explorer::too_big_step`]).
    pub(crate) fn delete_now(&mut self, paths: &[PathBuf], erase: &[bool], ctx: &mut Ctx) -> Reply {
        let paths = paths.to_vec();
        let erase = erase.to_vec();
        let from = self.title_of(&self.place);
        let dimmed = self.dim(&paths);
        use reprisefs::bincap::{Plan, TooBigStep};
        // The walk that measures a folder for its bin's cap takes as long as the folder is big, so
        // it runs on a job with no deadline, the rows dimmed meanwhile.
        let look = move || -> JobDone {
            let bins = reprisefs::trash::Bins::system();
            if erase.len() == paths.len() && erase.iter().all(|e| *e) {
                let plan = paths.into_iter().map(|p| (p, Plan::Erase)).collect();
                return delete_planned(bins, plan, from);
            }
            let asker = reprisefs::dialogops::measure_in(bins.as_ref(), paths, &erase);
            match asker.step() {
                TooBigStep::Done(plan) => delete_planned(bins, plan, from),
                _ => Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| ex.too_big_step(asker, ctx)),
            }
        };
        let lit = dimmed.clone();
        let spawned = self.spawn_job(ctx, move || {
            let looked = look();
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| {
                ex.undim(&lit);
                Reply::redraw().and(looked(ex, ctx))
            })
        });
        if !spawned {
            self.undim(&dimmed);
        }
        Reply::redraw()
    }

    /// Dims the rows of `paths` as a Cut does, in a new listing too, until [`Explorer::undim`];
    /// those that were not dimmed yet.
    fn dim(&mut self, paths: &[PathBuf]) -> Vec<PathBuf> {
        let mut dimmed = Vec::new();
        for path in paths {
            let row = self.index_of(path).and_then(|i| self.sv.entries.get_mut(i));
            if let Some(e) = row.filter(|e| !e.cut) {
                e.cut = true;
                dimmed.push(path.clone());
            }
        }
        self.looked_through.extend(dimmed.iter().cloned());
        dimmed
    }

    fn undim(&mut self, dimmed: &[PathBuf]) {
        for path in dimmed {
            self.looked_through.remove(path);
            let row = self.index_of(path).and_then(|i| self.sv.entries.get_mut(i));
            if let Some(e) = row {
                e.cut = false;
            }
        }
    }

    pub(crate) fn too_big_step(
        &mut self,
        asker: reprisefs::bincap::TooBig,
        ctx: &mut Ctx,
    ) -> Reply {
        use reprisefs::bincap::TooBigStep;
        match asker.step() {
            TooBigStep::Ask(path) => {
                let listed = self.items.iter().find(|it| it.path == *path);
                let is_dir = listed.is_some_and(|it| it.is_dir && !it.is_link);
                let kind = ConfirmKind::of(1, is_dir);
                let text = reprisefs::bincap::too_big_text(&reprisefs::bincap::label(path));
                let icon = question_icon(ctx, is_dir);
                let mut c = self.delete_question(
                    kind,
                    "",
                    Vec::new(),
                    true,
                    BinLack::None,
                    icon,
                    None,
                    None,
                );
                c.text = text;
                c.too_big = Some(asker);
                self.raise(Dialog::Confirm(c))
            }
            TooBigStep::Done(plan) => {
                let from = self.title_of(&self.place);
                self.spawn_job(ctx, move || {
                    let bins = reprisefs::trash::Bins::system();
                    delete_planned(bins, plan, from)
                });
                Reply::none()
            }
            TooBigStep::Cancelled => Reply::none(),
        }
    }

    /// Yes on the Confirm box raised in the Recycle Bin: delete `items` for good on a job, each
    /// while it is the one asked about. The first failure stops the rest; what went has its Delete
    /// undo dropped.
    pub(crate) fn erase_from_bin(&mut self, items: Vec<AskedItem>, ctx: &mut Ctx) -> Reply {
        self.remove(crate::removing::PendingRemoval::from_bin(items), ctx);
        Reply::none()
    }

    pub fn new_item(&mut self, kind: New, ctx: &mut Ctx) -> Reply {
        if self.zip_view().is_some() {
            return self.new_in_zip(kind, ctx);
        }
        let Some(dir) = self.place.path() else {
            return Reply::none();
        };
        if self.place.read_only() {
            return Reply::none();
        }
        let existing: Vec<String> = (self.all_items().iter())
            .map(|it| it.name.clone())
            .collect();
        let (name, title) = match kind {
            New::Folder => (names::new_folder_name(&existing), tr!("new-folder-name")),
            New::TextDocument => (
                names::new_text_document_name(&existing),
                tr!("fileops-new-item-new-text-document"),
            ),
            New::CompressedFolder => (
                names::new_compressed_folder_name(&existing),
                tr!("fileops-new-item-new-compressed-folder"),
            ),
        };
        let path = dir.join(&name);
        // The listing can be stale, so no kind may land on an existing name: each fails with
        // `AlreadyExists`.
        let make = move |gate: &Gate| {
            if !gate.change(&dir) {
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            let file = || {
                std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
            };
            let made = match kind {
                New::Folder => std::fs::create_dir(&path),
                New::TextDocument => file().map(drop),
                New::CompressedFolder => file().and_then(|mut f| {
                    std::io::Write::write_all(&mut f, &reprisefs::zipwrite::EMPTY_ZIP)
                }),
            };
            made.map(|()| path)
                .map_err(|e| reprisefs::netshare::met(&dir, e))
        };
        self.act_undoably(
            ctx,
            Action::changes(title),
            move |gate| new_undoably(|| make(gate)),
            move |ex, made, ctx| ex.item_made(&name, made, true, ctx),
        )
    }

    /// New > a template: a copy of `template` in the folder shown ([`reprisefs::templates::make`]),
    /// then selected and renamed as a new folder is.
    pub fn new_from_template(&mut self, template: PathBuf, ctx: &mut Ctx) -> Reply {
        let Some(dir) = self.place.path() else {
            return Reply::none();
        };
        if self.place.read_only() {
            return Reply::none();
        }
        let name = file_label(&template);
        let make = move |gate: &Gate| {
            if !gate.change(&dir) {
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            reprisefs::templates::make(&template, &dir)
                .map_err(|e| reprisefs::netshare::met(&dir, e))
        };
        self.act_undoably(
            ctx,
            Action::changes(tr!("fileops-new-from-template-new")),
            move |gate| new_undoably(|| make(gate)),
            move |ex, made, ctx| ex.item_made(&name, made, true, ctx),
        )
    }

    /// A New's item landed at the path `made` holds: unless a rename box is open by then, it is
    /// selected and scrolled into view, with its rename begun when `rename`. A failure names `name`
    /// in an error box.
    pub(crate) fn item_made(
        &mut self,
        name: &str,
        made: std::io::Result<PathBuf>,
        rename: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        let path = match made {
            Ok(path) => path,
            Err(e) => {
                return self.message_box(
                    &tr!("fileops-item-made-error-creating-file-or-folder"),
                    tr!(
                        "fileops-item-made-cannot-create-name-e",
                        name = name,
                        e = reprisekit::ioerr::why(&e)
                    ),
                    ctx,
                );
            }
        };
        self.narrow.hold(path.clone());
        let reply = self.refresh(ctx);
        if self.index_of(&path).is_some() && !self.renaming() {
            self.select_shown(std::slice::from_ref(&path), ctx);
            self.focus = Focus::View;
            if rename {
                self.begin_rename(ctx);
            }
        }
        reply
    }

    pub fn create_shortcut(&mut self, ctx: &mut Ctx) -> Reply {
        let Some(dir) = self.place.path() else {
            return Reply::none();
        };
        let paths = self.selected_paths();
        if paths.is_empty() || self.place.read_only() {
            return Reply::none();
        }
        self.put_all(&paths, &dir, &|_| Some(DropOp::Shortcut), false, ctx)
    }

    /// Send To rows for the selection as (label, enabled, icon), cached so the menu's row
    /// index resolves to a destination; stand-ins noted in `waits` while an icon decodes.
    pub fn build_send_to(
        &mut self,
        waits: &mut IconWaits,
        ctx: &mut Ctx,
    ) -> Vec<(String, bool, Option<Canvas>)> {
        let rows = self.send_rows(ctx);
        self.send_menu_rows(rows, waits, ctx)
    }

    /// [`Explorer::build_send_to`] for the Folders tree's folder node, from the reads landed so
    /// far ([`Explorer::start_send_reads`]).
    pub(crate) fn build_node_send_to(
        &mut self,
        waits: &mut IconWaits,
        ctx: &mut Ctx,
    ) -> Vec<(String, bool, Option<Canvas>)> {
        let rows = self.send_rows_now(true);
        self.send_menu_rows(rows, waits, ctx)
    }

    fn send_menu_rows(
        &mut self,
        rows: Vec<SendToRow>,
        waits: &mut IconWaits,
        ctx: &mut Ctx,
    ) -> Vec<(String, bool, Option<Canvas>)> {
        self.send_to = rows;
        let px = menu_icon_px(&ctx.theme);
        (self.send_to.iter())
            .map(|r| {
                let names = ctx.icons.rank(r.icons);
                let icon = waits.first(&mut ctx.icons, &names, px);
                (r.label.clone(), r.enabled, icon)
            })
            .collect()
    }

    /// A read-only place sends nothing; the zip row runs [`Explorer::compress`].
    pub fn send_to(&mut self, i: usize, ctx: &mut Ctx) -> Reply {
        if self.place.read_only() {
            return Reply::none();
        }
        let Some(dest) = self.send_to.get(i).map(|r| r.dest.clone()) else {
            return Reply::none();
        };
        let paths = self.selected_paths();
        if paths.is_empty() {
            return Reply::none();
        }
        match dest {
            SendTo::Zip => self.compress(ctx),
            SendTo::Mail => self.mail(paths, ctx),
            dest => self.send_paths(dest, paths, ctx),
        }
    }

    /// Send To's desktop shortcut, folder or phone `dest` for `paths`; copies and shortcuts go
    /// through [`Explorer::put_all`]. The zip and mail rows send nothing here.
    pub(crate) fn send_paths(&mut self, dest: SendTo, paths: Vec<PathBuf>, ctx: &mut Ctx) -> Reply {
        let (dir, op) = match dest {
            SendTo::DesktopShortcut => match self.send.desktop() {
                Some(d) => (d.to_path_buf(), DropOp::Shortcut),
                None => return Reply::none(),
            },
            SendTo::Folder(d) => return self.send_to_folder(paths, d, ctx),
            SendTo::Phone(id) => {
                sendto::send_to_phone(id, &paths);
                return Reply::none();
            }
            SendTo::Zip | SendTo::Mail => return Reply::none(),
        };
        self.put_all(&paths, &dir, &|_| Some(op), false, ctx)
    }

    /// Mail Recipient: a new mail with `paths` attached, or a box saying why none can be written.
    /// A folder sends nothing, as its rows are greyed.
    pub fn mail(&mut self, paths: Vec<PathBuf>, ctx: &mut Ctx) -> Reply {
        if paths.is_empty() || self.picked().any(|(_, it)| it.is_folder()) {
            return Reply::none();
        }
        self.app_index.ready();
        let defaults = self.defaults(ctx);
        let handler = (self.defaults_landed && !self.app_index.is_scanning()).then(|| {
            (defaults.default_app(sendto::MAILTO, &self.app_index)).map(|i| &self.app_index[i])
        });
        let text = match sendto::mail(handler, &paths) {
            sendto::Mail::Spawn(argv) => {
                return Reply {
                    spawn: vec![argv],
                    ..Reply::none()
                };
            }
            sendto::Mail::NoXdgEmail => tr!("send-to-mail-no-xdg-email"),
            sendto::Mail::NoMailProgram => tr!("send-to-mail-no-program"),
            sendto::Mail::WebBrowser(name) => tr!("send-to-mail-web-browser", name = name),
        };
        self.message_box(&tr!("send-to-mail-recipient"), text, ctx)
    }

    /// The box for a desktop entry Reprise refuses to run; nothing runs.
    pub(crate) fn exec_refused(&mut self, refused: &apps::ExecRefused, ctx: &mut Ctx) -> Reply {
        self.message_box(&refused.name, refused.to_string(), ctx)
    }

    /// Open With rows for item `i`, stand-ins noted in `waits` while an icon decodes.
    pub fn build_open_with(
        &mut self,
        i: usize,
        waits: &mut IconWaits,
        ctx: &mut Ctx,
    ) -> Vec<(String, Option<Canvas>)> {
        self.app_index.ready();
        self.open_with_path = self.items.get(i).map(|it| it.path.clone());
        let mime = self.items.get(i).and_then(|it| {
            let name = || it.path.file_name().map(|n| n.to_string_lossy());
            // Only files get the submenu, so the name decides without a stat.
            (it.mime.clone())
                .or_else(|| self.globs.mime_of_name(&name()?))
                .or_else(|| reprisefs::apps::ending_type(&it.path))
        });
        self.open_with_apps = match mime {
            Some(m) => {
                let d = self.defaults(ctx);
                let default = d.default_app(&m, &self.app_index);
                let at = d.default_type(&m, &self.app_index);
                let removed = |id: &reprisefs::apps::DesktopId| d.removed(&at, id);
                reprisefs::apps::open_with_in(&self.app_index, &d.tree(), &m, default, &removed)
            }
            None => Vec::new(),
        };
        let apps = self.open_with_apps.clone();
        let px = menu_icon_px(&ctx.theme);
        let names = reprisefs::apps::shown_names(&self.app_index, &apps);
        (apps.iter().zip(names))
            .filter_map(|(&a, name)| Some((self.app_index.get(a)?.clone(), name)))
            .map(|(app, name)| (name, waits.first(&mut ctx.icons, &[app.listed_icon()], px)))
            .collect()
    }

    /// The mime-apps lists and type tree, read on a listing thread for [`Explorer::list_wait`]; past
    /// it (a home on a mount that stopped answering) the last read stands, and until that read
    /// answers no other starts. A read that answered late is taken by the next ask, and one that
    /// panicked lets the next ask read again.
    pub(crate) fn defaults(&mut self, ctx: &Ctx) -> std::sync::Arc<reprisefs::props::Defaults> {
        if let Some(out) = &self.defaults_read {
            match out.try_take() {
                Ok(d) => (self.defaults, self.defaults_landed) = (std::sync::Arc::new(d), true),
                Err(std::sync::mpsc::TryRecvError::Empty) => return self.defaults.clone(),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    log::warn!("explorer: the read of the mime-apps lists panicked");
                }
            }
            self.defaults_read = None;
            return self.defaults.clone();
        }
        let read = self.spawn_read(ctx, reprisefs::props::Defaults::read);
        match read.wait(self.list_wait()) {
            Some(d) => {
                (self.defaults, self.defaults_landed) = (std::sync::Arc::new(d), true);
                self.defaults_read = None;
            }
            None => self.defaults_read = Some(read),
        }
        self.defaults.clone()
    }

    /// The icon names of the Open With or Send To row that runs `cmd`, the first the theme carries
    /// worn; none for any other row.
    pub(crate) fn row_icons(&self, cmd: &crate::commands::Command) -> Vec<String> {
        use crate::commands::Command;
        match cmd {
            Command::OpenWith(i) => {
                let app = self
                    .open_with_apps
                    .get(*i)
                    .and_then(|&a| self.app_index.get(a));
                app.map(|a| a.listed_icon().to_string())
                    .into_iter()
                    .collect()
            }
            Command::SendTo(i) => (self.send_to.get(*i)).map_or(Vec::new(), |r| {
                r.icons.iter().map(|n| n.to_string()).collect()
            }),
            _ => Vec::new(),
        }
    }

    pub fn open_with(&mut self, i: usize, ctx: &mut Ctx) -> Reply {
        let Some(path) = self.open_with_path.clone() else {
            return Reply::none();
        };
        let Some(app) = self
            .open_with_apps
            .get(i)
            .and_then(|&a| self.app_index.get(a))
        else {
            return Reply::none();
        };
        if let Some(image) = reprisefs::appimage::of_entry(app) {
            return self.open_in_image(image, vec![path], run_question(), ctx);
        }
        match reprisefs::apps::open_argv(app, &repriseconf::current().terminal, &path) {
            Ok(argv) => {
                let (scope, dir, name) =
                    (Some(app.id.app_id()), app.path.clone(), app.name.clone());
                Reply {
                    redraw: true,
                    ..self.start_app(vec![argv], scope, dir, &name)
                }
            }
            Err(refused) => self.exec_refused(&refused, ctx),
        }
    }

    /// Opens the text of each shortcut selected in Notepad; none is launched.
    pub(crate) fn edit_shortcuts(&self) -> Reply {
        let picked = self.selected_local().unwrap_or_default();
        let shortcuts = picked.into_iter().filter(|it| it.shortcut.is_some());
        Reply {
            spawn: shortcuts
                .map(|it| reprisefs::program::notepad_argv(&it.path))
                .collect(),
            ..Reply::none()
        }
    }

    /// Edit: each selected file open in its editor ([`editor_of`]), the rest left out: a
    /// picture Paint saves in Paint, a text file in the text editor, the default program for
    /// plain text; with none set, the first text file's Open With chooser asks for one.
    pub(crate) fn edit_selected(&mut self, ctx: &mut Ctx) -> Reply {
        let Some(items) = self.selected_local() else {
            return Reply::none();
        };
        let (mut pictures, mut paths) = (Vec::new(), Vec::new());
        for it in items {
            match editor_of(it) {
                Some(Editor::Paint) => pictures.push(it.path.clone()),
                Some(Editor::Text) => paths.push(it.path.clone()),
                None => {}
            }
        }
        let in_paint = match pictures.is_empty() {
            true => Reply::none(),
            false => Reply {
                spawn: pictures
                    .iter()
                    .map(|p| reprisefs::program::paint_argv(p))
                    .collect(),
                spawn_app: Some(reprisefs::apps::AppId::from_static("reprise-paint")),
                ..Reply::none()
            },
        };
        let in_editor = match paths.is_empty() {
            true => Reply::none(),
            false => self.edit_texts(paths, ctx),
        };
        in_paint.and(in_editor)
    }

    /// The text files at `paths` in the text editor; with none set, the first one's Open With
    /// chooser asks for one.
    fn edit_texts(&mut self, paths: Vec<PathBuf>, ctx: &mut Ctx) -> Reply {
        self.app_index.ready();
        let defaults = self.defaults(ctx);
        let found = defaults.default_app("text/plain", &self.app_index);
        let Some(app) = found.map(|i| self.app_index[i].clone()) else {
            return self.choose_program_for(&paths[0], None, ctx);
        };
        if let Some(image) = reprisefs::appimage::of_entry(&app) {
            return self.open_in_image(image, paths, run_question(), ctx);
        }
        let terminal = repriseconf::current().terminal.clone();
        let mut argvs = Vec::new();
        for path in &paths {
            match reprisefs::apps::open_argv(&app, &terminal, path) {
                Ok(argv) => argvs.push(argv),
                Err(refused) => return self.exec_refused(&refused, ctx),
            }
        }
        let (scope, dir) = (Some(app.id.app_id()), app.path.clone());
        Reply {
            redraw: true,
            ..self.start_app(argvs, scope, dir, &app.name)
        }
    }

    /// Print on the selected files ([`Explorer::print_paths`]).
    pub(crate) fn print_selected(&mut self, ctx: &mut Ctx) -> Reply {
        let Some(items) = self.selected_local() else {
            return Reply::none();
        };
        let paths: Vec<PathBuf> = items.iter().map(|it| it.path.clone()).collect();
        let pictures =
            (items.iter()).all(|it| !it.is_dir && repriseapp::decode::is_image(&it.path));
        self.print_paths(paths, pictures, ctx)
    }

    /// Opens Print on `paths` when they are all `pictures` ([`Explorer::print_pictures`]). Other
    /// files go to the default printer; one warning box tells what did not print.
    pub(crate) fn print_paths(
        &mut self,
        paths: Vec<PathBuf>,
        pictures: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        if pictures {
            self.print_pictures(paths, ctx);
            return Reply::redraw();
        }
        self.spawn_job(ctx, move || {
            let printed = crate::print::print(&paths);
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| match printed {
                Ok(()) => Reply::none(),
                Err(failed) => {
                    let (title, text) = crate::print::failed_box(&failed);
                    ex.warning_over(None, &title, text, ctx)
                }
            })
        });
        Reply::none()
    }

    pub fn choose_program(&mut self, ctx: &mut Ctx) -> Reply {
        let Some(path) = self.open_with_path.clone() else {
            return Reply::none();
        };
        self.choose_program_for(&path, None, ctx)
    }

    /// The Open With chooser for `path`, once a listing thread has read its type. For `sheet`'s
    /// Change... a link's target is read in its place, and no chooser comes up once that sheet
    /// is gone.
    pub(crate) fn choose_program_for(
        &mut self,
        path: &Path,
        sheet: Option<SheetId>,
        ctx: &mut Ctx,
    ) -> Reply {
        let (path, globs) = (path.to_path_buf(), self.globs.clone());
        let work = move |_: &Gate| {
            let path = match sheet {
                Some(_) => std::fs::canonicalize(&path).unwrap_or(path),
                None => path,
            };
            let kept = reprisefs::apps::mime_of_in(&globs, &path)
                .or_else(|| reprisefs::apps::ending_type(&path));
            let seen = (kept.clone()).or_else(|| reprisefs::apps::mime_of_file(&globs, &path));
            (path, kept, seen)
        };
        let title = match sheet {
            Some(_) => tr!("fileops-choose-program-for-properties"),
            None => tr!("fileops-choose-program-for-open-with"),
        };
        let action = Action {
            sheet,
            ..Action::reads(title)
        };
        self.act(ctx, action, work, move |ex, (path, kept, seen), ctx| {
            if sheet.is_some_and(|s| !ex.sheet_up(s)) {
                return Reply::none();
            }
            ex.open_chooser(path, kept, seen, sheet, ctx)
        })
    }

    /// `kept` is the type a choice is kept under, told by the name alone, so a choice for one file
    /// never changes others it is unlike; `seen`, which the contents may tell, picks the programs.
    fn open_chooser(
        &mut self,
        path: PathBuf,
        kept: Option<String>,
        seen: Option<String>,
        sheet: Option<SheetId>,
        ctx: &mut Ctx,
    ) -> Reply {
        self.app_index.ready();
        let d = self.defaults(ctx);
        let apps = &self.app_index;
        let program_default = seen.as_deref().and_then(|m| d.default_app(m, apps));
        let at = seen.as_deref().map(|m| d.default_type(m, apps));
        let removed =
            |id: &reprisefs::apps::DesktopId| at.as_ref().is_some_and(|m| d.removed(m, id));
        let (recommended, others, default) = reprisefs::apps::chooser_groups_in(
            apps,
            &d.tree(),
            seen.as_deref(),
            program_default,
            &removed,
        );
        let stand_in = reprisefs::apps::StandIn::new(apps, program_default, default);
        let listed: Vec<usize> = recommended.iter().chain(&others).copied().collect();
        let names: std::collections::HashMap<usize, String> = (listed.iter().copied())
            .zip(reprisefs::apps::shown_names(apps, &listed))
            .collect();
        let program = |i: usize| Program {
            id: apps[i].id.to_string(),
            name: names[&i].clone(),
            icon: apps[i].icon.clone(),
            tell: apps[i].id.stem().into(),
        };
        let mut ow = OpenWith::new(
            &file_label(&path),
            recommended.into_iter().map(program).collect(),
            others.into_iter().map(program).collect(),
        );
        if let Some(d) = default {
            ow.select_id(apps[d].id.as_str());
        }
        if sheet.is_some() {
            ow.always = Check {
                on: true,
                enabled: false,
            };
        } else if kept.is_none() {
            ow.target = Target::Untyped;
            ow.always.enabled = false;
        }
        let mut cp = ChooseProgram {
            path,
            mime: kept,
            ow,
            sheet,
            stand_in,
            icon: None,
            row_icons: Vec::new(),
            waits: IconWaits::default(),
            input: ChooserInput::opened(self.keyed),
            browse: None,
        };
        cp.wear_icons(&mut ctx.icons, self.forms.controls().text);
        self.raise(Dialog::ChooseProgram(Box::new(cp)))
    }

    pub(crate) fn choose_program_ok(
        &mut self,
        c: ChooseProgram,
        id: String,
        always: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        let kept = (c.stand_in.as_ref())
            .and_then(|s| s.picked(&id))
            .and_then(|default| self.app_index.iter().find(|a| a.id == *default));
        let keeps_default = kept.is_some();
        let found = kept.or_else(|| self.app_index.iter().find(|a| a.id == id));
        let Some(app) = found
            .cloned()
            .or_else(|| self.browsed_entry(&id, &c, always))
        else {
            if c.sheet.is_some() || !Path::new(&id).is_absolute() {
                return Reply::redraw_all();
            }
            if reprisefs::appimage::is_image(Path::new(&id)) {
                let opened = self.open_in_image(id.into(), vec![c.path], run_question(), ctx);
                return Reply {
                    redraw_all: true,
                    ..opened
                };
            }
            return Reply {
                redraw_all: true,
                spawn: vec![vec![id.into(), c.path.into_os_string()]],
                ..Default::default()
            };
        };
        if always
            && !keeps_default
            && let Some(mime) = c.mime.clone()
        {
            let id = app.id.clone();
            let (shown, name) = (id.to_string(), app.name.clone());
            let next = (c.sheet.is_none()).then(|| {
                Next::Open(Box::new(FileIn {
                    app: app.clone(),
                    file: c.path.clone(),
                }))
            });
            let written =
                DEFAULT_WRITES.send(move || reprisefs::props::set_default_app(&mime, &id));
            // A close waits for this job, so for the write, CLOSE_WAIT at most.
            let told = self.spawn_job(ctx, move || {
                let why = match written.wait(repriseapp::CLOSE_WAIT) {
                    Some(Ok(())) => {
                        return Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| {
                            next.map_or(Reply::none(), |n| ex.start_next(n, ctx))
                        });
                    }
                    Some(Err(e)) => e.to_string(),
                    None => std::io::Error::from(std::io::ErrorKind::TimedOut).to_string(),
                };
                log::warn!("explorer: cannot make {shown} the default: {why}");
                Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| {
                    let text = tr!("fileops-default-not-kept", program = name, why = why);
                    ex.warning_before(
                        next,
                        &tr!("fileops-choose-program-for-open-with"),
                        text,
                        ctx,
                    )
                })
            });
            // The program's window would cover the box about a choice that was not kept.
            if told && c.sheet.is_none() {
                return Reply::redraw_all();
            }
        }
        if let Some(sheet) = c.sheet {
            self.props_set_opens_with(sheet, app.name.clone(), app.icon.clone(), ctx);
            return Reply::redraw_all();
        }
        self.open_file_in(FileIn { app, file: c.path }, ctx)
    }

    pub(crate) fn start_next(&mut self, next: Next, ctx: &mut Ctx) -> Reply {
        match next {
            Next::Open(file) => self.open_file_in(*file, ctx),
            Next::Play {
                mime,
                paths,
                enqueue,
            } => self.play_read(&mime, &paths, enqueue, ctx),
        }
    }

    /// Opens a file in the program picked for it.
    fn open_file_in(&mut self, FileIn { app, file }: FileIn, ctx: &mut Ctx) -> Reply {
        if let Some(image) = reprisefs::appimage::of_entry(&app) {
            let opened = self.open_in_image(image, vec![file], run_question(), ctx);
            return Reply {
                redraw_all: true,
                ..opened
            };
        }
        match reprisefs::apps::open_argv(&app, &repriseconf::current().terminal, &file) {
            Ok(argv) => Reply {
                redraw_all: true,
                ..self.start_app(vec![argv], Some(app.id.app_id()), app.path, &app.name)
            },
            Err(refused) => self.exec_refused(&refused, ctx),
        }
    }

    fn browsed_entry(
        &mut self,
        id: &str,
        c: &ChooseProgram,
        always: bool,
    ) -> Option<reprisefs::apps::AppEntry> {
        let mime = c.mime.as_deref().filter(|_| always || c.sheet.is_some())?;
        if !Path::new(id).is_absolute() {
            return None;
        }
        let entry = reprisefs::apps::program_entry(Path::new(id), Some(mime))
            .map_err(|e| log::warn!("explorer: no desktop entry for {id}: {e}"))
            .ok()?;
        match self.app_index.iter_mut().find(|a| a.id == entry.id) {
            Some(a) => *a = entry.clone(),
            None => self.app_index.push(entry.clone()),
        }
        Some(entry)
    }

    /// Edit > Undo, the background menu's Undo and Ctrl+Z: Undo of the entry the Undo rows name,
    /// or a box saying that another undo or a Rotate in another window still runs. While this window
    /// rotates, it waits for that and takes it back. While this window's own edits of the history are
    /// on their way, of the entry they leave on top once they land.
    pub fn undo_last(&mut self, ctx: &mut Ctx) -> Reply {
        self.reverse_last(false, ctx)
    }

    /// Edit > Redo, Organize's and the background menu's Redo and Ctrl+Y: [`Explorer::undo_last`]
    /// off the Redo list. It runs as an undo does ([`Explorer::undo_with`]).
    pub fn redo_last(&mut self, ctx: &mut Ctx) -> Reply {
        self.reverse_last(true, ctx)
    }

    /// [`Explorer::undo_last`], or [`Explorer::redo_last`] when `redo`.
    pub(crate) fn reverse_last(&mut self, redo: bool, ctx: &mut Ctx) -> Reply {
        if self.rotating() {
            self.after_rotate = Some(redo);
            return Reply::none();
        }
        if let Some(text) = self.undo_held.and_then(Hold::why) {
            return self.message_box(&tr!("fileops-undo-last-error"), text, ctx);
        }
        let entry = match redo {
            true => self.redo_entry,
            false => self.undo_entry,
        };
        match entry {
            Some(entry) => self.start_reverse(entry, redo, ctx),
            None if self.undo_edits_pending > 0 => {
                self.edit_undos(ctx, move |undos| {
                    let ((undo, redone), held) = (undos.heads(), undos.held());
                    let head = if redo { redone } else { undo };
                    Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| {
                        ex.sync_undo();
                        match (head, held.map(Hold::why)) {
                            (Some((entry, _)), None) => ex.start_reverse(entry, redo, ctx),
                            (Some(_), Some(Some(text))) => {
                                ex.message_box(&tr!("fileops-undo-last-error"), text, ctx)
                            }
                            _ => Reply::redraw(),
                        }
                    })
                });
                Reply::none()
            }
            None => Reply::none(),
        }
    }

    /// [`Explorer::reverse_entry`] of `entry` with nothing erased. An Undo that takes back copies
    /// still on disk first asks what Delete of those copies asks, and runs on Yes.
    pub(crate) fn start_reverse(
        &mut self,
        entry: reprisefs::undo::EntryId,
        redo: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        if redo {
            return self.reverse_entry(entry, false, true, ctx);
        }
        self.edit_undos(ctx, move |undos| {
            let copies: Vec<PathBuf> = undos
                .top(|id, u| match id == entry {
                    true => u
                        .landed_copies()
                        .into_iter()
                        .filter(|p| p.symlink_metadata().is_ok())
                        .map(Path::to_path_buf)
                        .collect(),
                    false => Vec::new(),
                })
                .unwrap_or_default();
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| {
                ex.sync_undo();
                match copies.is_empty() {
                    true => ex.reverse_entry(entry, false, false, ctx),
                    false => ex.ask_delete_paths(copies, false, Some(entry), ctx),
                }
            })
        });
        Reply::redraw()
    }

    /// Undo of `entry`, only while it is the top one of the session's history and no undo in any
    /// window runs. With `erase` what the Recycle Bin refuses is removed for good; without it such
    /// an item stops the undo and asks first. The entry leaves the history and its steps run on a
    /// removal job with the progress dialog ([`crate::removing::PendingRemoval::undo`]); the
    /// Recycle Bins are found on that thread first, as for a delete.
    pub(crate) fn undo_with(
        &mut self,
        entry: reprisefs::undo::EntryId,
        erase: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        self.reverse_entry(entry, erase, false, ctx)
    }

    /// [`Explorer::undo_with`], off the Redo list when `redo`.
    fn reverse_entry(
        &mut self,
        entry: reprisefs::undo::EntryId,
        erase: bool,
        redo: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        self.edit_undos(ctx, move |undos| {
            let taken = match redo {
                true => undos.take_redo(entry),
                false => undos.take_entry(entry),
            };
            let held = match taken {
                Some(_) => None,
                None => undos.held().and_then(Hold::why),
            };
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| {
                ex.sync_undo();
                if let Some(undo) = taken {
                    ex.spawn_job(ctx, move || {
                        let bins = reprisefs::trash::Bins::system();
                        Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| {
                            let shares = &ex.shares.shares;
                            let pending =
                                crate::removing::PendingRemoval::undo(undo, erase, bins, shares);
                            ex.remove(pending, ctx);
                            Reply::redraw()
                        })
                    });
                }
                match held {
                    Some(why) => ex.message_box(&tr!("fileops-undo-last-error"), why, ctx),
                    None => Reply::redraw(),
                }
            })
        });
        Reply::redraw()
    }

    /// The box after an undo, or a Redo when `redoing`, that `e` stopped: the question whether
    /// to erase what a Recycle Bin refused, about the entry `left` of so many items that went
    /// back on the stack, else the error.
    pub(crate) fn undo_failed(
        &mut self,
        e: &std::io::Error,
        left: Option<(reprisefs::undo::EntryId, usize)>,
        redoing: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        let (Some(no_bin), Some((entry, items))) = (reprisefs::undo::NoBin::of(e), left) else {
            let (title, text) = undo_failure(e, redoing);
            return self.message_box(&title, text, ctx);
        };
        let many = items > 1;
        let is_dir = no_bin.path.is_dir() && !no_bin.path.is_symlink();
        let text = no_bin.question(many);
        let kind = ConfirmKind::of(items, is_dir);
        let icon = question_icon(ctx, is_dir);
        let mut c =
            self.delete_question(kind, "", Vec::new(), true, BinLack::None, icon, None, None);
        c.text = text;
        c.undo = Some((entry, true));
        self.raise(Dialog::Confirm(c))
    }

    /// The Undo and Redo rows from the history's head, greyed while an undo or a Rotate runs, a
    /// clear waits to land or an edit of this window's has yet to land. An open menu keeps the entry
    /// its row names.
    pub(crate) fn sync_undo(&mut self) {
        if self.bar.open.is_some() || self.popup.is_some() {
            return;
        }
        if self.undo_edits_pending > 0 || self.rotating() {
            (self.undo, self.undo_entry, self.undo_held) = (None, None, None);
            (self.redo, self.redo_entry) = (None, None);
            return;
        }
        let (head, redo) = self.undos.heads();
        let held = head.or(redo).and_then(|_| self.undos.held_by_job());
        self.undo_held = held;
        let (head, redo) = (
            head.filter(|_| held.is_none()),
            redo.filter(|_| held.is_none()),
        );
        self.undo_entry = head.map(|(id, _)| id);
        self.undo = head.map(|(_, label)| label);
        self.redo_entry = redo.map(|(id, _)| id);
        self.redo = redo.map(|(_, label)| label);
    }

    pub(crate) fn bin_item(&self, i: usize) -> Option<BinItem> {
        self.items.get(i).map(|it| BinItem {
            path: it.path.clone(),
            record: it.trashed.as_deref().cloned(),
        })
    }

    pub(crate) fn selected_bin_items(&self) -> Vec<BinItem> {
        self.sv
            .selection
            .set
            .iter()
            .filter_map(|&i| self.bin_item(i))
            .collect()
    }

    /// The paths a file operation on the selection acts on: [`Explorer::picked`]'s.
    pub fn selected_paths(&self) -> Vec<PathBuf> {
        (self.picked().filter(|(_, it)| crate::place::on_disk(it)))
            .map(|(_, it)| it.path.clone())
            .collect()
    }

    /// Every selected entry's path, a Desktop row's included, for selecting them again.
    pub(crate) fn selection_paths(&self) -> Vec<PathBuf> {
        (self.sv.selection.set.iter())
            .filter_map(|&i| self.items.get(i).map(|it| it.path.clone()))
            .collect()
    }

    /// The selected files and folders with their indices: the selection without the Desktop's
    /// rows for the shell places, which are not files to cut, delete or rename. A compressed
    /// folder's entries are not on disk, so none of them is picked.
    pub(crate) fn picked(&self) -> impl Iterator<Item = (usize, &reprisefs::listing::Item)> {
        let on_disk = !matches!(self.place, Place::Archive(..));
        (self.sv.selection.set.iter())
            .filter(move |_| on_disk)
            .filter_map(|&i| Some((i, self.items.get(i)?)))
            .filter(|(_, it)| Place::of_row(&it.path).is_none())
    }

    /// The shell place entry `i` stands for, when it is one of the Desktop's rows.
    pub(crate) fn shell_row(&self, i: usize) -> Option<Place> {
        Place::of_row(&self.items.get(i)?.path)
    }

    /// The icon of a file or folder already known to be one or the other; it reads nothing on disk.
    pub(crate) fn icon_name_as(&self, path: &Path, is_dir: bool, ctx: &mut Ctx) -> String {
        if is_dir {
            return "folder".to_string();
        }
        let has = |n: &str| ctx.icons.has_unread(n);
        reprisefs::icons::pick_icon(self.mime_of_name(path).as_deref(), &has)
    }

    /// [`Explorer::icon_name_as`] for a file that runs when opened.
    fn program_icon_name(&self, path: &Path, ctx: &mut Ctx) -> String {
        let has = |n: &str| ctx.icons.has_unread(n);
        reprisefs::icons::pick_program_icon(self.mime_of_name(path).as_deref(), &has)
    }

    fn mime_of_name(&self, path: &Path) -> Option<String> {
        let name = path.file_name()?;
        self.globs.mime_of_name(&name.to_string_lossy())
    }
}

/// A batch whose check ([`Explorer::check_put`]) is still out: where it goes and the title of the
/// box that says it gave up.
pub(crate) struct Clashing {
    dir: PathBuf,
    /// None from a look given up.
    job: repriseapp::listjob::Job<Option<JobDone>>,
    look: Look,
    title: String,
}

/// A replace prompt whose sides are still being read, and when the read gives up.
pub(crate) type ReadingSides = (
    Asking,
    repriseapp::listjob::Job<Option<AskedFiles>>,
    Deadline,
);

/// The files a question may be about ([`Asker::asked`]), read off the loop: by item its two sides,
/// and what comparing them found ([`Asker::compared`]).
pub(crate) struct AskedFiles {
    alike: std::collections::BTreeMap<usize, bool>,
    sides: Vec<(usize, [ReadSide; 2])>,
}

/// A replace prompt waiting on its sides: the batch and its asker.
pub(crate) struct Asking {
    pending: Pending,
    asker: Asker,
    /// What has the focus once the prompt is up, in place of Yes.
    pub(crate) focus: Option<&'static str>,
}

impl Asking {
    /// The paste or restore the prompt asks for and its asker.
    pub(crate) fn into_paste(self) -> (Pending, Asker) {
        (self.pending, self.asker)
    }
}

/// One file of the replace prompt, read off the loop: its size and date lines and whether it is a folder.
pub(crate) struct ReadSide {
    pub path: PathBuf,
    pub size: String,
    modified: String,
    pub is_dir: bool,
    /// A file in a compressed folder: its path there and its size as the archive lists it.
    pub held: Option<(PathBuf, u64)>,
}

impl ReadSide {
    fn of(path: PathBuf, is_12h: bool) -> ReadSide {
        let (size, modified) = replace::facts(&path, is_12h);
        ReadSide {
            is_dir: path.is_dir(),
            path,
            size,
            modified,
            held: None,
        }
    }
}

#[cfg(test)]
#[path = "fileops_tests.rs"]
pub(crate) mod tests;

/// The title and text of the box an Undo, or a Redo when `redoing`, that `e` stopped shows.
pub(crate) fn undo_failure(e: &std::io::Error, redoing: bool) -> (String, String) {
    let e = reprisefs::ops::on_a_line(&reprisekit::ioerr::why(e));
    let e = e.trim_end_matches('.');
    match redoing {
        true => (tr!("redo-failed-title"), tr!("redo-failed", e = e)),
        false => (tr!("undo-failed-title"), tr!("undo-failed", e = e)),
    }
}

/// What the box about the folder `asker` asks about says of the files inside. A put `into_zip` asks
/// about none of them: the zip's go, unless Skip stands for all files
/// ([`Explorer::start_zip_add`]).
fn inside_of(asker: &Asker, into_zip: bool) -> replacebox::Inside {
    use replacebox::Inside;
    match (asker.files_answer(), asker.skips_same()) {
        (Some(Answer::No), _) => Inside::Answered,
        _ if into_zip => Inside::Replaced,
        (Some(_), true) if asker.asks_for_good() => Inside::AnsweredUnlessSameOrGone,
        (Some(_), true) => Inside::AnsweredUnlessSame,
        (Some(_), false) if asker.asks_for_good() => Inside::AnsweredUnlessGone,
        (Some(_), false) => Inside::Answered,
        (None, true) => Inside::AskedUnlessSame,
        (None, false) => Inside::Asked,
    }
}

/// The 32 px picture a delete question about one file or folder shows.
fn question_icon(ctx: &mut Ctx, is_dir: bool) -> IconSlot {
    let names: &[&str] = if is_dir {
        &["folder"]
    } else {
        &["text-x-generic"]
    };
    IconSlot::chrome(&mut ctx.icons, names, 32)
}

/// Edit's program for `it` ([`reprisefs::props::editor`]); none for a folder, shortcut or
/// program.
pub(crate) fn editor_of(it: &reprisefs::listing::Item) -> Option<Editor> {
    if it.is_dir || it.shortcut.is_some() || it.program.is_some() {
        return None;
    }
    reprisefs::props::editor(&it.path, it.mime.as_deref())
}

/// The caption of a box over Play, or Add to Playlist with `enqueue`.
fn play_title(enqueue: bool) -> String {
    match enqueue {
        true => tr!("play-enqueue-title"),
        false => tr!("play-no-player-title"),
    }
}

/// A listed file `plays` takes, a playlist left out.
fn is_playable(it: &reprisefs::listing::Item, plays: Plays) -> bool {
    !it.is_dir && (it.mime.as_deref()).is_some_and(|m| plays.takes(m))
}

/// What a folder plays, the folder, and its subfolders as listed, by path with their modified
/// times.
type PlayableWalk = (Plays, PathBuf, Vec<(PathBuf, Option<i64>)>);

/// What Play all plays in a Music or Videos folder whose songs or videos are all in its
/// subfolders.
#[derive(Default)]
pub(crate) struct PlayableBelow {
    /// What the last walk was started for.
    walked: Option<PlayableWalk>,
    /// Bumped as each walk starts: an older walk stops at its next folder and its files are
    /// dropped.
    generation: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// The last walk's first file type and files, once it landed with any.
    found: Option<(String, Vec<PathBuf>)>,
    /// Set by a refresh the user asked for: the next listing walks again, since a file added or
    /// removed two folders down leaves the subfolders' modified times alone.
    rewalk: bool,
}

impl PlayableBelow {
    /// The next [`Explorer::read_playable_below`] walks again whatever the subfolders.
    pub(crate) fn rewalk(&mut self) {
        self.rewalk = true;
    }
}

/// How many files Play all takes from below a folder.
pub(crate) const PLAYED_BELOW: usize = 1000;
/// How many entries below a folder Play all reads finding them.
pub(crate) const ENTRIES_BELOW: usize = 20_000;

/// What [`playable_below`] found.
#[derive(Debug)]
pub(crate) struct Below {
    /// The first file's type and the files, None without one.
    pub files: Option<(String, Vec<PathBuf>)>,
    /// The folder holds more songs or videos than were taken, or entries that were not read.
    pub more: bool,
    /// The first folder that could not be read.
    pub unread: Option<(PathBuf, std::io::Error)>,
}

/// The files `plays` takes in `dir` and its subfolders, by path with each name in natural order, as
/// `globs` types their names: the first [`PLAYED_BELOW`] of the first [`ENTRIES_BELOW`] entries.
/// Hidden entries and links to folders are left out. The walk ends early once `stop` says so.
pub(crate) fn playable_below(
    plays: Plays,
    dir: &Path,
    globs: &reprisefs::apps::MimeDb,
    stop: &dyn Fn() -> bool,
) -> Below {
    struct Walk<'a> {
        plays: Plays,
        globs: &'a reprisefs::apps::MimeDb,
        stop: &'a dyn Fn() -> bool,
        read: usize,
        found: Vec<(PathBuf, String)>,
        /// One more file than are taken was found.
        full: bool,
        /// Entries were left unread.
        cut: bool,
        unread: Option<(PathBuf, std::io::Error)>,
    }
    fn walk(w: &mut Walk, dir: &Path) {
        if (w.stop)() {
            return;
        }
        if w.read >= ENTRIES_BELOW {
            w.cut = true;
            return;
        }
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) => {
                w.unread.get_or_insert_with(|| (dir.to_path_buf(), e));
                return;
            }
        };
        let mut entries: Vec<_> = (entries.flatten())
            .filter(|e| !e.file_name().as_encoded_bytes().starts_with(b"."))
            .map(|e| {
                (
                    reprisekit::names::natural_key(&e.file_name().to_string_lossy()),
                    e,
                )
            })
            .collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        let room = ENTRIES_BELOW.saturating_sub(w.read);
        w.cut |= entries.len() > room;
        entries.truncate(room);
        w.read += entries.len();
        for (_, e) in entries {
            if w.full {
                return;
            }
            let Ok(kind) = e.file_type() else {
                continue;
            };
            if kind.is_dir() {
                walk(w, &e.path());
                continue;
            }
            let mime = w.globs.mime_of_name(&e.file_name().to_string_lossy());
            if let Some(mime) = mime.filter(|m| w.plays.takes(m)) {
                w.full = w.found.len() >= PLAYED_BELOW;
                if !w.full {
                    w.found.push((e.path(), mime));
                }
            }
        }
    }
    let mut w = Walk {
        plays,
        globs,
        stop,
        read: 0,
        found: Vec::new(),
        full: false,
        cut: false,
        unread: None,
    };
    walk(&mut w, dir);
    let mime = w.found.first().map(|(_, mime)| mime.clone());
    Below {
        files: mime.map(|mime| (mime, w.found.into_iter().map(|(path, _)| path).collect())),
        more: w.full || w.cut,
        unread: w.unread,
    }
}

/// `files` as they come: the first one's type and their paths. None without one.
fn playlist<'a>(
    mut files: impl Iterator<Item = &'a reprisefs::listing::Item>,
) -> Option<(String, Vec<PathBuf>)> {
    let first = files.next()?;
    let mime = first.mime.clone()?;
    let paths = std::iter::once(first)
        .chain(files)
        .map(|it| it.path.clone());
    Some((mime, paths.collect()))
}

/// The command lines Play starts `app` (planned as `plan`) with on `paths`, songs in playing order.
/// One that opens many files gets them all ([`plays_last_handed`] last first), one that opens one
/// file at a time gets them as one list written by `list` when it takes playlists, else the first
/// song, and one whose command takes no file starts bare, as Open starts it. An AppImage's entry is
/// refused as [`reprisefs::apps::open_argv`] refuses it.
pub(crate) fn play_argvs(
    app: &reprisefs::apps::AppEntry,
    plan: &reprisefs::apps::LaunchPlan,
    paths: &[PathBuf],
    list: impl FnOnce() -> std::io::Result<PathBuf>,
) -> Result<Vec<Vec<std::ffi::OsString>>, reprisefs::apps::ExecRefused> {
    reprisefs::apps::refuse_asking(app)?;
    let mut argvs = match plan.open_argvs(paths) {
        argvs if argvs.is_empty() => return Ok(vec![plan.argv()]),
        argvs => argvs,
    };
    if argvs.len() == 1 && plays_last_handed(app) {
        let last_first: Vec<PathBuf> = paths.iter().rev().cloned().collect();
        return Ok(plan.open_argvs(&last_first));
    }
    let takes_lists = (app.mime_types.iter()).any(|m| PLAYLIST_TYPES.contains(&m.as_str()));
    if argvs.len() > 1 && !takes_lists {
        log::info!(
            "explorer: {} opens one file and no playlist: playing the first song",
            app.name
        );
        argvs.truncate(1);
    }
    if argvs.len() > 1 {
        match list() {
            Ok(list) => argvs = vec![plan.open_argv(&list)],
            Err(e) => {
                log::warn!("explorer: no playlist to play, playing the first song: {e}");
                argvs.truncate(1);
            }
        }
    }
    Ok(argvs)
}

/// How a program asks before it runs, as `confirm_scripts` says.
fn run_question() -> reprisefs::program::Confirm {
    reprisefs::program::Confirm::on_open(repriseconf::current().confirm_scripts)
}

/// Rhythmbox, by its desktop id or its program: handed many files it plays the last, so it gets
/// them last first and starts at the first. After that song it plays on in its own library order,
/// not the folder's. Handed a playlist it saves it and plays nothing.
fn plays_last_handed(app: &reprisefs::apps::AppEntry) -> bool {
    let program = reprisefs::recent::program_of(&reprisefs::apps::exec_argv(&app.exec_line));
    app.id.stem() == "org.gnome.Rhythmbox3" || program.as_deref() == Some("rhythmbox")
}

/// The types a program declares to take [`write_playlist`]'s list.
const PLAYLIST_TYPES: &[&str] = &["audio/x-mpegurl", "audio/mpegurl"];

/// How many of Play all's playlists stay in the runtime dir, the newest: a player started a moment
/// ago may not have opened its list yet.
const PLAYLISTS_KEPT: usize = 4;

/// The playlist Play all hands a program that opens one file at a time and takes playlists: an
/// M3U list of `paths` in `dir` (`$XDG_RUNTIME_DIR`), under a name of its own, so a second Play
/// all cannot change the list a first player has yet to open; older lists are pruned
/// ([`prune_playlists`]). A path that is not UTF-8 or holds a line break is left out, as it cannot
/// be one line of the list; with none left, nothing is written.
pub(crate) fn write_playlist(dir: &Path, paths: &[PathBuf]) -> std::io::Result<PathBuf> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    static WRITES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let lines: Vec<&str> = (paths.iter().filter_map(|p| p.to_str()))
        .filter(|p| !p.contains(['\n', '\r']))
        .collect();
    if lines.is_empty() {
        return Err(std::io::Error::other("no path fits on a playlist line"));
    }
    let text = format!("#EXTM3U\n{}\n", lines.join("\n"));
    let n = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let now = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH))
        .unwrap_or_default()
        .as_nanos();
    let list = dir.join(format!(
        "reprise-play-all-{now}-{}-{n}.m3u8",
        std::process::id()
    ));
    let mut file = (std::fs::File::options()
        .write(true)
        .create_new(true)
        .mode(0o600))
    .open(&list)?;
    if let Err(e) = file.write_all(text.as_bytes()) {
        let _ = std::fs::remove_file(&list);
        return Err(e);
    }
    prune_playlists(dir, &list);
    Ok(list)
}

/// Removes all but the [`PLAYLISTS_KEPT`] newest of [`write_playlist`]'s lists in `dir`, by their
/// names, which lead with the time they were written, and the single list of an older build.
/// `new`, the list just written, always stays: a clock stepped back sorts it among the oldest.
fn prune_playlists(dir: &Path, new: &Path) {
    let _ = std::fs::remove_file(dir.join("reprise-play-all.m3u8"));
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut lists: Vec<PathBuf> = (entries.flatten())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.starts_with("reprise-play-all-") && name.ends_with(".m3u8")
        })
        .map(|e| e.path())
        .filter(|p| p != new)
        .collect();
    lists.sort_unstable_by(|a, b| b.cmp(a));
    for old in lists.into_iter().skip(PLAYLISTS_KEPT - 1) {
        let _ = std::fs::remove_file(old);
    }
}
