//! Sort into Folders by Date: the picked photos, or the photos in a folder, move into a folder per
//! year or month beside them, with the files that belong to them ([`bydate`]); by the date they were
//! changed, any files do. A dialog says which folders and how many files before anything moves; the
//! move is a paste's ([`Explorer::ask_replace`]), with its progress, replace questions and one Undo.

use crate::Explorer;
use crate::dialogs::Dialog;
use crate::fileops::{JobDone, Pending, PendingPut};
use crate::place::Place;
use repriseapp::thumbs::{WITHIN, budget_full, named_read_within};
use repriseapp::{Ctx, Reply};
use reprisefs::apps::MimeDb;
use reprisefs::batchrename::Folder;
use reprisefs::bydate::{self, Beside, By, Move, Photo};
use reprisefs::film;
use reprisefs::hidden::Listed;
use reprisefs::jobs::{PutItem, With};
use reprisefs::listing::Item;
use reprisefs::ops::DropOp;
use reprisefs::ops::unfit::{self, Picky};
use reprisefs::replace::{self, Asker, Clashes, Found};
use reprisekit::controls::form::{self, Form};
use reprisekit::controls::sortphotos as sortbox;
use reprisekit::tr;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The dialog, and the files it was opened on once their dates are read.
pub struct SortPhotos {
    pub form: Form,
    /// The folder the files are in and move into folders of.
    pub(crate) dir: PathBuf,
    /// Those picked, each with whether it is a photo or film; None for all of the folder.
    picked: Option<Vec<(PathBuf, bool)>>,
    /// Whether there may be photos among them, to sort by the date they were taken.
    photos: bool,
    /// The files by the date taken and by the date changed, each read once it is chosen.
    read: [Read; 2],
    /// Ends the reads once the dialog goes.
    stop: Arc<AtomicBool>,
}

#[derive(Default)]
enum Read {
    #[default]
    Not,
    Reading,
    Done(Box<(Vec<Photo>, Beside)>),
}

impl Drop for SortPhotos {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl SortPhotos {
    /// None while the dates are being read.
    fn plan(&self) -> Option<bydate::Plan> {
        let choice = sortbox::choice(&self.form);
        let Read::Done(read) = &self.read[usize::from(choice.changed)] else {
            return None;
        };
        let (photos, beside) = &**read;
        let by = match choice.by_month {
            true => By::Month,
            false => By::Year,
        };
        Some(bydate::plan(photos, by, choice.along, beside))
    }

    fn replan(&mut self) {
        if self.picked.is_none() {
            sortbox::set_whole(&mut self.form);
        }
        let Some(plan) = self.plan() else {
            return sortbox::set_reading(&mut self.form);
        };
        let shown = sortbox::Plan {
            folders: plan.folders.into_iter().collect(),
            blocked: plan.blocked.into_iter().collect(),
            along: plan.along,
            companions: plan.companions,
            by_name: plan.by_name.into_iter().collect(),
            undated: plan.undated,
            placed: plan.placed,
            loading: plan.loading,
        };
        sortbox::set_plan(&mut self.form, &shown);
    }
}

/// Which files a sort is for.
pub(crate) enum Files {
    /// These of a folder, each with whether it is a photo or film.
    Picked(PathBuf, Vec<(PathBuf, bool)>),
    /// All of a folder.
    In(PathBuf),
}

/// Whether the file `name` of type `mime` is a picture's, or a film's, which have a date.
fn pictured(name: &Path, mime: Option<&str>) -> [bool; 2] {
    [
        bydate::is_raw(name) || mime.is_some_and(|m| m.starts_with("image/")),
        mime.is_some_and(reprisefs::media::is_video),
    ]
}

/// Whether the name `path` ends with is a launcher's. A sort leaves one where its folder has it.
fn is_launcher(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "desktop")
}

/// The pictures and the films right in `dir`, and what it holds but folders. Links and hidden files
/// are none of them, nor of [`Beside::others`].
fn list(dir: &Path, globs: &MimeDb) -> io::Result<([Vec<PathBuf>; 2], Beside)> {
    let ([mut pictures, mut films], mut beside) = (<[Vec<_>; 2]>::default(), Beside::default());
    let listed = Listed::read(dir);
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let kind = e.file_type()?;
        if kind.is_dir() {
            continue;
        }
        let name = e.file_name();
        if kind.is_file() && !listed.hides(&name) {
            let mime = globs.mime_of_name(&name.to_string_lossy());
            match pictured(Path::new(&name), mime.as_deref()) {
                [true, _] => pictures.push(e.path()),
                [_, true] => films.push(e.path()),
                _ if is_launcher(Path::new(&name)) => {}
                _ => drop(beside.others.insert(name.clone())),
            }
        }
        if !kind.is_file() {
            beside.links.insert(name.clone());
        }
        beside.files.push(name);
    }
    let loading = bydate::downloads(&beside).into_keys().map(OsStr::to_owned);
    let loading: Vec<OsString> = loading.collect();
    beside.links.extend(loading);
    Ok(([pictures, films], beside))
}

/// How long the list of a folder may take that Rename waits for: without it no file is renamed that
/// others may belong to, and a large folder on a slow share takes longer than [`WITHIN`].
const LIST_WITHIN: Duration = Duration::from_secs(30);

/// [`read_within`] the deadline of a small read.
fn read_in_turn<T: Send + 'static>(
    path: &Path,
    call: impl FnOnce() -> io::Result<T> + Clone + Send + 'static,
) -> io::Result<T> {
    read_within(path, WITHIN, call)
}

/// [`named_read_within`], waiting up to the deadline for a place while the window's other reads (its
/// thumbnails and columns) hold all of the drive's.
fn read_within<T: Send + 'static>(
    path: &Path,
    within: Duration,
    call: impl FnOnce() -> io::Result<T> + Clone + Send + 'static,
) -> io::Result<T> {
    let until = Instant::now() + within;
    loop {
        match named_read_within(path, within, call.clone()) {
            Err(e) if budget_full(&e) && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(10));
            }
            read => return read,
        }
    }
}

/// The date each of `paths` was taken, or `changed`, each read under a deadline of its own. None
/// once `stop` is set.
pub(crate) fn dates(
    paths: Vec<PathBuf>,
    changed: bool,
    stop: &Arc<AtomicBool>,
) -> Option<io::Result<Vec<Photo>>> {
    let date = match changed {
        true => bydate::changed,
        false => bydate::date,
    };
    bydate::read_all(paths, stop, |path| {
        let at = path.to_path_buf();
        read_in_turn(path, move || Ok(date(&at)))
    })
}

/// The names the photos of `picked` may have up to the extension: a photo's own, and those of its
/// files without each of the endings they have.
pub(crate) fn stems<'a>(picked: impl Iterator<Item = &'a Path>) -> HashSet<OsString> {
    let stem = |p: &'a Path| p.file_stem().map(Path::new);
    let shorter = move |p: &&'a Path| p.extension().and(stem(p));
    (picked.filter_map(stem))
        .flat_map(|s| std::iter::successors(Some(s), shorter))
        .map(|s| s.as_os_str().to_owned())
        .collect()
}

/// What a film whose length cannot be read in time is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unread {
    /// The end of all the reads.
    Fails,
    /// A film of its own.
    Alone,
}

/// Those of `films` that are a Live Photo's, by the length `read` gives. None once `stop` is set.
fn live(
    films: impl Iterator<Item = OsString>,
    unread: Unread,
    stop: &AtomicBool,
    read: impl Fn(&OsStr) -> io::Result<Option<u64>>,
) -> Option<io::Result<HashSet<OsString>>> {
    let (mut live, mut failed) = (HashSet::new(), 0);
    for film in films {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        match read(&film) {
            Ok(seconds) => {
                failed = 0;
                if bydate::is_live(seconds) {
                    live.insert(film);
                }
            }
            Err(e) if unread == Unread::Fails => return Some(Err(e)),
            // A drive that is gone holds up no more than two reads.
            Err(_) if failed > 0 => break,
            Err(_) => failed += 1,
        }
    }
    Some(Ok(live))
}

/// The photos right in `dir` by name, films among them but those of Live Photos, and what is beside
/// them. Only films with one of the names `of` are looked at, or all. Each read has a deadline of
/// its own, the list `within`. None once `stop` is set.
fn listed(
    dir: &Path,
    within: Duration,
    of: Option<&HashSet<OsString>>,
    unread: Unread,
    globs: &Arc<MimeDb>,
    stop: &Arc<AtomicBool>,
) -> Option<io::Result<(Vec<PathBuf>, Beside)>> {
    let (at, globs) = (dir.to_path_buf(), globs.clone());
    let ([mut pictures, films], mut beside) =
        match read_within(dir, within, move || list(&at, &globs)) {
            Ok(listed) => listed,
            Err(e) => return Some(Err(e)),
        };
    let films_of = (bydate::films(&pictures, &beside).into_iter())
        .filter(|film| {
            let stem = Path::new(film).file_stem();
            of.is_none_or(|of| stem.is_some_and(|s| of.contains(s)))
        })
        .map(OsStr::to_owned);
    let length = |film: &OsStr| {
        let path = dir.join(film);
        read_in_turn(dir, move || Ok(film::read(&path).and_then(|f| f.seconds)))
    };
    beside.live = match live(films_of, unread, stop, length)? {
        Ok(live) => live,
        Err(e) => return Some(Err(e)),
    };
    let own = |f: &PathBuf| {
        f.file_name()
            .is_some_and(|name| !beside.live.contains(name))
    };
    pictures.extend(films.into_iter().filter(own));
    pictures.sort();
    Some(Ok((pictures, beside)))
}

/// Those of `dirs` on a drive that takes fewer names than Linux ([`unfit::picky`]). A drive that
/// does not answer in time is none.
pub(crate) fn picky(dirs: BTreeSet<PathBuf>, stop: &AtomicBool) -> HashMap<PathBuf, Picky> {
    (dirs.into_iter())
        .take_while(|_| !stop.load(Ordering::Relaxed))
        .filter_map(|dir| {
            let at = dir.clone();
            let picky = read_in_turn(&dir, move || Ok(unfit::picky(&at)));
            Some((dir, picky.ok()??))
        })
        .collect()
}

/// `dirs` with the pictures right in each and what is beside them, for a rename of files with the
/// names `of`. A film that cannot be read stays behind there. None once `stop` is set.
pub(crate) fn folders(
    dirs: BTreeSet<PathBuf>,
    of: &HashSet<OsString>,
    globs: &Arc<MimeDb>,
    stop: &Arc<AtomicBool>,
) -> Option<Result<Vec<Folder>, (PathBuf, io::Error)>> {
    let mut out = Vec::with_capacity(dirs.len());
    for dir in dirs {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        match listed(&dir, LIST_WITHIN, Some(of), Unread::Alone, globs, stop)? {
            Ok((pictures, beside)) => out.push(Folder {
                dir,
                pictures,
                beside,
            }),
            Err(e) => return Some(Err((dir, e))),
        }
    }
    Some(Ok(out))
}

/// The photos to sort with their dates, `picked` or else all in `dir`, or any files with the date
/// they were `changed`, and what is beside them. Launchers of a folder stay in it. Each read has its
/// own deadline. None once `stop` is set.
fn read(
    dir: &Path,
    picked: Option<Vec<(PathBuf, bool)>>,
    changed: bool,
    globs: Arc<MimeDb>,
    stop: &Arc<AtomicBool>,
) -> Option<io::Result<(Vec<Photo>, Beside)>> {
    let of = (picked.as_ref()).map(|picked| stems(picked.iter().map(|(p, _)| p.as_path())));
    let (pictures, mut beside) =
        match listed(dir, WITHIN, of.as_ref(), Unread::Fails, &globs, stop)? {
            Ok(listed) => listed,
            Err(e) => return Some(Err(e)),
        };
    if let Some(picked) = &picked {
        let picked: HashSet<&OsStr> = picked.iter().filter_map(|(p, _)| p.file_name()).collect();
        let files = beside.files.iter();
        beside.unpicked = files
            .filter(|f| !picked.contains(f.as_os_str()))
            .cloned()
            .collect();
    }
    let mut files: Vec<PathBuf> = match picked {
        Some(picked) => (picked.into_iter())
            .filter(|(_, photo)| changed || *photo)
            .map(|(path, _)| path)
            .collect(),
        None if changed => {
            let others = beside.others.iter().map(|name| dir.join(name));
            others.chain(pictures.iter().cloned()).collect()
        }
        None => pictures.clone(),
    };
    if changed {
        files.sort();
        files = bydate::leaders(files, &pictures, &mut beside);
    }
    let mut photos = match dates(files, changed, stop)? {
        Ok(photos) => photos,
        Err(e) => return Some(Err(e)),
    };
    // What holds the name of a photo that is coming down has only that name to say a date.
    let downloads = bydate::downloads(&beside);
    for p in &mut photos {
        let name = p.path.file_name();
        p.taken
            .take_if(|_| name.is_some_and(|name| downloads.contains_key(name)));
    }
    for name in bydate::folder_names(&photos) {
        let at = dir.join(&name);
        match read_in_turn(dir, move || Ok(bydate::in_way(&at))) {
            Ok(true) => beside.in_way.insert(name),
            Ok(false) => continue,
            Err(e) => return Some(Err(e)),
        };
    }
    Some(Ok((photos, beside)))
}

/// What each of `moves` would put over in its folder of `dir`.
fn clashes(dir: &Path, moves: &[Move]) -> Vec<Option<Found>> {
    let mut out = vec![None; moves.len()];
    let subs: BTreeSet<&str> = moves.iter().map(|m| m.folder.as_str()).collect();
    for sub in subs {
        // A folder yet to be made holds nothing to ask about.
        if std::fs::symlink_metadata(dir.join(sub)).is_err() {
            continue;
        }
        let at: Vec<usize> = (0..moves.len())
            .filter(|&i| moves[i].folder == sub)
            .collect();
        let items = at
            .iter()
            .map(|&i| (moves[i].path.as_path(), DropOp::Move, false));
        for (&i, found) in at.iter().zip(replace::clashes(items, &dir.join(sub))) {
            out[i] = found;
        }
    }
    out
}

fn title() -> String {
    tr!("sort-photos-title")
}

impl Explorer {
    /// Whether several items of the folder shown are picked with a picture among them, or one
    /// folder of pictures.
    pub(crate) fn offers_sort_photos(&self) -> bool {
        match self.files_picked() {
            Some(Files::Picked(_, files)) => files.iter().any(|(_, photo)| *photo),
            picked => picked.is_some(),
        }
    }

    /// Whether the folder shown holds a picture to sort. Not while the Search field narrows it: a
    /// sort of the folder takes the photos out of view too.
    pub(crate) fn offers_sort_photos_here(&self) -> bool {
        self.narrow.applied.is_empty() && self.holds(dated)
    }

    /// Whether the folder shown holds any file to sort, under the same rule.
    pub(crate) fn offers_sort_files_here(&self) -> bool {
        self.narrow.applied.is_empty() && self.holds(|_| true)
    }

    /// Whether the folder shown holds a file to sort that is `which`.
    fn holds(&self, which: impl Fn(&Item) -> bool) -> bool {
        (self.sorted_folder())
            .is_some_and(|dir| self.items.iter().any(|it| sorts(it, &dir) && which(it)))
    }

    /// The folder shown. None under a search's results: a sort would leave out those of its
    /// subfolders.
    fn sorted_folder(&self) -> Option<PathBuf> {
        match &self.place {
            _ if self.search.shown().is_some() => None,
            Place::Folder(_) | Place::Documents => self.place.path(),
            _ => None,
        }
    }

    fn files_picked(&self) -> Option<Files> {
        let dir = self.sorted_folder()?;
        let items = self.selected_local()?;
        match &items[..] {
            [it] if it.is_dir && !it.is_link => {
                let place = Place::Folder(it.path.clone());
                crate::pane::is_pictures(&self.roots, &place).then(|| Files::In(it.path.clone()))
            }
            [] | [_] => None,
            items => {
                let files: Vec<_> = (items.iter())
                    .filter(|it| sorts(it, &dir))
                    .map(|it| (it.path.clone(), dated(it)))
                    .collect();
                (!files.is_empty()).then_some(Files::Picked(dir, files))
            }
        }
    }

    /// What Sort into Folders in the item's own menu sorts.
    pub(crate) fn files_of_menu(&self) -> Option<Files> {
        self.files_picked().filter(|_| self.offers_sort_photos())
    }

    /// The files picked, else all of the folder shown unless the Search field narrows it, never
    /// those of a folder picked in it. The focused Folders tree's menus leave the selection out.
    pub(crate) fn files_here(&self) -> Option<Files> {
        let dir = self.sorted_folder()?;
        let picked = (self.files_picked())
            .filter(|p| matches!(p, Files::Picked(..)) && self.focus != crate::Focus::Tree);
        let all = || Files::In(dir);
        picked.or_else(|| self.narrow.applied.is_empty().then(all))
    }

    /// Opens the dialog on `files` and starts reading their dates.
    pub(crate) fn begin_sort_photos(&mut self, files: Option<Files>, ctx: &mut Ctx) -> Reply {
        let Some(files) = files else {
            return Reply::none();
        };
        if !self.dialogs.is_empty() {
            return Reply::none();
        }
        let photos = match &files {
            Files::Picked(_, files) => files.iter().any(|(_, photo)| *photo),
            Files::In(dir) => self.sorted_folder().as_ref() != Some(dir) || self.holds(dated),
        };
        let (dir, picked) = match files {
            Files::Picked(dir, files) => (dir, Some(files)),
            Files::In(dir) => (dir, None),
        };
        let kept = &self.settings;
        let choice = sortbox::Choice {
            changed: kept.sort_photos_by_change || !photos,
            by_month: kept.sort_photos_by_month,
            along: !kept.sort_photos_alone,
        };
        let mut form = self.built(sortbox::form(choice, photos));
        if picked.is_none() {
            sortbox::set_whole(&mut form);
        }
        let reply = self.raise(Dialog::SortPhotos(Box::new(SortPhotos {
            form,
            dir,
            picked,
            photos,
            read: Default::default(),
            stop: Arc::new(AtomicBool::new(false)),
        })));
        self.read_sort_dates(ctx);
        reply
    }

    /// Starts reading the dates the dialog is set to, unless they are read or being read.
    fn read_sort_dates(&mut self, ctx: &Ctx) {
        let Some(Dialog::SortPhotos(s)) = self.dialogs.up_mut() else {
            return;
        };
        let changed = sortbox::choice(&s.form).changed;
        let state = &mut s.read[usize::from(changed)];
        if !matches!(state, Read::Not) {
            return;
        }
        *state = Read::Reading;
        let (dir, picked, stop) = (s.dir.clone(), s.picked.clone(), s.stop.clone());
        let globs = self.globs.clone();
        self.spawn_read_job(ctx, move || {
            let read = read(&dir, picked, changed, globs, &stop);
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| match read {
                Some(read) => ex.sort_dates_read(&stop, changed, read, ctx),
                None => Reply::none(),
            })
        });
    }

    /// The dates of the dialog `stop` belongs to; one closed meanwhile takes none.
    fn sort_dates_read(
        &mut self,
        stop: &Arc<AtomicBool>,
        changed: bool,
        read: io::Result<(Vec<Photo>, Beside)>,
        ctx: &mut Ctx,
    ) -> Reply {
        let Some(Dialog::SortPhotos(s)) = self.dialogs.up_mut() else {
            return Reply::none();
        };
        if !Arc::ptr_eq(&s.stop, stop) {
            return Reply::none();
        }
        match read {
            Ok(read) => {
                s.read[usize::from(changed)] = Read::Done(Box::new(read));
                s.replan();
                Reply::redraw_all()
            }
            Err(e) => {
                self.take_up();
                self.message_box(&title(), reprisekit::ioerr::why(&e), ctx)
            }
        }
    }

    /// What the dialog's form answered.
    pub(crate) fn sort_photos_answered(&mut self, out: form::Event, ctx: &mut Ctx) -> Reply {
        let Some(Dialog::SortPhotos(s)) = self.dialogs.up_mut() else {
            return Reply::none();
        };
        match out {
            form::Event::Changed(id) if id != sortbox::FOLDERS => {
                s.replan();
                self.read_sort_dates(ctx);
                Reply::redraw()
            }
            form::Event::Cancel | form::Event::Pressed(sortbox::CANCEL) => self.dismiss_up(ctx),
            form::Event::Default | form::Event::Pressed(sortbox::OK) => {
                let moves = s.plan().map(|plan| plan.moves).unwrap_or_default();
                if moves.is_empty() {
                    return Reply::none();
                }
                let (choice, dir) = (sortbox::choice(&s.form), s.dir.clone());
                let kept = &mut self.settings;
                let mut now = (choice.by_month, !choice.along, choice.changed);
                let last = (
                    kept.sort_photos_by_month,
                    kept.sort_photos_alone,
                    kept.sort_photos_by_change,
                );
                // Without photos there was no other date to choose.
                if !s.photos {
                    now.2 = last.2;
                }
                self.settings_dirty |= now != last;
                (
                    kept.sort_photos_by_month,
                    kept.sort_photos_alone,
                    kept.sort_photos_by_change,
                ) = now;
                self.take_up();
                let at = dir.clone();
                let check = move || -> JobDone {
                    let found = clashes(&dir, &moves);
                    let sources = moves.iter().map(|m| (m.path.as_path(), DropOp::Move));
                    let found = Clashes::read(found, sources, |i| dir.join(&moves[i].folder));
                    Box::new(move |ex, ctx| ex.sort_photos(dir, moves, found, ctx))
                };
                let sorting = self.check_put(&at, &title(), check, ctx);
                Reply::redraw_all().and(sorting)
            }
            form::Event::None => Reply::none(),
            _ => Reply::redraw(),
        }
    }

    fn sort_photos(
        &mut self,
        dir: PathBuf,
        moves: Vec<Move>,
        found: Clashes,
        ctx: &mut Ctx,
    ) -> Reply {
        let along = moves.iter().map(|m| m.with.is_some()).collect();
        let asker = Asker::new(found.found).together(along).losing(found.gone);
        let items = moves
            .into_iter()
            .map(|m| PutItem {
                display_name: crate::fileops::file_label(&m.path),
                src: m.path,
                is_app: false,
                tell: None,
                op: DropOp::Move,
                shortcut: Box::new(|_| None),
                replace: None,
                sub: Some(m.folder),
                with: m.with.map(With::Photo),
            })
            .collect();
        let pending = Pending::Put(PendingPut::sorting(items, dir, found.bins));
        self.ask_replace(pending, asker, ctx)
    }
}

/// Whether `it` is a file of `dir` that a sort by some date moves: links, launchers, trusted or not,
/// and hidden files stay.
fn sorts(it: &Item, dir: &Path) -> bool {
    let launcher = it.shortcut.is_some() || is_launcher(&it.path);
    let stays = it.is_dir || it.is_link || it.hidden || launcher;
    !stays && it.path.parent() == Some(dir)
}

/// Whether `it` is a photo or film, whose date is read.
pub(crate) fn dated(it: &Item) -> bool {
    !it.is_dir && pictured(&it.path, it.mime.as_deref()).contains(&true)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::commands::Command;
    use crate::tests::{test_ctx, test_explorer, wake_until};
    use reprisefs::jobs::{Apart, PutEvent, PutJob};
    use reprisekit::controls::form::Control;
    use reprisekit::controls::replacebox;
    use std::collections::BTreeMap;

    /// A JPEG of no picture whose Exif says it was taken at `date`.
    pub(crate) fn photo(date: &str) -> Vec<u8> {
        let tiff = [
            &b"MM\0*\0\0\0\x08\0\x01\x87\x69\0\x04\0\0\0\x01\0\0\0\x1a\0\0\0\0"[..],
            b"\0\x01\x90\x03\0\x02\0\0\0\x14\0\0\0\x2c\0\0\0\0",
            date.as_bytes(),
            b"\0",
        ]
        .concat();
        let seg = reprisefs::orient::exif_app1(&tiff).unwrap();
        reprisefs::orient::with_segment(&[0xff, 0xd8, 0xff, 0xda, 0, 2], &seg).unwrap()
    }

    /// A film of no pictures, `seconds` long, taken at `unix`.
    pub(crate) fn film(unix: i64, seconds: u32) -> Vec<u8> {
        let boxed = |kind: &[u8], body: &[u8]| {
            [&(body.len() as u32 + 8).to_be_bytes()[..], kind, body].concat()
        };
        let at = ((unix + 2_082_844_800) as u32).to_be_bytes();
        let numbers = [at, at, 1u32.to_be_bytes(), seconds.to_be_bytes()].concat();
        let mvhd = boxed(b"mvhd", &[&[0; 4][..], &numbers, &[0; 80]].concat());
        [boxed(b"ftyp", b"qt  "), boxed(b"moov", &mvhd)].concat()
    }

    /// Two photos of 2024, one of 2023, one without a date, a link to a photo and a text file.
    pub(crate) fn folder(ctx: &mut Ctx) -> (tempfile::TempDir, Explorer) {
        let t = tempfile::tempdir().unwrap();
        let at = |n: &str| t.path().join(n);
        std::fs::write(at("a.jpg"), photo("2024:07:15 20:05:00")).unwrap();
        std::fs::write(at("b.jpg"), photo("2024:12:31 23:59:59")).unwrap();
        std::fs::write(at("c.jpg"), photo("2023:01:01 00:00:00")).unwrap();
        std::fs::write(at("undated.jpg"), [0xff, 0xd8, 0xff, 0xda, 0, 2]).unwrap();
        std::fs::write(at("notes.txt"), "notes").unwrap();
        changed_in(&at("notes.txt"), 2021);
        std::os::unix::fs::symlink(at("a.jpg"), at("link.jpg")).unwrap();
        let ex = opened(t.path(), ctx);
        (t, ex)
    }

    /// Dates the file at `path` in the middle of `year`.
    fn changed_in(path: &Path, year: u64) {
        let when =
            std::time::UNIX_EPOCH + Duration::from_secs((year - 1970) * 31_557_600 + 15_000_000);
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(when).unwrap();
    }

    const BY_YEAR: sortbox::Choice = sortbox::Choice {
        changed: false,
        by_month: false,
        along: true,
    };

    /// The dialog's form set to `choice`, as clicks on `id` leave it.
    fn choose(ex: &mut Explorer, choice: sortbox::Choice, id: &'static str, ctx: &mut Ctx) {
        if let Some(Dialog::SortPhotos(s)) = ex.dialogs.up_mut() {
            s.form = sortbox::form(choice, true);
        }
        ex.dialog_outcome(form::Event::Changed(id), ctx);
    }

    pub(crate) fn opened(dir: &Path, ctx: &mut Ctx) -> Explorer {
        let mut ex = test_explorer(Place::Folder(dir.into()), ctx);
        ex.globs = Arc::new(MimeDb::parse([
            "50:image/jpeg:*.jpg\n50:video/x-matroska:*.mkv\n50:text/plain:*.txt\n",
        ]));
        ex.globs_landed = true;
        for it in &mut ex.items {
            let mime = match it.name.ends_with(".jpg") {
                true => "image/jpeg",
                false => "text/plain",
            };
            it.mime = Some(mime.into());
        }
        ex
    }

    fn pick(ex: &mut Explorer, names: &[&str]) {
        ex.sv.selection.set = (0..ex.items.len())
            .filter(|&i| names.contains(&ex.items[i].name.as_str()))
            .collect();
    }

    /// The dialog's rows once `cmd` has read the photos' dates; it is cancelled then.
    fn sorted_by(ex: &mut Explorer, cmd: Command, ctx: &mut Ctx) -> Vec<String> {
        ex.run(cmd, ctx);
        wake_until(ex, ctx, |ex| shown(ex).is_some_and(|r| !r.is_empty()));
        let rows = shown(ex).unwrap();
        ex.dialog_outcome(form::Event::Cancel, ctx);
        rows
    }

    fn shown(ex: &Explorer) -> Option<Vec<String>> {
        let Some(Dialog::SortPhotos(s)) = ex.dialog() else {
            return None;
        };
        let list = s.form.items.iter().find(|i| i.id == sortbox::FOLDERS)?;
        let Control::ListBox { list, .. } = &list.control else {
            return None;
        };
        let rows = list.items.iter().zip(&list.detail);
        Some(rows.map(|(n, d)| format!("{n}: {d}")).collect())
    }

    /// Whether a label of the dialog reads `text`.
    fn says(ex: &Explorer, text: &str) -> bool {
        let Some(Dialog::SortPhotos(s)) = ex.dialog() else {
            return false;
        };
        let mut labels = s.form.items.iter().map(|i| &i.control);
        labels.any(|c| matches!(c, Control::Label { text: t, .. } if t == text))
    }

    pub(crate) fn listed(dir: &Path) -> Vec<String> {
        let mut out: Vec<String> = (std::fs::read_dir(dir).unwrap())
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        out.sort();
        out
    }

    const UNDATED: &str = "undated.jpg: no date, stays";
    const BEFORE: [&str; 6] = [
        "a.jpg",
        "b.jpg",
        "c.jpg",
        "link.jpg",
        "notes.txt",
        "undated.jpg",
    ];

    #[test]
    fn the_folders_photos_move_into_a_folder_a_month_and_one_undo_takes_folders_and_moves_back() {
        let mut ctx = test_ctx();
        let (t, mut ex) = folder(&mut ctx);
        assert!(ex.offers_sort_photos_here());
        ex.run(Command::SortPhotosHere, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            shown(ex).is_some_and(|r| !r.is_empty())
        });
        assert_eq!(
            shown(&ex).unwrap(),
            ["2023: 1 file", "2024: 2 files", UNDATED]
        );
        let by_month = sortbox::Choice {
            by_month: true,
            ..BY_YEAR
        };
        choose(&mut ex, by_month, sortbox::MONTH, &mut ctx);
        assert_eq!(
            shown(&ex).unwrap(),
            [
                "2023-01: 1 file",
                "2024-07: 1 file",
                "2024-12: 1 file",
                UNDATED
            ]
        );
        assert_eq!(listed(t.path()), BEFORE, "nothing moves before Sort");
        ex.dialog_outcome(form::Event::Default, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            ex.undo == Some(reprisefs::undo::Label::Sort)
        });
        assert_eq!(
            listed(t.path()),
            [
                "2023-01",
                "2024-07",
                "2024-12",
                "link.jpg",
                "notes.txt",
                "undated.jpg"
            ]
        );
        assert_eq!(listed(&t.path().join("2024-12")), ["b.jpg"]);
        std::fs::write(t.path().join("2024-07/kept.txt"), "kept").unwrap();
        ex.run(Command::Undo, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_none() && !ex.busy());
        let mut after = vec!["2024-07"];
        after.extend(BEFORE);
        assert_eq!(listed(t.path()), after, "a folder used since stays");
        assert_eq!(listed(&t.path().join("2024-07")), ["kept.txt"]);
        assert!(ex.dialog().is_none(), "and says nothing");
    }

    #[test]
    fn a_rename_reads_only_the_films_of_the_picked_and_one_it_cannot_read_stays_behind() {
        let t = tempfile::tempdir().unwrap();
        let at = |n: &str| t.path().join(n);
        for n in ["a.jpg", "b.jpg", "c.jpg"] {
            std::fs::write(at(n), "").unwrap();
            std::fs::write(at(n).with_extension("mov"), film(1_600_000_000, 3)).unwrap();
        }
        let globs = Arc::new(MimeDb::parse([
            "50:image/jpeg:*.jpg\n50:video/quicktime:*.mov\n",
        ]));
        let picked = [at("a.jpg"), at("b.jpg.xmp")];
        let of = stems(picked.iter().map(PathBuf::as_path));
        let stop = Arc::new(AtomicBool::new(false));
        let read = folders([t.path().to_path_buf()].into(), &of, &globs, &stop);
        let live = &read.unwrap().unwrap()[0].beside.live;
        let of_picked = ["a.mov", "b.mov"].map(OsString::from);
        assert_eq!(*live, of_picked.into());

        let films = || (0..5).map(|n| OsString::from(format!("{n}.mov")));
        let read = |bad: &'static [&str]| {
            move |film: &OsStr| match bad.iter().any(|b| film == *b) {
                true => Err(io::ErrorKind::TimedOut.into()),
                false => Ok(Some(3)),
            }
        };
        let of = |unread, bad| live_of(films(), unread, &stop, read(bad));
        let once = &["1.mov", "3.mov"];
        assert_eq!(of(Unread::Alone, once), Some(3));
        assert_eq!(of(Unread::Alone, &["1.mov", "2.mov"]), Some(1));
        assert_eq!(of(Unread::Fails, once), None);
    }

    fn live_of(
        films: impl Iterator<Item = OsString>,
        unread: Unread,
        stop: &AtomicBool,
        read: impl Fn(&OsStr) -> io::Result<Option<u64>>,
    ) -> Option<usize> {
        let live = super::live(films, unread, stop, read).unwrap();
        live.ok().map(|l| l.len())
    }

    #[test]
    fn a_picked_copy_of_a_photo_leaves_the_raw_file_with_the_photo() {
        let mut ctx = test_ctx();
        let files = ["a.jpg", "a.nef", "a.png", "b.nef", "b.png"];
        let (t, mut ex) = sorted((&files, &[], &["a.png", "b.png"]), &mut ctx);
        ends(&mut ex, &mut ctx);
        assert_eq!(listed(t.path()), ["2024", "a.jpg", "a.nef"]);
        let sorted = ["a.png", "b.nef", "b.png"];
        assert_eq!(listed(&t.path().join("2024")), sorted);
    }

    #[test]
    fn a_name_taken_in_its_folder_asks_and_keep_both_numbers_it() {
        let mut ctx = test_ctx();
        let (t, mut ex) = folder(&mut ctx);
        std::fs::create_dir(t.path().join("2024")).unwrap();
        std::fs::write(t.path().join("2024/b.jpg"), "other").unwrap();
        pick(&mut ex, &["a.jpg", "b.jpg"]);
        assert!(ex.offers_sort_photos());
        ex.run(Command::SortPhotos, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            shown(ex).is_some_and(|r| !r.is_empty())
        });
        assert_eq!(shown(&ex).unwrap(), ["2024: 2 files"], "the picked ones");
        ex.dialog_outcome(form::Event::Default, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            matches!(ex.dialog(), Some(Dialog::Replace(_)))
        });
        let Some(Dialog::Replace(ask)) = ex.dialog() else {
            unreachable!("waited for above");
        };
        assert_eq!(ask.fields.folder.as_deref(), Some("2024"));
        assert!(
            t.path().join("a.jpg").exists(),
            "nothing moves before the answer"
        );
        ex.dialog_outcome(form::Event::Pressed(replacebox::KEEP_BOTH), &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            ex.undo == Some(reprisefs::undo::Label::Sort)
        });
        let names = listed(&t.path().join("2024"));
        assert_eq!(names, ["a.jpg", "b (2).jpg", "b.jpg"]);
        let there = std::fs::read(t.path().join("2024/b.jpg")).unwrap();
        assert_eq!(there, b"other");
        ex.run(Command::Undo, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_none() && !ex.busy());
        assert_eq!(
            listed(&t.path().join("2024")),
            ["b.jpg"],
            "a folder there before stays"
        );
    }

    #[test]
    fn photos_picked_with_other_files_sort_and_a_lone_pick_leaves_the_sort_to_the_folder() {
        let mut ctx = test_ctx();
        let (_t, mut ex) = folder(&mut ctx);
        let mut sorted = |names: &[&str], focus| {
            ex.focus = focus;
            pick(&mut ex, names);
            let offered = ex.offers_sort_photos();
            (
                offered,
                sorted_by(&mut ex, Command::SortPhotosHere, &mut ctx),
            )
        };
        let all = ["2023: 1 file", "2024: 2 files", UNDATED]
            .map(String::from)
            .to_vec();
        let (view, tree) = (crate::Focus::View, crate::Focus::Tree);
        let mixed = ["b.jpg", "link.jpg", "notes.txt"];
        assert_eq!(sorted(&mixed, view), (true, vec!["2024: 1 file".into()]));
        assert_eq!(sorted(&mixed, tree).1, all, "the tree has the keyboard");
        assert_eq!(
            sorted(&["link.jpg", "notes.txt"], view),
            (false, vec!["2021: 1 file".into()]),
            "by the date of change"
        );
        assert_eq!(sorted(&["b.jpg"], view), (false, all));
        for (picked, whole) in [(&mixed[..], false), (&["b.jpg"], true), (&[], true)] {
            pick(&mut ex, picked);
            ex.run(Command::SortPhotosHere, &mut ctx);
            for _ in ["being read", "read"] {
                let all = "All photos and films of this folder go into these &folders:";
                assert_eq!(says(&ex, all), whole, "{picked:?}");
                wake_until(&mut ex, &mut ctx, |ex| {
                    shown(ex).is_some_and(|r| !r.is_empty())
                });
            }
            ex.dialog_outcome(form::Event::Cancel, &mut ctx);
        }
    }

    #[test]
    fn launchers_and_unfinished_downloads_stay_picked_or_not() {
        let mut ctx = test_ctx();
        let t = tempfile::tempdir().unwrap();
        for n in ["a.pdf", "b.pdf", "c.mkv", "c.mkv.part", "mail.desktop"] {
            std::fs::write(t.path().join(n), n).unwrap();
            changed_in(&t.path().join(n), 2020);
        }
        let mut ex = opened(t.path(), &mut ctx);
        assert!(ex.items.iter().all(|it| it.shortcut.is_none()));
        for picked in [&["a.pdf", "b.pdf", "c.mkv.part", "mail.desktop"][..], &[]] {
            pick(&mut ex, picked);
            ex.run(Command::SortPhotosHere, &mut ctx);
            wake_until(&mut ex, &mut ctx, |ex| {
                shown(ex).is_some_and(|r| !r.is_empty())
            });
            assert_eq!(shown(&ex).unwrap(), ["2020: 2 files"], "{picked:?}");
            assert!(says(&ex, "1 download is not finished. It stays."));
            ex.dialog_outcome(form::Event::Cancel, &mut ctx);
        }
    }

    #[test]
    fn a_photo_that_is_coming_down_is_not_sorted_by_the_date_in_its_name() {
        let mut ctx = test_ctx();
        let t = tempfile::tempdir().unwrap();
        let name = "IMG_20230501_120010.jpg";
        for n in [name, &format!("{name}.part"), "IMG_20220501_120010.jpg"] {
            std::fs::write(t.path().join(n), "").unwrap();
        }
        let mut ex = opened(t.path(), &mut ctx);
        assert_eq!(
            sorted_by(&mut ex, Command::SortPhotosHere, &mut ctx),
            [
                "2022: 1 file".to_string(),
                format!("{name}: no date, stays")
            ]
        );
    }

    #[test]
    fn the_documents_folder_offers_the_sort_and_a_raw_file_without_a_type_is_a_photo() {
        let mut ctx = test_ctx();
        let (_t, mut ex) = folder(&mut ctx);
        let docs = Place::Documents.path().expect("a Documents folder");
        for it in &mut ex.items {
            it.path = docs.join(&it.name);
        }
        ex.place = Place::Documents;
        assert!(ex.offers_sort_files_here() && ex.offers_sort_photos_here());
        assert!(matches!(ex.files_here(), Some(Files::In(dir)) if dir == docs));
        pick(&mut ex, &["a.jpg", "notes.txt"]);
        let picked = [("a.jpg", true), ("notes.txt", false)].map(|(n, p)| (docs.join(n), p));
        match ex.files_here() {
            Some(Files::Picked(dir, files)) => {
                assert_eq!((dir, files), (docs.clone(), picked.into()))
            }
            _ => panic!("some are picked"),
        }
        ex.items.retain(|it| it.name == "notes.txt");
        assert!(!ex.offers_sort_photos_here());
        ex.items[0].path = docs.join("a.gpr");
        ex.items[0].mime = None;
        assert!(ex.offers_sort_photos_here());
        ex.place = Place::Home;
        assert!(!ex.offers_sort_files_here());
    }

    #[test]
    fn with_a_folder_picked_its_own_menu_sorts_it_and_the_others_the_folder_shown() {
        let mut ctx = test_ctx();
        let (t, _) = folder(&mut ctx);
        let holiday = t.path().join("Holiday");
        std::fs::create_dir(&holiday).unwrap();
        std::fs::write(holiday.join("d.jpg"), photo("2022:08:01 12:00:00")).unwrap();
        let mut ex = opened(t.path(), &mut ctx);
        ex.roots.pictures = vec![t.path().into()];
        pick(&mut ex, &["Holiday"]);
        assert!(ex.offers_sort_photos() && ex.offers_sort_photos_here());
        assert_eq!(
            sorted_by(&mut ex, Command::SortPhotos, &mut ctx),
            ["2022: 1 file"]
        );
        assert_eq!(
            sorted_by(&mut ex, Command::SortPhotosHere, &mut ctx),
            ["2023: 1 file", "2024: 2 files", UNDATED]
        );
    }

    #[test]
    fn a_searchs_results_offer_no_sort() {
        let mut ctx = test_ctx();
        let (_t, mut ex) = folder(&mut ctx);
        ex.search_run = |q, _| Some(vec![q.root.join("a.jpg"), q.root.join("b.jpg")]);
        ex.search_in_place("jpg".into(), &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
        assert_eq!(ex.items.len(), 2);
        for it in &mut ex.items {
            it.mime = Some("image/jpeg".into());
        }
        pick(&mut ex, &["a.jpg", "b.jpg"]);
        assert!(!ex.offers_sort_photos() && !ex.offers_sort_photos_here());
        for cmd in [Command::SortPhotos, Command::SortPhotosHere] {
            ex.run(cmd, &mut ctx);
            assert!(ex.dialog().is_none());
        }
    }

    #[test]
    fn a_folder_the_search_field_narrows_sorts_only_the_photos_picked() {
        let mut ctx = test_ctx();
        let (_t, mut ex) = folder(&mut ctx);
        ex.narrow.applied = "a".into();
        assert!(!ex.offers_sort_photos_here());
        ex.run(Command::SortPhotosHere, &mut ctx);
        assert!(ex.dialog().is_none(), "nothing is picked");
        pick(&mut ex, &["b.jpg", "c.jpg"]);
        assert!(ex.offers_sort_photos());
        assert_eq!(
            sorted_by(&mut ex, Command::SortPhotos, &mut ctx),
            ["2023: 1 file", "2024: 1 file"]
        );
    }

    #[test]
    fn the_dialog_opens_on_the_choice_last_sorted_by() {
        let mut ctx = test_ctx();
        let (_t, mut ex) = folder(&mut ctx);
        let mut by_month_then = |out| {
            ex.run(Command::SortPhotosHere, &mut ctx);
            wake_until(&mut ex, &mut ctx, |ex| {
                shown(ex).is_some_and(|r| !r.is_empty())
            });
            let Some(Dialog::SortPhotos(s)) = ex.dialogs.up_mut() else {
                panic!("the dialog is up");
            };
            let opened = sortbox::choice(&s.form);
            let choice = sortbox::Choice {
                by_month: true,
                along: false,
                ..BY_YEAR
            };
            s.form = sortbox::form(choice, true);
            ex.dialog_outcome(out, &mut ctx);
            wake_until(&mut ex, &mut ctx, |ex| !ex.busy());
            (opened, ex.settings_dirty)
        };
        assert_eq!(by_month_then(form::Event::Cancel), (BY_YEAR, false));
        assert_eq!(by_month_then(form::Event::Default), (BY_YEAR, true));
        ex.run(Command::Undo, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_none() && !ex.busy());
        ex.run(Command::SortPhotosHere, &mut ctx);
        let Some(Dialog::SortPhotos(s)) = ex.dialog() else {
            panic!("the dialog is up");
        };
        let choice = sortbox::choice(&s.form);
        assert!(choice.by_month && !choice.along);
    }

    #[test]
    fn a_folder_without_photos_sorts_by_the_date_of_change_and_one_undo_brings_all_back() {
        let mut ctx = test_ctx();
        let t = tempfile::tempdir().unwrap();
        let files = [("a.pdf", 2020), ("a.xmp", 2021), ("b.pdf", 2021)];
        let stay = [("mail.desktop", 2020), (".b.pdf", 2020)];
        for (n, year) in files.iter().chain(&stay) {
            std::fs::write(t.path().join(n), *n).unwrap();
            changed_in(&t.path().join(n), *year);
        }
        std::os::unix::fs::symlink("a.pdf", t.path().join("link.pdf")).unwrap();
        let before = listed(t.path());
        let mut ex = opened(t.path(), &mut ctx);
        assert!(ex.offers_sort_files_here() && !ex.offers_sort_photos_here());
        ex.run(Command::SortPhotosHere, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            shown(ex).is_some_and(|r| !r.is_empty())
        });
        assert_eq!(shown(&ex).unwrap(), ["2020: 2 files", "2021: 1 file"]);
        let all = "All files of this folder go into these &folders:";
        assert!(says(&ex, all) && says(&ex, "1 file goes along with the one it belongs to."));
        ex.dialog_outcome(form::Event::Default, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            ex.undo == Some(reprisefs::undo::Label::Sort)
        });
        assert_eq!(
            listed(t.path()),
            [".b.pdf", "2020", "2021", "link.pdf", "mail.desktop"]
        );
        assert_eq!(listed(&t.path().join("2020")), ["a.pdf", "a.xmp"]);
        assert!(!ex.settings_dirty, "a folder of photos opens as before");
        ex.run(Command::Undo, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_none() && !ex.busy());
        assert_eq!(listed(t.path()), before);
    }

    #[test]
    fn another_date_is_read_once_it_is_chosen_and_sorts_every_file_with_a_photos_own() {
        let mut ctx = test_ctx();
        let (t, mut ex) = folder(&mut ctx);
        for n in ["a.jpg", "b.jpg", "c.jpg", "undated.jpg"] {
            changed_in(&t.path().join(n), 2022);
        }
        std::fs::write(t.path().join("a.xmp"), "edits").unwrap();
        changed_in(&t.path().join("a.xmp"), 2019);
        ex.run(Command::SortPhotosHere, &mut ctx);
        let filled = |ex: &Explorer| shown(ex).is_some_and(|r| !r.is_empty());
        wake_until(&mut ex, &mut ctx, filled);
        let taken = ["2023: 1 file", "2024: 3 files", UNDATED];
        assert_eq!(shown(&ex).unwrap(), taken);
        let by_change = sortbox::Choice {
            changed: true,
            ..BY_YEAR
        };
        choose(&mut ex, by_change, sortbox::CHANGED, &mut ctx);
        assert_eq!(shown(&ex).unwrap(), [""; 0], "being read");
        ex.dialog_outcome(form::Event::Default, &mut ctx);
        assert!(ex.dialog().is_some(), "nothing to sort yet");
        wake_until(&mut ex, &mut ctx, filled);
        assert_eq!(shown(&ex).unwrap(), ["2021: 1 file", "2022: 5 files"]);
        choose(&mut ex, BY_YEAR, sortbox::TAKEN, &mut ctx);
        assert_eq!(shown(&ex).unwrap(), taken, "read before");
        choose(&mut ex, by_change, sortbox::CHANGED, &mut ctx);
        ex.dialog_outcome(form::Event::Default, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            ex.undo == Some(reprisefs::undo::Label::Sort)
        });
        assert_eq!(listed(t.path()), ["2021", "2022", "link.jpg"]);
        assert!(ex.settings.sort_photos_by_change);
    }

    #[test]
    fn a_file_with_a_folders_name_keeps_its_photos_here_and_the_dialog_says_so() {
        let mut ctx = test_ctx();
        let (t, mut ex) = folder(&mut ctx);
        std::fs::write(t.path().join("2024"), "a file").unwrap();
        for edits in ["a.xmp", "c.xmp"] {
            std::fs::write(t.path().join(edits), "edits").unwrap();
        }
        ex.run(Command::SortPhotosHere, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            shown(ex).is_some_and(|r| !r.is_empty())
        });
        assert_eq!(
            shown(&ex).unwrap(),
            ["2023: 2 files", "2024: 2 stay, name in use", UNDATED]
        );
        ex.dialog_outcome(form::Event::Default, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            ex.undo == Some(reprisefs::undo::Label::Sort)
        });
        assert_eq!(listed(&t.path().join("2023")), ["c.jpg", "c.xmp"]);
        assert!(t.path().join("a.jpg").exists() && t.path().join("a.xmp").exists());
    }

    /// Sorts a folder of `files`, photos of 2024 and others holding their own name, into one whose
    /// `2024` holds `taken`, up to the first question or the end: all of them, or those `picked`.
    fn sorted(
        (files, taken, picked): (&[&str], &[&str], &[&str]),
        ctx: &mut Ctx,
    ) -> (tempfile::TempDir, Explorer) {
        let t = tempfile::tempdir().unwrap();
        for n in files {
            let photo = photo("2024:07:15 20:05:00");
            let is_photo = [".jpg", ".JPG", ".png"].iter().any(|e| n.ends_with(e));
            let held = if is_photo { photo } else { n.as_bytes().into() };
            std::fs::write(t.path().join(n), held).unwrap();
        }
        std::fs::create_dir(t.path().join("2024")).unwrap();
        for n in taken {
            std::fs::write(t.path().join("2024").join(n), "other").unwrap();
        }
        let mut ex = opened(t.path(), ctx);
        ex.globs = Arc::new(MimeDb::parse([
            "50:image/jpeg:*.jpg\n50:image/png:*.png\n50:image/x-nikon-nef:*.nef\n",
        ]));
        for it in &mut ex.items {
            it.mime = Some("image/jpeg".into());
        }
        pick(&mut ex, picked);
        ex.run(Command::SortPhotosHere, ctx);
        wake_until(&mut ex, ctx, |ex| shown(ex).is_some_and(|r| !r.is_empty()));
        ex.dialog_outcome(form::Event::Default, ctx);
        wake_until(&mut ex, ctx, |ex| match ex.dialog() {
            Some(Dialog::SortPhotos(_)) => false,
            dialog => dialog.is_some() || !ex.busy(),
        });
        (t, ex)
    }

    /// What each file of `dir` and of its `2024` holds.
    fn held(dir: &Path) -> BTreeMap<String, Vec<u8>> {
        let mut out = BTreeMap::new();
        for (at, prefix) in [(dir.to_path_buf(), ""), (dir.join("2024"), "2024/")] {
            let names = listed(&at).into_iter().filter(|n| n != "2024");
            out.extend(names.map(|n| {
                let bytes = std::fs::read(at.join(&n)).unwrap();
                (format!("{prefix}{n}"), bytes)
            }));
        }
        out
    }

    /// The replace question's name, how many other files it is for and how many of those are there.
    fn question(ex: &Explorer) -> Option<(String, (usize, usize))> {
        match ex.dialog() {
            Some(Dialog::Replace(r)) => {
                let others = &r.fields.others;
                Some((r.fields.name.clone(), (others.count, others.taken)))
            }
            _ => None,
        }
    }

    /// The other files the replace question says it would put over different ones.
    fn differing(ex: &Explorer) -> &[String] {
        match ex.dialog() {
            Some(Dialog::Replace(r)) => &r.fields.others.differ,
            _ => &[],
        }
    }

    fn ends(ex: &mut Explorer, ctx: &mut Ctx) {
        ex.finish_puts(ctx);
        wake_until(ex, ctx, |ex| !ex.busy());
    }

    /// Undo and Redo of the sort in `ex`: the first gives `before` back, the second `after`.
    fn undone_and_redone(
        ex: &mut Explorer,
        dir: &Path,
        [before, after]: [&BTreeMap<String, Vec<u8>>; 2],
        ctx: &mut Ctx,
    ) {
        for (cmd, want) in [
            (Command::Undo, before),
            (Command::Redo, after),
            (Command::Undo, before),
        ] {
            ex.run(cmd.clone(), ctx);
            wake_until(ex, ctx, |ex| !ex.busy());
            assert!(ex.dialog().is_none(), "{cmd:?}");
            assert_eq!(&held(dir), want, "{cmd:?}");
        }
    }

    #[test]
    fn keep_both_gives_a_photo_and_its_files_one_number_and_undo_their_own_names() {
        let raw = ["DSC_1.JPG", "DSC_1.NEF"];
        let edited = ["a.jpg", "a.jpg.xmp", "a.nef", "a.nef.xmp"];
        for (files, taken, asks, number, alone) in [
            // Only the raw file's name is taken: `DSC_1.jpg` is another.
            (
                &raw[..],
                &["DSC_1.jpg", "DSC_1.NEF"][..],
                ("DSC_1.NEF", (1, 0)),
                ("DSC_1", 2),
                None,
            ),
            // 2 is free for the photo alone.
            (
                &edited,
                &["a.jpg", "a (2).nef"],
                ("a.jpg", (3, 0)),
                ("a", 3),
                None,
            ),
            // Two photos with one raw file: it goes with the first.
            (
                &["a.jpg", "a.nef", "a.png"],
                &["a.jpg", "a.nef"],
                ("a.jpg", (1, 1)),
                ("a", 2),
                Some("a.png"),
            ),
        ] {
            let mut ctx = test_ctx();
            let (t, mut ex) = sorted((files, taken, &[]), &mut ctx);
            assert_eq!(question(&ex), Some((asks.0.into(), asks.1)));
            let before = held(t.path());
            ex.dialog_outcome(form::Event::Pressed(replacebox::KEEP_BOTH), &mut ctx);
            ends(&mut ex, &mut ctx);
            assert!(ex.dialog().is_none(), "asked once");
            let mut after = before.clone();
            for n in files {
                let bytes = after.remove(*n).unwrap();
                let end = n.strip_prefix(number.0).unwrap();
                let name = match Some(*n) == alone {
                    true => format!("2024/{n}"),
                    false => format!("2024/{} ({}){end}", number.0, number.1),
                };
                after.insert(name, bytes);
            }
            assert_eq!(held(t.path()), after);
            undone_and_redone(&mut ex, t.path(), [&before, &after], &mut ctx);
        }
    }

    #[test]
    fn skip_and_yes_are_for_a_photo_and_its_files_alike() {
        let _turn = reprisebus::mutex::lock(&crate::tests::TRASH_ENV);
        let files = ["DSC_1.JPG", "DSC_1.NEF", "b.jpg", "b.xmp"];
        for (button, moved) in [
            (replacebox::NO, &["b.jpg", "b.xmp"][..]),
            (replacebox::YES, &files),
        ] {
            let mut ctx = test_ctx();
            let (t, mut ex) = sorted((&files, &["DSC_1.jpg", "DSC_1.NEF"], &[]), &mut ctx);
            assert_eq!(question(&ex), Some(("DSC_1.NEF".into(), (1, 0))));
            let before = held(t.path());
            ex.dialog_outcome(form::Event::Pressed(button), &mut ctx);
            ends(&mut ex, &mut ctx);
            assert!(ex.dialog().is_none(), "asked once");
            let mut after = before.clone();
            for n in moved {
                let bytes = after.remove(*n).unwrap();
                after.insert(format!("2024/{n}"), bytes);
            }
            assert_eq!(held(t.path()), after);
            undone_and_redone(&mut ex, t.path(), [&before, &after], &mut ctx);
        }
    }

    /// `2024` holds a file of each name of `b`, and those of `same` with the same contents. Asked
    /// with and without the check for the same contents, which finds that not all of them are.
    #[test]
    fn a_photo_there_already_is_asked_about_by_the_file_that_differs() {
        let files = ["a.jpg", "b.jpg", "b.nef", "b.xmp"];
        for (same, name, differ) in [
            (&["b.jpg", "b.xmp"][..], "b.nef", &[][..]),
            (&["b.jpg"], "b.nef", &["b.xmp"]),
            (&["b.nef"], "b.jpg", &["b.xmp"]),
            (&[], "b.jpg", &["b.nef", "b.xmp"]),
        ] {
            for skips in [false, true] {
                let mut ctx = test_ctx();
                let (t, mut ex) = sorted((&files, &files, &[]), &mut ctx);
                for n in same {
                    std::fs::copy(t.path().join(n), t.path().join("2024").join(n)).unwrap();
                }
                let before = held(t.path());
                assert_eq!(question(&ex), Some(("a.jpg".into(), (0, 0))));
                if skips {
                    ex.dialog_outcome(form::Event::Changed(replacebox::SAME), &mut ctx);
                }
                ex.dialog_outcome(form::Event::Pressed(replacebox::KEEP_BOTH), &mut ctx);
                let b = Some((name.to_string(), (2, 2)));
                wake_until(&mut ex, &mut ctx, |ex| question(ex) == b);
                assert_eq!(differing(&ex), differ);
                ex.dialog_outcome(form::Event::Pressed(replacebox::KEEP_BOTH), &mut ctx);
                ends(&mut ex, &mut ctx);
                let mut after = before.clone();
                for n in files {
                    let bytes = after.remove(n).unwrap();
                    after.insert(format!("2024/{}", n.replace('.', " (2).")), bytes);
                }
                assert_eq!(held(t.path()), after);
                undone_and_redone(&mut ex, t.path(), [&before, &after], &mut ctx);
            }
        }
    }

    /// The box for a photo with files comes up by itself once they are compared, and an Enter typed
    /// just then cancels; a box that is up at once, or one about a lone file, has its Yes.
    #[test]
    fn a_question_about_a_photo_that_took_a_while_has_the_focus_on_cancel() {
        let files = ["a.jpg", "b.jpg", "b.nef", "c.jpg"];
        for (late, focus) in [(true, Some(replacebox::CANCEL)), (false, None)] {
            let mut ctx = test_ctx();
            let (t, mut ex) = sorted((&files, &files, &[]), &mut ctx);
            let before = held(t.path());
            let gate = Arc::new(std::sync::RwLock::new(()));
            let mut focused = Vec::new();
            for next in ["b.jpg", "c.jpg"] {
                let shut = gate.write().unwrap();
                ex.held = late.then(|| gate.clone());
                ex.dialog_outcome(form::Event::Pressed(replacebox::YES), &mut ctx);
                assert_eq!(question(&ex).is_none(), late, "{next}");
                drop(shut);
                wake_until(&mut ex, &mut ctx, |ex| {
                    question(ex).is_some_and(|q| q.0 == next)
                });
                focused.push(match ex.dialog() {
                    Some(Dialog::Replace(r)) => r.focus,
                    _ => None,
                });
            }
            assert_eq!(focused, [focus, None]);
            ex.held = None;
            ex.dialog_outcome(form::Event::Pressed(replacebox::CANCEL), &mut ctx);
            ends(&mut ex, &mut ctx);
            assert_eq!(held(t.path()), before);
        }
    }

    /// The files of a photo that are not there go beside the same photo, and the box at the end
    /// names what stays. A photo that is there with each of its files stays without a word.
    #[test]
    fn a_photo_skipped_as_the_same_has_its_missing_files_put_beside_the_one_there() {
        let files = [
            "a.jpg",
            "b.jpg",
            "b.nef",
            "b.nef.xmp",
            "c.jpg",
            "c.nef",
            "d.jpg",
            "d.nef",
            "d.xmp",
        ];
        let there = ["b.jpg", "c.jpg", "c.nef", "d.nef"];
        let mut ctx = test_ctx();
        let taken = [&["a.jpg"][..], &there].concat();
        let (t, mut ex) = sorted((&files, &taken, &[]), &mut ctx);
        for n in there {
            std::fs::copy(t.path().join(n), t.path().join("2024").join(n)).unwrap();
        }
        let before = held(t.path());
        ex.dialog_outcome(form::Event::Changed(replacebox::SAME), &mut ctx);
        ex.dialog_outcome(form::Event::Pressed(replacebox::NO), &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            matches!(ex.dialog(), Some(Dialog::Message { .. }))
        });
        let Some(Dialog::Message { title, text, .. }) = ex.dialog() else {
            panic!("a box");
        };
        assert_eq!(title, "Some Items Stay Where They Were");
        let dir = reprisefs::netshare::shown_path(t.path());
        assert_eq!(
            text.text,
            format!(
                "2 files stay where they were, because the folder held files with the same \
                 contents when they were compared. Other files of the photos were moved there\n{dir}/b.jpg\n{dir}/d.nef"
            )
        );
        ex.take_up();
        ends(&mut ex, &mut ctx);
        assert!(ex.dialog().is_none(), "asked once and told once");
        let mut after = before.clone();
        for n in ["b.nef", "b.nef.xmp", "d.jpg", "d.xmp"] {
            let bytes = after.remove(n).unwrap();
            after.insert(format!("2024/{n}"), bytes);
        }
        assert_eq!(held(t.path()), after);
        undone_and_redone(&mut ex, t.path(), [&before, &after], &mut ctx);
    }

    #[test]
    fn a_live_photos_film_goes_along_and_a_longer_one_stays() {
        let mut ctx = test_ctx();
        let t = tempfile::tempdir().unwrap();
        let at = |n: &str| t.path().join(n);
        for n in ["a.jpg", "b.jpg"] {
            std::fs::write(at(n), photo("2024:07:15 20:05:00")).unwrap();
        }
        std::fs::write(at("a.AAE"), "edits").unwrap();
        std::fs::write(at("a.MOV"), film(1_600_000_000, 3)).unwrap();
        std::fs::write(at("b.MOV"), film(1_600_000_000, 300)).unwrap();
        let before = listed(t.path());
        let mut ex = opened(t.path(), &mut ctx);
        ex.run(Command::SortPhotosHere, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            shown(ex).is_some_and(|r| !r.is_empty())
        });
        ex.dialog_outcome(form::Event::Default, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_some() && !ex.busy());
        assert_eq!(listed(t.path()), ["2024", "b.MOV"]);
        let went = ["a.AAE", "a.MOV", "a.jpg", "b.jpg"];
        assert_eq!(listed(&at("2024")), went);
        ex.run(Command::Undo, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_none() && !ex.busy());
        assert_eq!(listed(t.path()), before);
    }

    #[test]
    fn a_film_and_a_photo_named_by_a_date_sort_and_the_dialog_says_whose_name_gave_it() {
        let mut ctx = test_ctx();
        let t = tempfile::tempdir().unwrap();
        let at = |n: &str| t.path().join(n);
        std::fs::write(at("a.jpg"), photo("2023:07:15 20:05:00")).unwrap();
        std::fs::write(at("clip.mp4"), film(1_600_000_000, 300)).unwrap();
        std::fs::write(at("IMG-20230501-WA0001.jpg"), "").unwrap();
        let mut ex = opened(t.path(), &mut ctx);
        ex.globs = Arc::new(MimeDb::parse(["50:image/jpeg:*.jpg\n50:video/mp4:*.mp4\n"]));
        ex.run(Command::SortPhotosHere, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            shown(ex).is_some_and(|r| !r.is_empty())
        });
        assert_eq!(shown(&ex).unwrap(), ["2020: 1 file", "2023: 2 files"]);
        let Some(Dialog::SortPhotos(s)) = ex.dialog() else {
            unreachable!()
        };
        let list = s.form.items.iter().find(|i| i.id == sortbox::FOLDERS);
        let Some(Control::ListBox { list, .. }) = list.map(|i| &i.control) else {
            unreachable!()
        };
        let tip = "2023\nDate from the name: IMG-20230501-WA0001.jpg";
        assert_eq!(list.tips, ["", tip]);
        ex.dialog_outcome(form::Event::Default, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_some() && !ex.busy());
        assert_eq!(listed(t.path()), ["2020", "2023"]);
    }

    #[test]
    fn a_raw_file_picked_with_its_photo_moves_once() {
        let mut ctx = test_ctx();
        let files = ["a.jpg", "a.nef", "a.nef.xmp", "b.jpg"];
        let (t, mut ex) = sorted((&files, &[], &["a.jpg", "a.nef"]), &mut ctx);
        ends(&mut ex, &mut ctx);
        assert!(ex.dialog().is_none());
        let after = held(t.path());
        let names: Vec<_> = after.keys().map(String::as_str).collect();
        assert_eq!(
            names,
            ["2024/a.jpg", "2024/a.nef", "2024/a.nef.xmp", "b.jpg"]
        );
        let mut before = after.clone();
        for n in &files[..3] {
            let bytes = before.remove(&format!("2024/{n}")).unwrap();
            before.insert(n.to_string(), bytes);
        }
        undone_and_redone(&mut ex, t.path(), [&before, &after], &mut ctx);
    }

    /// Files that a job, or a late end of it, left without their photo are named with the reason.
    #[test]
    fn the_box_at_the_end_names_the_files_that_are_not_with_their_photo() {
        let apart = |index, how| PutEvent::Apart { index, how };
        let full = |i| apart(i, Apart::Stays("The disk is full.".into()));
        let renamed = |i, n: &str| apart(i, Apart::Renamed(format!("2024/{n}").into()));
        for (events, says) in [
            (
                vec![full(1), full(2), PutEvent::Finished],
                "2 files could not go with their photos, so they stay where they were: The disk is \
                 full.\n{dir}/a.nef\n{dir}/a.nef.xmp",
            ),
            (
                vec![PutEvent::Finished, full(1), full(2), full(3)],
                "3 files could not go with their photos, so they stay where they were: The disk is \
                 full.\n{dir}/a.nef\n{dir}/a.nef.xmp\n{dir}/a.xmp",
            ),
            (
                vec![renamed(3, "a (2).xmp"), PutEvent::Finished],
                "{dir}/a.xmp was moved, but its name is now {dir}/2024/a (2).xmp, not that of the \
                 files it belongs with, because a name was taken in the meantime.",
            ),
            (
                vec![renamed(0, "a (2).jpg"), PutEvent::Finished],
                "{dir}/a.jpg was moved, but its name is now {dir}/2024/a (2).jpg, not that of the \
                 files it belongs with, because a name was taken in the meantime.",
            ),
            (
                vec![
                    renamed(1, "a (2).nef"),
                    renamed(2, "a (2).nef.xmp"),
                    PutEvent::Finished,
                ],
                "2 files were moved, but their names are no longer those of the files they belong \
                 with, because names were taken in the meantime\n{dir}/2024/a (2).nef\n{dir}/2024/a (2).nef.xmp",
            ),
        ] {
            let mut ctx = test_ctx();
            let (t, mut ex) = folder(&mut ctx);
            let moves = ["a.jpg", "a.nef", "a.nef.xmp", "a.xmp"].map(|n| Move {
                path: t.path().join(n),
                folder: "2024".into(),
                with: (n != "a.jpg").then(|| t.path().join("a.jpg")),
            });
            let found = Clashes {
                found: vec![None; 4],
                ..Clashes::default()
            };
            ex.sort_photos(t.path().into(), moves.into(), found, &mut ctx);
            ex.put.as_mut().unwrap().job = PutJob::replaying(4, events);
            wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
            let Some(Dialog::Message { title, text, .. }) = ex.dialog() else {
                panic!("a box");
            };
            assert_eq!(title, "Some Files Are Not With Their Photo");
            let dir = reprisefs::netshare::shown_path(t.path());
            assert_eq!(text.text, says.replace("{dir}", &dir));
            ex.take_up();
            assert!(ex.dialog().is_none(), "one box for all");
        }
    }

    #[test]
    fn a_read_waits_for_a_place_while_others_hold_all_of_the_drives() {
        let t = tempfile::tempdir().unwrap();
        let open = Arc::new(AtomicBool::new(false));
        let mut held = Vec::new();
        loop {
            let (dir, open) = (t.path().to_path_buf(), open.clone());
            let (tx, rx) = std::sync::mpsc::channel();
            held.push(std::thread::spawn(move || {
                let read = repriseapp::thumbs::named_read(&dir, move || {
                    let _ = tx.send(());
                    while !open.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Ok(())
                });
                read.is_err_and(|e| budget_full(&e))
            }));
            // Refused untried: every place is taken.
            if rx.recv().is_err() {
                break;
            }
        }
        let release = open.clone();
        let later = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            release.store(true, Ordering::Relaxed);
        });
        assert_eq!(read_in_turn(t.path(), || Ok(7)).unwrap(), 7);
        later.join().unwrap();
        let refused = held.into_iter().map(|h| h.join().unwrap());
        assert_eq!(refused.filter(|&r| r).count(), 1);
    }

    #[test]
    fn a_close_waits_for_the_sorts_check() {
        let mut ctx = test_ctx();
        let (t, mut ex) = folder(&mut ctx);
        ex.run(Command::SortPhotosHere, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            shown(ex).is_some_and(|r| !r.is_empty())
        });
        let gate = Arc::new(std::sync::RwLock::new(()));
        let shut = gate.write().unwrap();
        ex.held = Some(gate.clone());
        ex.dialog_outcome(form::Event::Default, &mut ctx);
        assert!(ex.busy(), "a close waits for the check");
        drop(shut);
        ex.held = None;
        wake_until(&mut ex, &mut ctx, |ex| !ex.busy());
        assert_eq!(listed(&t.path().join("2024")), ["a.jpg", "b.jpg"]);
    }

    /// A drive that answered after its job was given up: the folder made for the photo is in the
    /// Undo beside its move.
    #[test]
    fn a_photo_that_lands_late_brings_its_folder_into_the_undo() {
        let mut ctx = test_ctx();
        let (t, mut ex) = folder(&mut ctx);
        let (src, sub) = (t.path().join("late.jpg"), t.path().join("2022"));
        let item = PutItem {
            src: src.clone(),
            display_name: "late.jpg".into(),
            is_app: false,
            tell: None,
            op: DropOp::Move,
            shortcut: Box::new(|_| None),
            replace: None,
            sub: Some("elsewhere".into()),
            with: None,
        };
        let pending = PendingPut::sorting(vec![item], t.path().into(), None);
        let ops = pending.ops();
        ex.start_put(pending, ops, &ctx);
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("late.jpg"), "late").unwrap();
        let id = |p: &Path| reprisefs::undo::file_id(p);
        let events = vec![
            PutEvent::Finished,
            PutEvent::Made {
                sub: "2022".into(),
                id: id(&sub).unwrap(),
            },
            PutEvent::Landed {
                index: 0,
                landed: "2022/late.jpg".into(),
                id: id(&sub.join("late.jpg")),
                copied: None,
                replaced: false,
                overtaken: false,
                unlisted: Default::default(),
                left: Default::default(),
                over: Default::default(),
                relinked: Default::default(),
            },
        ];
        ex.put.as_mut().unwrap().job = PutJob::replaying(1, events);
        ex.poll_put(&mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            ex.undo == Some(reprisefs::undo::Label::Sort)
        });
        ex.take_up();
        ex.run(Command::Undo, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_none() && !ex.busy());
        assert!(src.exists() && !sub.exists());
    }
}
