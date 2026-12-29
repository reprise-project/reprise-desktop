//! Extract Here, Extract to and Extract All... on an archive's menu, Compress to on any items,
//! Copy, Copy To Folder... or Extract in a compressed folder, and writes into a zip: an
//! [`ArchiveJob`] with its progress dialog. An archive that fails asks Skip, Skip All, Retry or
//! Cancel; a zip or a copy that fails shows an error box.
//! A copy comes out into a private scratch folder, then goes onto the clipboard or through the
//! put a paste makes, so it lands as any copied file does.

use crate::copydlg::Progress;
use crate::place::Place;
use crate::{AfterRead, Explorer, Since};
use repriseapp::{CopyLater, Ctx, Reply};
use reprisefs::archive::{self, Scratch, Store};
use reprisefs::compress::{self, Compress};
use reprisefs::extract::{self, Archive, ArchiveEvent, ArchiveJob, ForUndo, Taken};
use reprisefs::listing::Item;
use reprisefs::ops::{DropOp, LeftOut, Reason, Target, Told};
use reprisefs::progress::Asked;
use reprisefs::replace::{Asker, Verdict};
use reprisekit::controls::copyprogress::{InZip, Kind};
use reprisekit::controls::msgbox::Message;
use reprisekit::tr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The extraction or compression running, with its dialog.
pub(crate) struct Extracting {
    pub job: ArchiveJob,
    pub progress: Progress,
    /// What each archive put out so far, or the zip.
    landed: Vec<Vec<PathBuf>>,
    /// The first archive that came out, an index into `sources`.
    first: Option<usize>,
    /// The undo entries of the folders made so far, recorded as one when the job ends; None
    /// once a merged archive ended Undo's reach.
    undos: Option<Vec<reprisefs::undo::Undoable>>,
    /// Extract All: the place shown when it started, which goes to the first folder that came
    /// out unless the window has moved on.
    show: Option<Place>,
    /// A compressed folder's copy: where its entries go once out, and the scratch folder they
    /// come out into.
    then: Option<Then>,
    pub scratch: Option<Scratch>,
    /// The box about the links that copy leaves out, for its end.
    links_left: Option<(String, String)>,
    /// Extract's archives, in the job's order: what an [`ArchiveEvent::Locked`] names.
    sources: Vec<PathBuf>,
    /// The title of a password job's, or a Delete's or Rename's in a zip, error box.
    title: Option<String>,
    /// How many items a change in a zip was asked for: the job counts every entry of the new zip.
    asked: Option<usize>,
    /// A Delete in a zip: its zip and entries, asked again to delete for good once one Undo was to
    /// take back ends having deleted nothing ([`ArchiveEvent::Unkept`]).
    deleting: Option<(PathBuf, Vec<PathBuf>)>,
    unkept: Option<reprisefs::zipwrite::NoUndo>,
    /// Why each archive Skip All passed over failed, and what Extract Here left out, told at the end.
    pub(crate) skipped: Told,
    /// Files put into a zip: [`Batch::AddToZip`]'s `taken`.
    taken: LeftOut,
    /// A Rename in a zip: the zip, its entry and that entry's new path, selected once the job lands
    /// and its folder is listed again.
    renaming: Option<(PathBuf, PathBuf, PathBuf)>,
    /// The folder of the zip that New makes an item in, which is named there.
    making: Option<Place>,
    since: Since,
}

/// The copies a compressed folder's Copy put on the clipboard. Replacing them lets go of them;
/// dropping them with the window hands them over ([`Scratch::hand_over`]).
#[derive(Default)]
pub(crate) struct ClipCopies(pub Option<Scratch>);

impl Drop for ClipCopies {
    fn drop(&mut self) {
        if let Some(clip) = self.0.take() {
            clip.hand_over();
        }
    }
}

/// Entries picked in a compressed folder: the archive, and the entries' paths in it.
pub(crate) struct Picks {
    pub archive: PathBuf,
    pub picked: Vec<PathBuf>,
    /// How many links below them stay out.
    pub links: usize,
}

/// Where the entries a compressed folder's Copy or Copy To Folder... copied out go.
#[derive(Clone, Debug)]
pub(crate) enum Then {
    Clipboard(CopyLater),
    Into(Target),
}

/// One run of the job: archives to extract, or items to zip.
pub(crate) enum Batch {
    Extract(Vec<(Archive, Target)>),
    Compress(Compress),
    /// Picked entries into the folder of `scratch`.
    CopyOut {
        picks: Picks,
        scratch: Scratch,
        then: Then,
    },
    /// Files dropped or pasted into a zip, `shown` its listing as the replace prompt read it.
    AddToZip {
        zip: PathBuf,
        adds: Vec<reprisefs::zipwrite::Adding>,
        shown: std::sync::Arc<Vec<archive::Entry>>,
        /// What stayed out of the batch, told once the rest is in.
        taken: LeftOut,
        /// [`crate::intozip::IntoZip::stage`].
        stage: Option<Scratch>,
    },
    /// New in the folder `under` of a zip.
    MakeInZip {
        zip: PathBuf,
        under: PathBuf,
        made: reprisefs::zipwrite::Made,
    },
    /// Delete on the entries `roots` of a zip, for good with `shown`, the listing its Confirm box
    /// was about.
    DeleteInZip {
        zip: PathBuf,
        roots: Vec<PathBuf>,
        shown: Option<Arc<Vec<archive::Entry>>>,
    },
    /// Rename of the entry `from` of a zip to `name` in its folder.
    RenameInZip {
        zip: PathBuf,
        from: PathBuf,
        name: std::ffi::OsString,
    },
    /// Add a Password..., Remove Password... or Change Password... on a zip.
    Password {
        zip: PathBuf,
        password: reprisefs::zipwrite::Password,
    },
}

impl Extracting {
    /// The name of the first archive Extract brought out; empty for any other job.
    pub(crate) fn first_out(&self) -> String {
        (self.first.and_then(|i| self.sources.get(i)))
            .and_then(|zip| zip.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

impl Explorer {
    /// The selected items, when every one is an archive or a lone compressed file.
    fn selected_archives(&self) -> Option<Vec<&Item>> {
        let mut all = Vec::new();
        for (_, it) in self.picked() {
            let name = it.path.file_name().unwrap_or_default();
            let archive = !it.is_folder() && extract::extractable(name, it.mime.as_deref());
            if !archive {
                return None;
            }
            all.push(it);
        }
        (!all.is_empty()).then_some(all)
    }

    /// Whether the programs that extract the selected archives, or the compressed folder shown,
    /// are installed.
    pub(crate) fn can_extract(&self) -> bool {
        match (&self.place, self.selected_archives()) {
            (Place::Archive(..), _) | (_, None) => reprisefs::archive::has_bsdtar(),
            (_, Some(all)) => extract::can_extract(all.iter().filter_map(|it| it.path.file_name())),
        }
    }

    /// The item menu's Extract to row says where: `name/` for one archive, else Folders.
    pub(crate) fn extract_label(&self) -> Option<String> {
        if self.place.read_only() {
            return None;
        }
        match self.selected_archives()?.as_slice() {
            [it] => Some(extract::folder_label(&it.path)),
            _ => Some(tr!("folders")),
        }
    }

    /// Extract Here (`here`) or Extract to: the selected archives come out on a job, after the
    /// one running.
    pub(crate) fn extract(&mut self, here: bool, ctx: &mut Ctx) -> Reply {
        if self.place.read_only() {
            return Reply::none();
        }
        let Some(items) = self.selected_archives() else {
            return Reply::none();
        };
        let paths = items.iter().map(|it| it.path.clone()).collect();
        self.extract_paths(paths, here, ctx)
    }

    /// Extract Here (`here`) or Extract to on the archives at `paths`, after the job running.
    fn extract_paths(&mut self, paths: Vec<PathBuf>, here: bool, ctx: &mut Ctx) -> Reply {
        let batch = (paths.into_iter()).map(|src| Archive { src, here, to: None }).collect();
        self.queue_extract(batch, ctx)
    }

    fn queue_extract(&mut self, batch: Vec<Archive>, ctx: &mut Ctx) -> Reply {
        let work =
            move |_: &reprisefs::deadline::Gate| batch.into_iter().map(Archive::target).collect();
        let action = crate::acting::Action::reads(extract::failure_title());
        let since = Some(self.touches);
        self.act(ctx, action, work, move |ex, batch, ctx| {
            ex.queue_archive_job(Batch::Extract(batch), since, ctx);
            Reply::none()
        })
    }

    /// `--extract`: the row `at` of an archive's menu on the archives at `paths`, with no folder
    /// window.
    pub(crate) fn extract_alone(
        &mut self,
        at: extract::ExtractAt,
        paths: Vec<PathBuf>,
        ctx: &mut Ctx,
    ) -> Reply {
        match at {
            extract::ExtractAt::All => self.browse_items(crate::browse::Pick::Extract, paths, ctx),
            extract::ExtractAt::Here => self.extract_paths(paths, true, ctx),
            extract::ExtractAt::Folder => self.extract_paths(paths, false, ctx),
        }
    }

    /// Extract All...: the picker for where the selected archives, or the compressed folder
    /// shown, come out.
    pub(crate) fn extract_all(&mut self, ctx: &mut Ctx) -> Reply {
        let archives = match &self.place {
            Place::Archive(file, _) => vec![file.clone()],
            _ => (self.selected_archives().unwrap_or_default().iter())
                .map(|it| it.path.clone())
                .collect(),
        };
        self.browse_items(crate::browse::Pick::Extract, archives, ctx)
    }

    /// The picker's Extract: each archive comes out into a folder of its own in `dir`, after the
    /// job running, and the window then shows the first.
    pub(crate) fn extract_into(
        &mut self,
        archives: Vec<PathBuf>,
        dir: PathBuf,
        ctx: &mut Ctx,
    ) -> Reply {
        let batch = (archives.into_iter())
            .map(|src| Archive { src, here: false, to: Some(dir.clone()) })
            .collect();
        self.queue_extract(batch, ctx)
    }

    /// Where Extract puts the entries picked in the compressed folder shown, as its listing read
    /// it ([`Explorer::extract_to`]).
    pub(crate) fn extract_folder(&self) -> Option<PathBuf> {
        let archive = matches!(self.place, Place::Archive(..));
        self.extract_to.clone().filter(|_| archive)
    }

    /// The name of [`Explorer::extract_folder`], as the item menu's Extract says it.
    pub(crate) fn extract_entries_label(&self) -> Option<String> {
        const MOST: usize = 40;
        let title = Place::Folder(self.extract_folder()?).title_in(&self.shares.shares);
        Some(reprisefs::names::shown_line(&title, MOST))
    }

    /// Extract in a compressed folder: the selected entries come out as Copy To Folder... puts
    /// them, into [`Explorer::extract_folder`].
    pub(crate) fn extract_entries(&mut self, ctx: &mut Ctx) -> Reply {
        let (Some(dir), Some(picks)) =
            (self.extract_folder(), self.archive_picks(&self.selection_paths()))
        else {
            return Reply::none();
        };
        self.copy_out_to(picks, dir, ctx)
    }

    /// The entries at `items` of the archive on view: what a Copy, Copy To Folder... or drag in
    /// a compressed folder copies out. None elsewhere, or for no entry.
    pub(crate) fn archive_picks(&self, items: &[PathBuf]) -> Option<Picks> {
        let Place::Archive(archive, _) = &self.place else {
            return None;
        };
        let picked: Vec<PathBuf> =
            (items.iter()).filter_map(|p| Some(self.place.archive_entry(p)?.1)).collect();
        (!picked.is_empty()).then(|| Picks {
            archive: archive.clone(),
            links: self.archives.links_below(archive, &picked),
            picked,
        })
    }

    /// The entries `picks` come out on a job, after the one running, for the clipboard.
    pub(crate) fn copy_out(&mut self, picks: Picks, ctx: &mut Ctx) -> Reply {
        let scratch = Scratch::new(&self.archives.store(&picks.archive));
        let then = Then::Clipboard(CopyLater::default());
        self.copy_out_in(scratch, picks, (then, Some(self.touches)), ctx)
    }

    /// [`Explorer::copy_out`] for a put into `dir`. What may not lie in the cache folder comes out
    /// in there, as memory may be too small.
    pub(crate) fn copy_out_to(&mut self, picks: Picks, dir: PathBuf, ctx: &mut Ctx) -> Reply {
        let store = self.archives.store(&picks.archive);
        let since = Some(self.touches);
        let make = move |_: &reprisefs::deadline::Gate| {
            let target = Target::of(&dir);
            let scratch = match store {
                Store::Cache => Scratch::new(&store),
                // A folder that takes none, like a zip, says why in the put, or takes the copies.
                Store::Memory(_) => Scratch::beside(&target).or_else(|_| Scratch::new(&store)),
            };
            (target, scratch)
        };
        let action = crate::acting::Action::changes(tr!("archive-open-failed-title"));
        self.act(ctx, action, make, move |ex, (target, scratch), ctx| {
            ex.copy_out_in(scratch, picks, (Then::Into(target), since), ctx)
        })
    }

    fn copy_out_in(
        &mut self,
        scratch: std::io::Result<Scratch>,
        picks: Picks,
        (then, since): (Then, Since),
        ctx: &mut Ctx,
    ) -> Reply {
        let scratch = match scratch {
            Ok(s) => s,
            Err(e) => {
                let why = reprisekit::ioerr::why_ended(&e);
                return self.copy_out_failed(&picks.archive, why, ctx);
            }
        };
        let copy_later = match &then {
            Then::Clipboard(copy) => Some(copy.clone()),
            Then::Into(_) => None,
        };
        self.queue_archive_job(Batch::CopyOut { picks, scratch, then }, since, ctx);
        Reply { copy_later, ..Reply::none() }
    }

    /// A box saying the entries of `archive` did not copy out, and `why`.
    pub(crate) fn copy_out_failed(&mut self, archive: &Path, why: String, ctx: &mut Ctx) -> Reply {
        let name = archive.file_name().unwrap_or_default().to_string_lossy();
        let text = tr!("archive-copy-out-failed", name = name.into_owned(), why = why);
        self.message_box(&tr!("archive-open-failed-title"), text, ctx)
    }

    /// Lets go of the copies the puts held ([`Explorer::put_all`]) once no put is running,
    /// queued, checked or asking: by then the puts have read them.
    pub(crate) fn release_put_holds(&mut self) {
        if !self.put_holds.is_empty() && self.puts_idle() {
            self.put_holds.clear();
        }
    }

    /// The zip Compress to and Send To make of the selection: `name.zip`, numbered past a name
    /// the folder lists. None in a read-only place, or for items of several folders.
    pub(crate) fn compress_target(&self) -> Option<Compress> {
        if self.place.read_only() {
            return None;
        }
        let picked: Vec<&Item> = self.picked().map(|(_, it)| it).collect();
        let dir = picked.first()?.path.parent()?;
        let paths: Vec<PathBuf> = picked.iter().map(|it| it.path.clone()).collect();
        let one_folder = matches!(picked.as_slice(), [it] if it.is_folder());
        compress::target(&paths, one_folder, |c| {
            (self.items.iter()).any(|it| it.path == dir.join(c))
        })
    }

    /// The item menu's Compress to row names the zip; zips alone get no row, while Send To still
    /// zips them.
    pub(crate) fn compress_label(&self) -> Option<String> {
        let zip = |it: &Item| !it.is_dir && it.mime.as_deref() == Some("application/zip");
        if self.picked().all(|(_, it)| zip(it)) {
            return None;
        }
        let c = self.compress_target()?;
        Some(c.zip.file_name()?.to_string_lossy().into_owned())
    }

    /// Compress to, or Send To > Compressed (zipped) Folder: the selection goes into a new zip
    /// on a job, after the one running.
    pub(crate) fn compress(&mut self, ctx: &mut Ctx) -> Reply {
        if let Some(c) = self.compress_target() {
            self.queue_archive_job(Batch::Compress(c), Some(self.touches), ctx);
        }
        Reply::none()
    }

    /// `--zip`, and Compress to and Send To's zip on a Folders tree node: a zip of `paths` with
    /// no listing of their folder, named past what it holds, read off the loop.
    pub(crate) fn zip_paths(&mut self, paths: Vec<PathBuf>, ctx: &mut Ctx) -> Reply {
        let work = move |_: &reprisefs::deadline::Gate| {
            let c = zip_target(&paths);
            if c.is_none() {
                log::warn!("explorer: no zip of {paths:?}");
            }
            c
        };
        let action = crate::acting::Action::reads(compress::failure_title());
        let since = Some(self.touches);
        self.act(ctx, action, work, move |ex, c, ctx| {
            if let Some(c) = c {
                ex.queue_archive_job(Batch::Compress(c), since, ctx);
            }
            Reply::none()
        })
    }

    pub(crate) fn queue_archive_job(&mut self, batch: Batch, since: Since, ctx: &Ctx) {
        match self.extracting {
            Some(_) => self.extract_queue.push_back((batch, since)),
            None => self.start_archive_job((batch, since), ctx),
        }
    }

    fn start_archive_job(&mut self, (mut batch, since): (Batch, Since), ctx: &Ctx) {
        let name = |p: Option<&std::path::Path>| {
            p.and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let wake = ctx.wake.waking();
        let show = matches!(&batch, Batch::Extract(b) if b.iter().any(|(a, _)| a.to.is_some()))
            .then(|| self.place.clone());
        let (then, scratch) = match &batch {
            Batch::CopyOut { then, scratch, .. } => (Some(then.clone()), Some(scratch.clone())),
            Batch::AddToZip { stage, .. } => (None, stage.clone()),
            _ => (None, None),
        };
        let links_left = match &batch {
            Batch::CopyOut { picks, .. } => archive::links_left(&picks.archive, picks.links),
            _ => None,
        };
        let title = match &batch {
            Batch::Password { password, .. } => Some(crate::zipkey::rekey_title(password.rekey())),
            Batch::DeleteInZip { .. } => Some(crate::fileops::delete_title()),
            Batch::RenameInZip { .. } => Some(tr!("rename-title")),
            _ => None,
        };
        let asked = match &batch {
            Batch::AddToZip { adds, .. } => Some(adds.iter().map(|a| a.names.len()).sum()),
            Batch::DeleteInZip { roots, .. } => Some(roots.len()),
            Batch::RenameInZip { .. } | Batch::MakeInZip { .. } => Some(1),
            _ => None,
        };
        let deleting = match &batch {
            Batch::DeleteInZip { zip, roots, .. } => Some((zip.clone(), roots.clone())),
            _ => None,
        };
        let (sources, paths) = match &batch {
            Batch::Extract(b) => {
                let paths = b.iter().flat_map(|(a, _)| [Some(&a.src), a.to.as_ref()]).flatten();
                (b.iter().map(|(a, _)| a.src.clone()).collect(), paths.cloned().collect())
            }
            _ => Default::default(),
        };
        let renaming = match &batch {
            Batch::RenameInZip { zip, from, name } => {
                Some((zip.clone(), from.clone(), archive::joined(&from.with_file_name(name))))
            }
            _ => None,
        };
        let making = match &batch {
            Batch::MakeInZip { zip, under, .. } => Some(Place::Archive(zip.clone(), under.clone())),
            _ => None,
        };
        let taken = match &mut batch {
            Batch::AddToZip { taken, .. } => std::mem::take(taken),
            _ => LeftOut::default(),
        };
        let (job, kind, from, to) = match batch {
            Batch::Extract(batch) => {
                let first = batch.first().map(|(a, _)| a);
                let src = first.map(|a| a.src.as_path());
                let dir = first.and_then(|a| a.to.as_deref().or(a.src.parent()));
                let (from, to) = (name(src), name(dir));
                let job = ArchiveJob::extract(batch, self.archives.clone(), wake);
                (job, Kind::Extract, from, to)
            }
            Batch::Compress(c) => {
                let from = name(c.zip.parent());
                let to = name(Some(&c.zip));
                (ArchiveJob::compress(c, wake), Kind::Compress, from, to)
            }
            Batch::CopyOut { picks, scratch, then } => {
                let from = name(Some(&picks.archive));
                let (to, dest) = match then {
                    Then::Clipboard(_) => (tr!("extracting-to-clipboard"), None),
                    Then::Into(to) => (name(Some(&to.shown)), Some(to.shown)),
                };
                let Picks { archive, picked, links: _ } = picks;
                let archive = (archive, self.archives.clone());
                let into = (scratch, dest);
                let job = archive::copy_job(archive, picked, into, None, wake);
                (job, Kind::Extract, from, to)
            }
            Batch::AddToZip { zip, adds, shown, .. } => {
                let from = name(adds.first().map(|a| a.dir.as_path()));
                let to = name(Some(&zip));
                (ArchiveJob::add_to_zip(zip, adds, shown, wake), Kind::Compress, from, to)
            }
            Batch::Password { zip, password } => {
                let (from, to) = (name(zip.parent()), name(Some(&zip)));
                let kind = Kind::Password(password.rekey());
                (ArchiveJob::password(zip, password, wake), kind, from, to)
            }
            Batch::DeleteInZip { zip, roots, shown } => {
                use reprisefs::zipwrite::Keep;
                let of = name(Some(&zip));
                let keep = match shown {
                    Some(shown) => Keep::ForGood(shown),
                    None => Keep::Copy(self.undos.clone()),
                };
                let job = ArchiveJob::delete_in_zip(zip, roots, keep, wake);
                (job, Kind::InZip(InZip::Delete), of.clone(), of)
            }
            Batch::RenameInZip { zip, from: entry, name: to_name } => {
                let of = name(Some(&zip));
                let job = ArchiveJob::rename_in_zip(zip, entry, to_name, wake);
                (job, Kind::InZip(InZip::Rename), of.clone(), of)
            }
            Batch::MakeInZip { zip, under, made } => {
                let of = name(Some(&zip));
                let job = ArchiveJob::make_in_zip(zip, under, made, wake);
                (job, Kind::InZip(InZip::New), of.clone(), of)
            }
        };
        let mut progress = Progress::new(job.meter().clone(), kind, from, to);
        progress.paths = paths;
        crate::fileops::wake_to_show(ctx);
        self.extracting = Some(Extracting {
            job,
            progress,
            landed: Vec::new(),
            first: None,
            undos: Some(Vec::new()),
            show,
            then,
            scratch,
            links_left,
            sources,
            title,
            asked,
            deleting,
            unkept: None,
            skipped: Default::default(),
            taken,
            renaming,
            making,
            since,
        });
        self.note_drives();
    }

    /// Takes the job's events: a failed archive, or an item a zip can't take in as it can't be read,
    /// asks Skip, Skip All, Retry or Cancel while its job waits, and a failed zip or an ended job's
    /// failure shows an error box; the end lists the folder again with the new folders or zip
    /// selected and starts the next batch.
    pub(crate) fn poll_extract(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let ex = self.extracting.as_mut()?;
        let zipping = ex.progress.kind != Kind::Extract;
        let copying = ex.then.is_some();
        let mut ask = None;
        let mut unread = None;
        let mut locked = None;
        let mut taken_names = None;
        let mut finished = false;
        let mut barrier = false;
        let mut rewrote = Vec::new();
        for ev in ex.job.poll() {
            match ev {
                ArchiveEvent::Landed { index, into, put, undo } => {
                    ex.first.get_or_insert(index);
                    ex.landed.push(if put.is_empty() { vec![into] } else { put });
                    let taken = std::mem::take(&mut ex.taken);
                    if !taken.is_empty() {
                        let told = compress::left_out(&taken);
                        (ex.skipped).left_out(told, "", &taken, Reason::Extract);
                    }
                    match undo {
                        ForUndo::Entry(u) => {
                            if let Some(us) = &mut ex.undos {
                                us.push(*u);
                            }
                        }
                        ForUndo::Barrier => barrier |= ex.undos.take().is_some(),
                        ForUndo::Rewrote(zip, r) => rewrote.push((zip, r)),
                        ForUndo::Nothing => {}
                    }
                }
                ArchiveEvent::Left { index, left } => {
                    let name = named(&ex.sources, index);
                    let told = match zipping {
                        true => compress::left_out(&left),
                        false => extract::left_out(&name, &left),
                    };
                    (ex.skipped).left_out(told, &name, &left, Reason::Extract);
                }
                ArchiveEvent::Failed { index, text, why } => {
                    let name = named(&ex.sources, index);
                    let why = Reason::Extract(why.unwrap_or_else(|| text.clone()));
                    let title = match zipping {
                        true => compress::failure_title(),
                        false => extract::failure_title(),
                    };
                    let failure = (title, text.clone());
                    if ex.job.meter().skips_all() {
                        ex.skipped.failed(failure, &name, why);
                        (ex.job.meter()).decide(reprisefs::progress::Decision::Skip);
                    } else {
                        ex.skipped.asks(Some((failure, name, why)));
                        ask = Some(text);
                    }
                }
                ArchiveEvent::Unflushed { text } => {
                    let title = match zipping {
                        true => compress::failure_title(),
                        false => extract::failure_title(),
                    };
                    let why = Reason::Extract(text.clone());
                    ex.skipped.failed((title, text), "", why);
                }
                ArchiveEvent::Unsure { paths, ntfs } => ex.skipped.unsure(&paths, ntfs),
                ArchiveEvent::Unfinished { paths, ntfs } => ex.skipped.unfinished(&paths, ntfs),
                ArchiveEvent::Unread { text } => unread = Some(text),
                ArchiveEvent::Unkept { no_undo } => ex.unkept = Some(no_undo),
                // Explorer saves into no zip.
                ArchiveEvent::Changed { .. } => {}
                ArchiveEvent::Locked { index, ask } => locked = Some((index, ask)),
                ArchiveEvent::Taken(taken) => taken_names = Some(taken),
                ArchiveEvent::Finished => finished = true,
            }
        }
        if barrier {
            self.record_undos(ctx, |u| u.clear());
        } else if !rewrote.is_empty() {
            self.record_undos(ctx, move |u| u.explain(&rewrote));
        }
        let ex = self.extracting.as_mut()?;
        if let Some((index, ask)) = locked.filter(|_| !finished)
            && let Some(zip) = ex.sources.get(index).cloned()
        {
            let asked = Asked::new(ex.job.meter().clone());
            return Some(self.ask_extract_key(&zip, ask, asked, ctx));
        }
        if let Some(taken) = taken_names.filter(|_| !finished) {
            let asked = Asked::new(ex.job.meter().clone());
            return Some(self.ask_extract_over(taken, asked, ctx));
        }
        if let Some(text) = unread.filter(|_| !finished) {
            let asked = Asked::new(ex.job.meter().clone());
            return Some(self.ask_failed(asked, &compress::failure_title(), text, ctx));
        }
        // A job that ended does not wait for an answer: its end tells the failure.
        if let Some(text) = ask.take_if(|_| !zipping && !copying && !finished) {
            let meter = ex.job.meter().clone();
            return Some(self.ask_failed(Asked::new(meter), &extract::failure_title(), text, ctx));
        }
        let ask = ask.map(|text| (extract::failure_title(), text));
        let last = (ask.clone()).or_else(|| ex.skipped.last_failed().cloned());
        let skipped = (finished.then(|| std::mem::take(&mut ex.skipped))).and_then(Told::into_box);
        let titled = |title: String, text: Message| match (zipping, copying) {
            (true, _) => match &ex.title {
                Some(title) => (title.clone(), text),
                None => (compress::failure_title(), text),
            },
            (_, true) => {
                let name = ex.progress.from.clone();
                let text =
                    text.within(|why| tr!("archive-copy-out-failed", name = name, why = why));
                (tr!("archive-open-failed-title"), text)
            }
            _ => (title, text),
        };
        let (asked, last) = (
            ask.map(|(title, text)| titled(title, text.into())),
            last.map(|(title, text)| titled(title, text.into())),
        );
        let failed = match (asked, skipped) {
            (Some((title, text)), Some((_, skipped))) => Some((title, text.then(skipped))),
            (asked, skipped) => asked.or(skipped),
        };
        let balloon = last.as_ref().map(|(title, text)| (&**title, &**text));
        let boxed = failed.clone().map(|(title, text)| match last {
            Some(_) => self.message_box(&title, text, ctx),
            None => self.warning_over(None, &title, text, ctx),
        });
        if !finished {
            return boxed;
        }
        let mut ex = self.extracting.take()?;
        let first = ex.first_out();
        self.job_ended(ex.job.meter(), ctx);
        let made = (ex.undos.iter().flatten().flat_map(|u| u.vacates())).next();
        if let Some(undos) = ex.undos.take() {
            self.record_undos(ctx, move |u| u.push_all(undos));
        }
        if let Some(then) = ex.then {
            let lost = matches!(&then, Then::Clipboard(copy) if copy.lost());
            // The files are offered by a window with the keyboard.
            let closed = self.closing && matches!(&then, Then::Clipboard(_));
            let cancelled = ex.job.meter().cancelled();
            let copied = failed.is_none() && !ex.landed.is_empty() && !lost && !cancelled;
            let out = copied && !closed;
            match &then {
                Then::Clipboard(_) if out => {
                    let count = ex.job.meter().snapshot().items as i64;
                    let copied = tr!("extracting-copied", count = count);
                    let ready = tr!("extracting-copied-ready");
                    ex.progress.ended("", 0, Some((&copied, &ready)));
                }
                Then::Clipboard(_) if copied && closed => {
                    // Told also to who watched the job's window: that said nothing of it.
                    let why = tr!("extracting-not-copied-closed");
                    crate::copydlg::balloon(tr!("extracting-not-copied"), why);
                }
                // The end of the put tells of both.
                Then::Into(_) if out => {}
                _ => ex.progress.ended("", 0, balloon),
            }
            self.publish_task_progress();
            if let Some(next) = self.extract_queue.pop_front() {
                self.start_archive_job(next, ctx);
            }
            let boxed = boxed.or_else(|| {
                let (title, text) = ex.links_left.filter(|_| out)?;
                Some(self.warning_over(None, &title, text, ctx))
            });
            let landed = ex.landed.concat();
            let reply = match then {
                _ if !out => Reply::none(),
                Then::Clipboard(_) => {
                    let reply = self.clipboard_paths(false, landed, ctx);
                    self.clip_scratch.0 = ex.scratch;
                    reply
                }
                // The put holds the copies until it has read them.
                Then::Into(target) => {
                    let unwatched = ex.progress.unwatched();
                    self.put_holds.extend(ex.scratch.map(|scratch| (scratch, unwatched)));
                    let dir = target.shown.clone();
                    self.put_batch(
                        &landed,
                        (&dir, Some(crate::fileops::clicked(Ok(target), &dir))),
                        DropOp::Copy,
                        ex.since,
                        None,
                        ctx,
                    )
                }
            };
            return Some(match boxed {
                Some(b) => reply.and(b),
                None => reply,
            });
        }
        let landed = ex.landed.concat();
        let shown_after =
            (landed.first()).filter(|_| ex.show.as_ref() == Some(&self.place)).cloned();
        let done = match ex.asked {
            Some(asked) if !ex.landed.is_empty() => asked,
            None if zipping => ex.job.meter().snapshot().items as usize,
            _ => ex.landed.len(),
        };
        ex.progress.ended(&first, done, balloon);
        self.publish_task_progress();
        let shown = self.place.path();
        if !zipping && let Some(dir) = landed.first().and_then(|f| f.parent()) {
            self.refill_tree_node(&Place::from_path(dir), ctx);
        }
        let landed_all = failed.is_none() && ex.unkept.is_none() && !ex.job.meter().cancelled();
        if landed_all && let Some((zip, roots)) = &ex.deleting {
            for root in roots {
                self.departures.removed(crate::place::in_archive(zip, root));
            }
        }
        let reply = self.refresh(ctx);
        let here: Vec<PathBuf> =
            landed.into_iter().filter(|f| f.parent() == shown.as_deref()).collect();
        if !here.is_empty() {
            self.select_once_listed(self.place.clone(), here, ex.since, ctx);
        }
        if let Some((zip, from, to)) = ex.renaming.filter(|_| landed_all) {
            let _ = self.follow_rename_in(&zip, &from, &to, ctx);
            let entry = crate::place::in_archive(&zip, &to);
            let folder = from.parent().unwrap_or(Path::new("")).to_path_buf();
            self.select_once_listed(Place::Archive(zip, folder), vec![entry], ex.since, ctx);
        }
        if let Some((place, made)) = ex.making.zip(made) {
            let _ = self.once_listed(place, AfterRead::Made(made, true, ex.since), ctx);
        }
        if let Some(next) = self.extract_queue.pop_front() {
            self.start_archive_job(next, ctx);
        }
        let reply = match shown_after {
            Some(dir) => reply.and(self.go(Place::from_path(&dir), ctx)),
            None => reply,
        };
        let asked = match (ex.deleting, ex.unkept) {
            (Some(deleting), Some(no_undo)) => {
                Some(self.ask_delete_for_good(deleting, &no_undo, ctx))
            }
            _ => None,
        };
        Some(match boxed.or(asked) {
            Some(b) => reply.and(b),
            None => reply,
        })
    }

    fn ask_extract_over(&mut self, taken: Taken, asked: Asked, ctx: &mut Ctx) -> Reply {
        let Taken { items, dir, found, gone } = taken;
        let pending = crate::fileops::PendingPut::extracting(items, dir, asked);
        let asker = Asker::new(found).losing(gone);
        self.ask_replace(crate::fileops::Pending::Put(pending), asker, ctx)
    }

    /// A closed window, which can ask nothing, gives no verdicts: nothing is replaced, and the end
    /// of the job names what stayed out.
    pub(crate) fn extract_over(&mut self, verdicts: Vec<Verdict>, asked: Asked) -> Reply {
        let verdicts = if self.closing { Vec::new() } else { verdicts };
        match &self.extracting {
            Some(ex) if asked.is_for(ex.job.meter()) => ex.job.put_over(verdicts, asked),
            _ => drop(asked),
        }
        self.show_progress_dialogs();
        Reply::redraw_all()
    }

    /// Cancel on the dialog: the running job stops and the batches queued behind it never start.
    pub(crate) fn cancel_extracts(&mut self) {
        self.extract_queue.clear();
        if let Some(ex) = &self.extracting {
            ex.job.meter().cancel();
        }
    }

    /// Waits, with no eye on their windows, for the extraction and the batches queued behind it,
    /// answering a failed archive's box with `d`.
    #[cfg(test)]
    pub(crate) fn finish_extracts(&mut self, d: reprisefs::progress::Decision, ctx: &mut Ctx) {
        reprisebus::testbus::until("the extraction ends", || {
            if self.holds_a_job() {
                self.answer_failed(d, ctx);
            }
            if let Some(ex) = self.extracting.as_mut().filter(|ex| ex.progress.shown.is_none()) {
                ex.progress.show_unwatched();
            }
            let _ = self.poll_extract(ctx);
            self.extracting.is_none()
        });
    }
}

fn named(sources: &[PathBuf], index: usize) -> String {
    let name = sources.get(index).and_then(|zip| zip.file_name());
    name.unwrap_or_default().to_string_lossy().into_owned()
}

/// The zip of `paths`, items of one folder, named past what that folder holds. Reads the folder,
/// so off the loop.
pub(crate) fn zip_target(paths: &[PathBuf]) -> Option<Compress> {
    let existing: Vec<std::ffi::OsString> = (std::fs::read_dir(paths.first()?.parent()?).ok()?)
        .flatten()
        .map(|e| e.file_name())
        .collect();
    compress::target(paths, compress::one_folder(paths), |c| existing.iter().any(|e| e == c))
}
