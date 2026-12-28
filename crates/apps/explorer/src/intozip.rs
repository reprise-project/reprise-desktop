//! Files dropped or pasted onto a zip, or into a compressed folder of one, and New, Delete and
//! Rename there. A name the zip's folder already holds asks the replace prompt, a folder over a
//! folder as a merge; then a job rewrites the zip ([`reprisefs::zipwrite`]).

use crate::Explorer;
use crate::acting::Action;
use crate::extracting::Batch;
use crate::fileops::{New, PendingPut, file_label};
use crate::place::Place;
use repriseapp::{Ctx, Reply, Uri};
use reprisefs::archive::{self, Entry, Kind, Scratch};
use reprisefs::listing::Item;
use reprisefs::ops::{DropOp, LeftOut, PutError};
use reprisefs::replace::{Asker, Clash, Found, KeepBoth, Seen};
use reprisefs::zipwrite::{Adding, Made, Over};
use reprisekit::controls::copyprogress;
use std::collections::hash_map::Entry as Slot;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) const ZIP: &str = "application/zip";

pub(crate) struct ZipChecked {
    into: IntoZip,
    clashes: Vec<Option<Found>>,
    folders: Vec<bool>,
    /// The first item whose name the zip holds as the other kind, a file for a folder or a
    /// folder for a file, and why that refuses the drop.
    refused: Option<(PathBuf, PutError)>,
}

impl Explorer {
    /// Whether files dropped or pasted onto the listed `it` go into it: a zip of the user's that
    /// takes writes and opens as a compressed folder, in a folder that takes writes. The default
    /// programs are the last read ([`Explorer::defaults`]); until one lands, every zip is refused.
    pub(crate) fn takes_into_zip(&self, it: &Item) -> bool {
        !it.is_dir
            && !it.is_link
            && it.takes_writes
            && it.mime.as_deref() == Some(ZIP)
            && !self.place.read_only()
            && self.defaults_landed
            && archive::opens_as_folder_in(ZIP, &self.app_index, &self.defaults)
    }

    /// The zip and its folder shown, when the place is a compressed folder of a zip that takes
    /// files ([`Explorer::zip_writes`]).
    pub(crate) fn zip_view(&self) -> Option<(&Path, &Path)> {
        match &self.place {
            Place::Archive(zip, inner) if self.zip_writes => Some((zip, inner)),
            _ => None,
        }
    }

    /// The zip shown when the window opened it with a password: it takes no files, and a Delete
    /// there says why. Asked on the loop, so it stats nothing.
    pub(crate) fn locked_zip_view(&self) -> Option<PathBuf> {
        match &self.place {
            Place::Archive(zip, _) if !self.zip_writes && self.archives.holds_key(zip) => {
                Some(zip.clone())
            }
            _ => None,
        }
    }

    /// The zip and the folder of it that files put into `dir` go into: a listed zip
    /// [`Explorer::takes_into_zip`] at its top, or the compressed folder shown or a folder of it
    /// ([`Explorer::zip_view`]). None for a folder on disk.
    pub(crate) fn zip_into(&self, dir: &Path) -> Option<(PathBuf, PathBuf)> {
        if matches!(self.place, Place::Archive(..)) {
            let (zip, _) = self.zip_view()?;
            let inner = dir.strip_prefix(zip).ok()?;
            return Some((zip.to_path_buf(), inner.to_path_buf()));
        }
        (self.index_of(dir).and_then(|i| self.items.get(i)))
            .is_some_and(|it| self.takes_into_zip(it))
            .then(|| (dir.to_path_buf(), PathBuf::new()))
    }

    /// Puts copies of `paths` into the folder `inner` of the zip `zip`; the box at the end names
    /// those left out. `stage` holds what was made only for this put.
    pub(crate) fn put_in_zip(
        &mut self,
        paths: &[PathBuf],
        (zip, inner): (&Path, &Path),
        stage: Option<Scratch>,
        ctx: &mut Ctx,
    ) -> Reply {
        if let Some(p) = paths.iter().find(|p| p.as_path() != zip && zip.starts_with(p)) {
            let (title, text) = DropOp::Copy.failure(&file_label(p), &PutError::Subfolder);
            return self.message_box(&title, text, ctx);
        }
        let mut first: HashMap<&OsStr, &PathBuf> = HashMap::new();
        let (mut going, mut taken) = (Vec::new(), Vec::new());
        let mut told = HashSet::new();
        for p in paths.iter().filter(|p| !p.starts_with(zip)) {
            let Some(name) = p.file_name() else {
                continue;
            };
            match first.entry(name) {
                Slot::Vacant(slot) => {
                    slot.insert(p);
                    going.push(p.clone());
                }
                Slot::Occupied(slot) if *slot.get() != p && told.insert(p) => {
                    taken.push(p.clone());
                }
                Slot::Occupied(_) => {}
            }
        }
        let (paths, taken) = (going, LeftOut::taken(taken));
        if paths.is_empty() {
            return Reply::none();
        }
        let archives = self.archives.clone();
        let (at, under) = (zip.to_path_buf(), inner.to_path_buf());
        let read = {
            let paths = paths.clone();
            move |_: &reprisefs::deadline::Gate| {
                zip_clashes(&archives.entries(&at)?, &under, &paths)
            }
        };
        let (zip, since) = (zip.to_path_buf(), Some(self.touches));
        let title = reprisefs::compress::failure_title();
        let from = paths[0].parent().map(file_label).unwrap_or_default();
        let shows = Some((copyprogress::Kind::Compress, from, file_label(&zip)));
        let action = Action { shows, ..Action::looks(title.clone()) };
        self.act(ctx, action, read, move |ex, read, ctx| {
            let checked = match read {
                Ok(c) => c,
                Err(why) => {
                    let text = reprisefs::zipwrite::failure(&zip, &why);
                    return ex.message_box(&title, text, ctx);
                }
            };
            if let Some((p, why)) = &checked.refused {
                let (title, text) = DropOp::Copy.failure(&file_label(p), why);
                return ex.message_box(&title, text, ctx);
            }
            let gone = reprisefs::replace::every_file(&checked.clashes);
            let into = IntoZip { stage, ..checked.into };
            let mut pending = PendingPut::into_zip(&paths, &zip, checked.folders, into, taken);
            pending.since = since;
            ex.ask_replace(
                crate::fileops::Pending::Put(pending),
                // A put into a zip replaces whatever it lands on.
                Asker::new(checked.clashes).losing(gone).keeping(KeepBoth::Never),
                ctx,
            )
        })
    }

    /// The web links and pictures `links` go into the folder `inner` of the zip `zip` as files do.
    pub(crate) fn put_links_in_zip(
        &mut self,
        links: Vec<Uri>,
        (zip, inner): (PathBuf, PathBuf),
        ctx: &mut Ctx,
    ) -> Reply {
        let store = self.archives.store(&zip);
        let title = reprisefs::dropdata::made_by(&links).failure_title();
        let write = move |_: &reprisefs::deadline::Gate| {
            let stage = Scratch::new(&store).map_err(|e| reprisekit::ioerr::why_ended(&e))?;
            let (files, written) = crate::drag::write_links(&links, stage.path());
            let files: Vec<PathBuf> = files.into_iter().map(|(path, _)| path).collect();
            written.map(|()| (files, stage))
        };
        self.act(ctx, Action::reads(title.clone()), write, move |ex, written, ctx| match written {
            Ok((files, stage)) => ex.put_in_zip(&files, (&zip, &inner), Some(stage), ctx),
            Err(why) => ex.message_box(&title, why, ctx),
        })
    }

    /// `kind` goes into the folder of the zip shown on a job, named past what it holds when the
    /// job runs ([`reprisefs::zipwrite::ArchiveJob::make_in_zip`]).
    pub(crate) fn new_in_zip(&mut self, kind: New, ctx: &mut Ctx) -> Reply {
        let Some((zip, inner)) = self.zip_view() else {
            return Reply::none();
        };
        let made = match kind {
            New::Folder => Made::Folder,
            New::TextDocument => Made::TextDocument,
            New::CompressedFolder => Made::Zip,
        };
        let batch = Batch::MakeInZip { zip: zip.to_path_buf(), under: inner.to_path_buf(), made };
        self.queue_archive_job(batch, Some(self.touches), ctx);
        Reply::none()
    }

    /// `roots` go on a job, for good with `shown` ([`crate::dialogs::Asks::InZip`]).
    pub(crate) fn delete_in_zip(
        &mut self,
        zip: PathBuf,
        roots: Vec<PathBuf>,
        shown: Option<Arc<Vec<Entry>>>,
        ctx: &Ctx,
    ) -> Reply {
        let batch = Batch::DeleteInZip { zip, roots, shown };
        self.queue_archive_job(batch, Some(self.touches), ctx);
        Reply::redraw_all()
    }

    /// The item keeps its old name until the zip is listed again, which selects it.
    pub(crate) fn rename_in_zip(&mut self, from: PathBuf, name: String, ctx: &Ctx) -> Reply {
        let Some((zip, _)) = self.zip_view() else {
            return Reply::none();
        };
        let zip = zip.to_path_buf();
        let name = name.into();
        self.queue_archive_job(Batch::RenameInZip { zip, from, name }, Some(self.touches), ctx);
        Reply::redraw()
    }

    /// Starts the job adding what is left of `pending` after its prompts into its zip, or, with
    /// nothing left to add, tells what its names left out. A folder's files go over the zip's, or
    /// stay out where Skip stood for all files.
    pub(crate) fn start_zip_add(&mut self, pending: PendingPut, ctx: &mut Ctx) -> Reply {
        if pending.items.is_empty() {
            if pending.taken.is_empty() {
                return Reply::none();
            }
            let (title, text) = reprisefs::compress::left_out(&pending.taken);
            return self.warning_over(None, &title, text, ctx);
        }
        let mut by_dir: BTreeMap<(PathBuf, bool), Vec<PathBuf>> = BTreeMap::new();
        for it in &pending.items {
            let (Some(dir), Some(name)) = (it.src.parent(), it.src.file_name()) else {
                continue;
            };
            let keeps = it.replace.as_ref().is_some_and(|r| r.keeps);
            let names = by_dir.entry((dir.into(), keeps)).or_default();
            names.push(name.into());
        }
        let Some(IntoZip { entries, inner, stage }) = pending.zip else {
            return Reply::none();
        };
        let adds = (by_dir.into_iter())
            .map(|((dir, keeps), names)| Adding {
                dir,
                names,
                under: inner.clone(),
                over: match keeps {
                    true => Over::Keeps,
                    false => Over::Replaces,
                },
            })
            .collect();
        self.queue_archive_job(
            Batch::AddToZip { zip: pending.dir, adds, shown: entries, taken: pending.taken, stage },
            pending.since,
            ctx,
        );
        Reply::none()
    }
}

/// A put's zip ([`PendingPut::zip`]): its listing and the folder of it the items go into, as that
/// spells it.
#[derive(Clone)]
pub(crate) struct IntoZip {
    pub entries: Arc<Vec<Entry>>,
    pub inner: PathBuf,
    /// Where the items lie, when they were made for this put.
    pub stage: Option<Scratch>,
}

/// The clash each of `paths`, of distinct names, meets in the folder `inner` of the zip listed as
/// `entries`, and whether each is a folder: a folder over one of the zip's folders merges, a file
/// over one of its files is replaced, and one over the other kind refuses the drop. Links are not
/// followed.
pub(crate) fn zip_clashes(
    entries: &Arc<Vec<Entry>>,
    inner: &Path,
    paths: &[PathBuf],
) -> Result<ZipChecked, String> {
    let inner = archive::folder_in(entries, inner);
    let top: HashMap<PathBuf, Kind> = (archive::children(entries, &inner).into_iter())
        .map(|c| (archive::joined(Path::new(&c.name)), c.kind))
        .collect();
    let folders: Vec<bool> = (paths.iter().take_while(|_| reprisefs::progress::go_on()))
        .map(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()))
        .collect();
    let mut refused = None;
    let clashes = (paths.iter().zip(&folders))
        .map(|(p, &folder)| {
            let held = top.get(&archive::joined(Path::new(p.file_name()?)))?;
            let clash = match (folder, *held == Kind::Folder) {
                (true, true) => Clash::Folder,
                (false, false) => Clash::File,
                (_, folder) => {
                    refused.get_or_insert_with(|| (p.clone(), PutError::Occupied { folder }));
                    return None;
                }
            };
            Some(Found {
                clash,
                seen: Seen::default(),
                // No question follows for them: the folder's own says what becomes of them.
                inside: Vec::new(),
                folder: None,
            })
        })
        .collect();
    let into = IntoZip { entries: entries.clone(), inner, stage: None };
    Ok(ZipChecked { into, clashes, folders, refused })
}

impl PendingPut {
    /// Copies of `paths` going into the zip `zip` as `into` says, `taken` left out of them.
    fn into_zip(
        paths: &[PathBuf],
        zip: &Path,
        folders: Vec<bool>,
        into: IntoZip,
        taken: LeftOut,
    ) -> PendingPut {
        let items = (paths.iter())
            .map(|src| reprisefs::jobs::PutItem {
                display_name: file_label(src),
                src: src.clone(),
                is_app: false,
                tell: None,
                op: DropOp::Copy,
                shortcut: Box::new(|_| None),
                replace: None,
                sub: None,
            })
            .collect();
        let mut pending =
            PendingPut::new(DropOp::Copy, items, folders, zip.to_path_buf(), Some(into));
        pending.taken = taken;
        pending
    }
}

/// The entry that `name` replaces in the folder of the zip `into` names.
pub(crate) fn held(into: &IntoZip, name: &OsStr) -> Option<archive::Child> {
    let top = archive::children(&into.entries, &into.inner);
    let named = |name: &OsStr| archive::joined(Path::new(name));
    top.into_iter().find(|c| named(&c.name) == named(name))
}
