//! The replace prompt's decisions. A copy or move landing on a name the
//! destination holds asks first: Confirm File Replace, or Confirm Folder Replace
//! (a merge), whose Yes then asks Confirm File Replace for each file inside the
//! merge would put over a file. The host finds each item's [`Found`] clash, walks an [`Asker`]
//! through the questions, and the answers become one [`Verdict`] per item for the
//! batch ([`crate::ops::put_in_with`]). A Yes replaces only what the prompt
//! showed: each clash keeps a [`Seen`], and a file that changed since is not
//! replaced but numbered past, or inside a merge kept with the one coming in left out, and the job
//! names it at its end. Keep both puts the item last in the batch, numbered past every
//! name taken by then ("a (2).txt"); on a file inside a merge, it puts that file beside the one
//! there, numbered past it.
//!
//! A copy into its own folder never asks ("Copy of x"); nor do shortcuts and
//! launchers, which number past a taken name.
//!
//! A photo and the files that go with it are asked about once and share the answer
//! ([`Asker::together`]): the question is about the first of them that is not the same as the file
//! holding its name ([`Asker::compared`]).
//!
//! A Restore from the Recycle Bin asks the same ([`restore_clashes`]), but its Yes sends each
//! file it replaces to the bin first ([`crate::trash::restore_over`]), but for those that no bin
//! takes ([`restore_losses`]), whose question says that they are deleted for good.

use crate::ops::DropOp;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clash {
    File,
    Folder,
}

/// What a clash was about, as the prompt saw it: size and modified and changed
/// times. A replacement goes ahead only while the name still holds exactly this;
/// a folder is only ever the same folder.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    dev: u64,
    ino: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
    len: u64,
    dir: bool,
}

impl Seen {
    pub fn of(path: &Path) -> Option<Seen> {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::symlink_metadata(path).ok()?;
        Some(Seen {
            dev: m.dev(),
            ino: m.ino(),
            mtime: (m.mtime(), m.mtime_nsec()),
            ctime: (m.ctime(), m.ctime_nsec()),
            len: m.len(),
            dir: m.is_dir(),
        })
    }

    /// [`Seen::of`] from an `lstat` already made.
    pub(crate) fn of_stat(st: &libc::stat) -> Seen {
        Seen {
            dev: st.st_dev,
            ino: st.st_ino,
            mtime: (st.st_mtime, st.st_mtime_nsec),
            ctime: (st.st_ctime, st.st_ctime_nsec),
            len: st.st_size as u64,
            dir: st.st_mode & libc::S_IFMT == libc::S_IFDIR,
        }
    }

    pub fn still(&self, path: &Path) -> bool {
        self.now(path).is_some()
    }

    /// What `path` holds, while that is still this, by the id it has now.
    pub(crate) fn now(&self, path: &Path) -> Option<Seen> {
        Seen::of(path).filter(|&now| self.still_as(Some(now)))
    }

    /// [`Seen::still`] given what the name holds `now`. A file's inode number does not count: FAT
    /// makes up another one once the file left the kernel's cache.
    pub(crate) fn still_as(&self, now: Option<Seen>) -> bool {
        match now {
            Some(now) if self.dir => now.dir && now.id() == self.id(),
            Some(now) => {
                Seen {
                    ino: self.ino,
                    ..now
                } == *self
            }
            None => false,
        }
    }

    /// This as FAT shows the same file after its inode left the cache.
    #[cfg(test)]
    pub(crate) fn renumbered(self) -> Seen {
        Seen {
            ino: self.ino ^ (1 << 40),
            ..self
        }
    }

    /// Like [`Seen::still`], but a new link to the file or other rights on it do not count.
    pub(crate) fn unedited(&self, path: &Path) -> bool {
        let now = Seen::of(path);
        self.still_as(now) || now.is_some_and(|now| self.renamed(now).is_some())
    }

    pub fn id(&self) -> (u64, u64) {
        (self.dev, self.ino)
    }

    /// `now`, when it is this file with only its ctime moved, as a rename away and back moves it.
    pub(crate) fn renamed(&self, now: Seen) -> Option<Seen> {
        (Seen {
            ctime: now.ctime,
            ..*self
        } == now)
            .then_some(now)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub clash: Clash,
    pub seen: Seen,
    /// A folder's files that a merge would put over a file, by path under the folder, each as
    /// the prompt will show it.
    pub inside: Vec<(PathBuf, Seen)>,
    /// The folder a put goes to, its links resolved ([`Replacing::folder`]).
    pub folder: Option<PathBuf>,
}

/// What a Yes puts an item over: what held its name as the prompt saw it and, for a folder
/// merge, the files inside answered Yes, by path under the folder. A clashing file inside that is
/// not listed stays, and the incoming one is left where it was, unless `beside` lists it. One in
/// none of the three came after the prompt asked, and is named at the job's end.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Replacing {
    pub seen: Seen,
    /// Skip stood for all files when the folder was answered: each file inside that has the name of
    /// one there is left out, also where the clash lists none ([`crate::zipwrite::Over::Keeps`]).
    pub keeps: bool,
    pub files: BTreeMap<PathBuf, Seen>,
    /// The files inside a merge answered Keep both, by path under the folder: each lands beside
    /// the file there, numbered past its name.
    pub beside: BTreeSet<PathBuf>,
    /// The files inside a merge answered No, by path under the folder.
    pub skipped: BTreeSet<PathBuf>,
    /// Those of `files` whose question said that the one there is deleted for good, by path under
    /// the folder ("" the item itself): every other one goes to the Recycle Bin, or stays.
    pub gone: BTreeSet<PathBuf>,
    /// Where the links to the put's folder led when the prompt came: the put fails once they lead
    /// elsewhere.
    pub folder: Option<PathBuf>,
}

impl Replacing {
    /// This, with everything it goes over gone for good.
    pub(crate) fn for_good(&self) -> Replacing {
        let files = self.files.keys().cloned();
        Replacing {
            gone: files.chain([PathBuf::new()]).collect(),
            ..self.clone()
        }
    }
}

/// Whether a put asks before it lands. `same_dir`: a put into the source's own
/// folder; `src_dir`: the source is a folder; `dest_dir`: what holds the name
/// (None if free). A file onto a folder or the reverse asks nothing: the put
/// refuses it.
pub fn clash(
    op: DropOp,
    is_app: bool,
    same_dir: bool,
    src_dir: bool,
    dest_dir: Option<bool>,
) -> Option<Clash> {
    if op == DropOp::Shortcut || is_app || same_dir {
        return None;
    }
    match (src_dir, dest_dir?) {
        (false, false) => Some(Clash::File),
        (true, true) => Some(Clash::Folder),
        _ => None,
    }
}

/// [`clash`] for `src` put into `dir`, looking at the disk. A link is a link, not what
/// it points at. In a phone's or camera's folder the name counts
/// as taken only by the folder's listing ([`crate::trash::name_taken`]).
pub fn clash_at(src: &Path, dir: &Path, op: DropOp, is_app: bool) -> Option<Found> {
    clash_among(src, dir, op, is_app, &crate::trash::Names::of(dir))
}

/// [`clash_at`], telling a name taken by `names`.
fn clash_among(
    src: &Path,
    dir: &Path,
    op: DropOp,
    is_app: bool,
    names: &crate::trash::Names,
) -> Option<Found> {
    let name = src.file_name()?;
    let dest = dir.join(name);
    if !names.taken(&dest).unwrap_or(true) {
        return None;
    }
    let clash = clash(
        op,
        is_app,
        crate::ops::same_folder(src, dir),
        std::fs::symlink_metadata(src).ok()?.is_dir(),
        std::fs::symlink_metadata(&dest).ok().map(|m| m.is_dir()),
    )?;
    let inside = match clash {
        Clash::Folder => crate::ops::merge_clashes(src, &dest, op == DropOp::Move),
        Clash::File => Vec::new(),
    };
    Some(Found {
        clash,
        seen: Seen::of(&dest)?,
        inside,
        folder: dir.canonicalize().ok(),
    })
}

/// [`clash_at`] for each item of one batch into `dir`, as `(source, op,
/// is_app)`. A later item with an earlier one's file name never asks, so it
/// lands numbered rather than replacing the batch's own put. Each entry looked at is a step of a
/// [`Look`](crate::progress::Look), and one given up ends there.
pub fn clashes<'a>(
    items: impl IntoIterator<Item = (&'a Path, DropOp, bool)>,
    dir: &Path,
) -> Vec<Option<Found>> {
    let mut seen = std::collections::HashSet::new();
    let items: Vec<_> = items.into_iter().collect();
    let names = crate::trash::Names::of_batch(dir, items.len());
    items
        .into_iter()
        .map(|(src, op, is_app)| {
            if !crate::progress::go_on() {
                return None;
            }
            let first = src.file_name().is_none_or(|n| seen.insert(n.to_owned()));
            clash_among(src, dir, op, is_app, &names).filter(|_| first)
        })
        .collect()
}

/// The clash of each Recycle Bin item restoring to its original path, as `(files/ entry, original)`
/// (None for an item with no record), as [`clashes`] finds a cut's: a file onto a file, or a
/// folder onto a folder with the files its merge would put over a file. A later item with an
/// earlier one's original path never asks: it comes back numbered. It steps as [`clashes`] does.
pub fn restore_clashes<'a>(
    items: impl IntoIterator<Item = (&'a Path, Option<&'a Path>)>,
) -> Vec<Option<Found>> {
    let mut first = std::collections::HashSet::new();
    let found = |files: &Path, original: &Path| {
        let src_dir = std::fs::symlink_metadata(files).ok()?.is_dir();
        let dest_dir = std::fs::symlink_metadata(original).ok()?.is_dir();
        let clash = clash(DropOp::Move, false, false, src_dir, Some(dest_dir))?;
        let inside = match clash {
            Clash::Folder => crate::ops::merge_clashes(files, original, true),
            Clash::File => Vec::new(),
        };
        Some(Found {
            clash,
            seen: Seen::of(original)?,
            inside,
            folder: None,
        })
    };
    items
        .into_iter()
        .map(|(files, original)| {
            if !crate::progress::go_on() {
                return None;
            }
            let original = original.filter(|o| first.insert(o.to_path_buf()))?;
            found(files, original)
        })
        .collect()
}

/// The files of `clashes`, those of `items`, that no bin takes. What a bin holds does not count: a
/// Restore may take it past its limit.
pub fn restore_losses<'a>(
    clashes: &[Option<Found>],
    items: impl IntoIterator<Item = (&'a Path, Option<&'a Path>)>,
) -> BTreeSet<FileAt> {
    match clashes.iter().any(Option::is_some) {
        true => crate::trash::Bins::system()
            .map(|bins| losses_in(&bins, clashes, items))
            .unwrap_or_default(),
        false => BTreeSet::new(),
    }
}

fn losses_in<'a>(
    bins: &crate::trash::Bins,
    clashes: &[Option<Found>],
    items: impl IntoIterator<Item = (&'a Path, Option<&'a Path>)>,
) -> BTreeSet<FileAt> {
    let mut gone = BTreeSet::new();
    for (i, (found, (files, original))) in clashes.iter().zip(items).enumerate() {
        let (Some(found), Some(original)) = (found, original) else {
            continue;
        };
        let mut rooms: BTreeMap<PathBuf, Option<u64>> = BTreeMap::new();
        for (at, under, seen) in files_of(i, found) {
            let folder = match under.parent() {
                Some(inside) => original.join(inside),
                None => original.parent().unwrap_or(original).to_path_buf(),
            };
            if !rooms.contains_key(&folder) {
                if !crate::progress::go_on() {
                    return gone;
                }
                let room = bins.room_beside(files, &folder);
                rooms.insert(folder.clone(), room);
            }
            if rooms[&folder].is_none_or(|room| seen.len > room) {
                gone.insert(at);
            }
        }
    }
    gone
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Yes,
    /// The item asked about is put beside what holds its name ([`Verdict::Beside`]), or a file
    /// inside a merge beside the file there ([`Replacing::beside`]).
    KeepBoth,
    No,
    /// Stop: nothing in the batch is put, not even the items that did not clash.
    Cancel,
}

/// A file of a batch: its item's number and, inside a folder merge, its path under the folder.
pub type FileAt = (usize, Option<PathBuf>);

/// A file left out unasked, as the file holding its name has the same contents
/// ([`Asker::skip_same`]), and both as they were when they were compared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Same {
    pub src: PathBuf,
    pub dest: PathBuf,
    seen: [Seen; 2],
}

impl Same {
    /// `src` and `dest`, if both hold the same bytes ([`same_contents`]).
    pub fn of(
        src: &Path,
        dest: &Path,
        stop: &std::sync::atomic::AtomicBool,
        run: impl Fn(&Path, PartRead) -> std::io::Result<Part>,
    ) -> Option<Same> {
        match same_within(src, dest, stop, (SAME_MAX, SAME_WITHIN), run) {
            Ok(Bytes::Same(seen)) => Some(Same {
                src: src.to_path_buf(),
                dest: dest.to_path_buf(),
                seen,
            }),
            _ => None,
        }
    }

    /// Whether neither file changed since.
    pub fn still(&self) -> bool {
        self.seen[0].still(&self.src) && self.seen[1].still(&self.dest)
    }
}

/// Which questions of a batch take [`Answer::KeepBoth`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeepBoth {
    #[default]
    Always,
    /// The batch's own items, not a file inside a merge.
    Items,
    Never,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Put,
    /// Put it over what holds its name, if that is still what the prompt saw.
    Replace(Replacing),
    /// Keep both: put it after the batch's other items, numbered past what holds its name and
    /// past the names they took.
    Beside,
    Skip,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Ask about item `index`, or with `inside` about that file under the folder item `index`
    /// merges into, after the folder's Yes.
    Ask {
        index: usize,
        clash: Clash,
        inside: Option<PathBuf>,
    },
    Done(Vec<Verdict>),
    Cancelled,
}

/// What a batch clashes with, as read before its first question.
#[derive(Debug, Default)]
pub struct Clashes {
    pub found: Vec<Option<Found>>,
    /// The files a Yes deletes for good ([`Asker::losing`]).
    pub gone: BTreeSet<FileAt>,
    /// Where the others a Yes is about go.
    pub bins: Option<Box<crate::trash::Bins>>,
}

impl Clashes {
    /// With `found` for `items`, each a source and how it is put, `into` the folder item `i` goes to.
    pub fn read<'a>(
        found: Vec<Option<Found>>,
        items: impl IntoIterator<Item = (&'a Path, DropOp)>,
        into: impl Fn(usize) -> PathBuf,
    ) -> Clashes {
        Clashes::read_in(crate::trash::Bins::system, found, items, into)
    }

    /// [`Clashes::read`] with `bins` for the session's.
    pub(crate) fn read_in<'a>(
        bins: impl FnOnce() -> Option<crate::trash::Bins>,
        found: Vec<Option<Found>>,
        items: impl IntoIterator<Item = (&'a Path, DropOp)>,
        into: impl Fn(usize) -> PathBuf,
    ) -> Clashes {
        if found.iter().all(Option::is_none) {
            return Clashes {
                found,
                ..Clashes::default()
            };
        }
        let bins = bins();
        let puts: Vec<Put> = (items.into_iter().enumerate())
            .map(|(i, (src, op))| {
                let dest = into(i).join(src.file_name().unwrap_or_default());
                (src, op, dest)
            })
            .collect();
        let free = |dir: &Path| crate::places::statvfs_totals(dir).map(|(_, free)| free);
        Clashes {
            gone: gone_for_good(&found, &puts, bins.as_ref(), free, COUNT_WITHIN),
            found,
            bins: bins.map(Box::new),
        }
    }
}

/// Every file of `clashes`, for a put to a place without a Recycle Bin, such as a zip.
pub fn every_file(clashes: &[Option<Found>]) -> BTreeSet<FileAt> {
    let files = clashes.iter().enumerate().filter_map(|(i, found)| {
        let found = found.as_ref()?;
        Some(files_of(i, found).map(|(at, ..)| at))
    });
    files.flatten().collect()
}

/// The files of clash `i` that a Yes is about, each with its path under the item and what is there.
fn files_of(i: usize, found: &Found) -> impl Iterator<Item = (FileAt, PathBuf, Seen)> + '_ {
    let own = (found.clash == Clash::File).then(|| ((i, None), PathBuf::new(), found.seen));
    let inside = (found.inside.iter())
        .map(move |(under, seen)| ((i, Some(under.clone())), under.clone(), *seen));
    own.into_iter().chain(inside)
}

/// How long the plan counts what a batch writes. The questions wait for it, and their check is
/// given up after [`crate::deadline::ACTION_DEADLINE`] without a step.
const COUNT_WITHIN: std::time::Duration = std::time::Duration::from_secs(3);

/// An item's source, how it is put, and the path it takes.
type Put<'a> = (&'a Path, DropOp, PathBuf);

/// Which files of `clashes`, one per item of `puts`, a Yes deletes for good: those whose drive has
/// no Recycle Bin or one too small for them, and, in the order of the batch, the rest from the one on
/// that takes the bin past its limit with those before it, or its drive past its `free` room. That
/// room is taken to be enough when it is not counted `within` that time. A look that was given up
/// ends it early, and drops the answer.
fn gone_for_good(
    clashes: &[Option<Found>],
    puts: &[Put],
    bins: Option<&crate::trash::Bins>,
    free: impl Fn(&Path) -> Option<u64>,
    within: std::time::Duration,
) -> BTreeSet<FileAt> {
    let mut found_bins: BTreeMap<PathBuf, Option<(PathBuf, u64)>> = BTreeMap::new();
    // What each bin still takes of this batch, once it takes a file at all.
    let mut left: BTreeMap<PathBuf, u64> = BTreeMap::new();
    let mut gone = BTreeSet::new();
    let mut kept: Vec<(FileAt, Seen)> = Vec::new();
    for (i, (found, (.., dest))) in clashes.iter().zip(puts).enumerate() {
        for (at, under, seen) in found.iter().flat_map(|found| files_of(i, found)) {
            let file = match under.as_os_str().is_empty() {
                true => dest.clone(),
                false => dest.join(under),
            };
            let dir = file.parent().unwrap_or(Path::new("."));
            if !found_bins.contains_key(dir) {
                if !crate::progress::go_on() {
                    return gone;
                }
                found_bins.insert(dir.into(), bins.and_then(|b| b.room_in(dir)));
            }
            let stays = found_bins[dir].as_ref().is_some_and(|(root, cap)| {
                if seen.len > *cap {
                    return false;
                }
                let left = left.entry(root.clone()).or_insert(*cap);
                let fits = left.checked_sub(seen.len);
                // Nothing after the first that does not fit.
                *left = fits.unwrap_or(0);
                fits.is_some()
            });
            match stays {
                true => kept.push((at, seen)),
                false => drop(gone.insert(at)),
            }
        }
    }
    if !kept.is_empty() {
        let lost: Vec<_> = (clashes.iter().enumerate())
            .flat_map(|(i, found)| found.iter().flat_map(move |found| files_of(i, found)))
            .filter(|(at, ..)| gone.contains(at))
            .map(|(at, _, seen)| (at, seen))
            .collect();
        gone.extend(past_free_room(puts, &kept, &lost, free, within).unwrap_or_default());
    }
    gone
}

/// Those of the files `there`, which `puts` would send to the bin, that their drive has no `free`
/// room to keep beside the new ones; None when that is not found out `within` the time given. Beside
/// everything new that replaces nothing, a put that keeps no old file needs what the new ones are
/// larger, and the largest once more while it is written. The files of `lost` give their room up.
fn past_free_room(
    puts: &[Put],
    there: &[(FileAt, Seen)],
    lost: &[(FileAt, Seen)],
    free: impl Fn(&Path) -> Option<u64>,
    within: std::time::Duration,
) -> Option<Vec<FileAt>> {
    let end = std::time::Instant::now() + within;
    #[derive(Default)]
    struct Drive {
        needs: u64,
        largest: u64,
        free: Option<u64>,
        /// What the old files kept so far need.
        kept: u64,
    }
    let old: BTreeMap<&FileAt, u64> = (there.iter().chain(lost))
        .map(|(at, seen)| (at, on_disk(seen.len)))
        .collect();
    let mut drives: BTreeMap<u64, Drive> = BTreeMap::new();
    let mut costs: BTreeMap<FileAt, (u64, u64)> = BTreeMap::new();
    for (i, (src, op, dest)) in puts.iter().enumerate() {
        let folder = dest.ancestors().skip(1).find_map(|d| d.canonicalize().ok());
        let Some((dev, folder)) = folder.and_then(|dir| Some((Seen::of(&dir)?.dev, dir))) else {
            continue;
        };
        let renamed =
            || *op == DropOp::Move && !crate::ops::crosses_mounts(src, &folder).unwrap_or(true);
        if *op == DropOp::Shortcut || renamed() {
            continue;
        }
        let drive = drives.entry(dev).or_insert_with(|| Drive {
            free: free(&folder),
            ..Drive::default()
        });
        let counted = written(src, Path::new(""), end, &mut |under, new| {
            let under = (!under.as_os_str().is_empty()).then(|| under.to_path_buf());
            let at = (i, under);
            drive.largest = drive.largest.max(new);
            match old.get(&at) {
                Some(old) => {
                    drive.needs += new.saturating_sub(*old);
                    costs.insert(at, (dev, new.min(*old)));
                }
                None => drive.needs += new,
            }
        });
        if !counted {
            log::info!("reprisefs: a put is not checked for room: counting it takes too long");
            return None;
        }
    }
    let mut gone = Vec::new();
    for (at, _) in there {
        let Some((dev, cost)) = costs.get(at) else {
            continue;
        };
        let Some(drive) = drives.get_mut(dev) else {
            continue;
        };
        // Counted for one that does not fit too: nothing after it is kept.
        drive.kept += cost;
        let needs = drive.needs + drive.largest + drive.kept;
        if drive.free.is_some_and(|free| needs > free) {
            gone.push(at.clone());
        }
    }
    Some(gone)
}

#[cfg(test)]
thread_local! {
    /// Tests: how long each look of [`written`] takes, as on a share.
    static SLOW_LOOK: std::cell::Cell<std::time::Duration> =
        const { std::cell::Cell::new(std::time::Duration::ZERO) };
}

/// Tells `each` the path under the top, `under` it so far, and the room of `path` and of everything
/// in it; false when `end` came before it was through.
fn written(
    path: &Path,
    under: &Path,
    end: std::time::Instant,
    each: &mut impl FnMut(&Path, u64),
) -> bool {
    if std::time::Instant::now() >= end {
        return false;
    }
    #[cfg(test)]
    std::thread::sleep(SLOW_LOOK.get());
    let Ok(m) = std::fs::symlink_metadata(path) else {
        return true;
    };
    each(under, on_disk(if m.is_file() { m.len() } else { 0 }));
    if !m.is_dir() || under.components().count() >= crate::ops::MAX_DEPTH {
        return true;
    }
    let mut entries = std::fs::read_dir(path).into_iter().flatten().flatten();
    entries.all(|entry| written(&entry.path(), &under.join(entry.file_name()), end, each))
}

/// The room a file of `len` bytes takes, in the blocks most file systems use.
fn on_disk(len: u64) -> u64 {
    len.max(1).div_ceil(4096).saturating_mul(4096)
}

/// The questions of one batch. An answer for all ([`Asker::answer_all`]) stands for the batch's
/// later questions of its kind, about files or about folders: never for the other kind, and never
/// Keep both where the question does not take it, nor a Yes to a question that said nothing of a file
/// deleted for good where that is so ([`Asker::for_good`]). A file given to [`Asker::skip_same`] is left out
/// before any of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asker {
    clashes: Vec<Option<Found>>,
    verdicts: Vec<Verdict>,
    /// The folder answered Yes whose files are being asked about, and how many have been.
    merging: Option<(Replacing, usize)>,
    cancelled: bool,
    keep: KeepBoth,
    /// The items that go with the one before them ([`Asker::together`]).
    along: Vec<bool>,
    /// What [`Asker::compared`] was told.
    alike: BTreeMap<usize, bool>,
    /// The answers that stand for every later question about a file and about a folder.
    files: Option<Answer>,
    folders: Option<Answer>,
    /// The files [`Asker::skip_same`] leaves out, None before it, and those left out so far.
    same: Option<BTreeMap<FileAt, Same>>,
    skipped: Vec<Same>,
    /// What [`Asker::losing`] was told.
    gone: BTreeSet<FileAt>,
    /// The Yes in `files` was given to a question that said the file there is deleted for good.
    told: bool,
}

impl Asker {
    pub fn new(clashes: Vec<Option<Found>>) -> Asker {
        let mut asker = Asker {
            verdicts: Vec::with_capacity(clashes.len()),
            clashes,
            merging: None,
            cancelled: false,
            keep: KeepBoth::default(),
            along: Vec::new(),
            alike: BTreeMap::new(),
            files: None,
            folders: None,
            gone: BTreeSet::new(),
            told: false,
            same: None,
            skipped: Vec::new(),
        };
        asker.settle();
        asker
    }

    /// With the files a Yes deletes for good ([`gone_for_good`]). For a batch nothing was asked of
    /// yet.
    pub fn losing(self, gone: BTreeSet<FileAt>) -> Asker {
        Asker { gone, ..self }
    }

    /// Whether a Yes to the question asked deletes a file for good.
    pub fn for_good(&self) -> bool {
        match (self.kind(), self.gone.is_empty()) {
            (Some(Clash::File), false) => self.asked().iter().any(|at| self.gone.contains(at)),
            _ => false,
        }
    }

    pub fn keeping(self, keep: KeepBoth) -> Asker {
        Asker { keep, ..self }
    }

    /// With each file `i` that has `along[i]` going with the item before it, as the files of a
    /// photo do ([`crate::jobs::PutItem::with`]): they and that item get one answer. For a batch
    /// nothing was answered of yet.
    pub fn together(self, along: Vec<bool>) -> Asker {
        let verdicts = Vec::with_capacity(self.clashes.len());
        let mut asker = Asker {
            along,
            verdicts,
            ..self
        };
        asker.settle();
        asker
    }

    /// The items the question asked answers for: one, or a photo and its files.
    fn unit(&self) -> std::ops::Range<usize> {
        let first = self.verdicts.len();
        let along = self.along.iter().skip(first + 1).take_while(|&&a| a);
        first..first + 1 + along.count()
    }

    /// The clashes of the unit asked about.
    fn clashing(&self) -> impl Iterator<Item = (usize, &Found)> {
        self.unit()
            .filter_map(move |i| Some((i, self.clashes.get(i)?.as_ref()?)))
    }

    /// The item asked about: the first of its unit that clashes and is not known to be the same as
    /// what holds its name, else the first that clashes.
    fn asking(&self) -> Option<(usize, &Found)> {
        let mut others = self
            .clashing()
            .filter(|(i, _)| self.alike.get(i) != Some(&true));
        others.next().or_else(|| self.clashing().next())
    }

    /// The files the question asked may be about: one, or each of a photo's that is there.
    pub fn asked(&self) -> Vec<FileAt> {
        match (&self.merging, self.asking()) {
            (Some((_, k)), Some((i, found))) => vec![(i, Some(found.inside[*k].0.clone()))],
            _ => self.clashing().map(|(i, _)| (i, None)).collect(),
        }
    }

    /// Takes in what [`alike`] found of the files of [`Asker::asked`], for the question to be about
    /// one that Yes would lose.
    pub fn compared(&mut self, alike: BTreeMap<usize, bool>) {
        self.alike = alike;
    }

    /// How many other files the question asked answers for, and how many of those clash too.
    pub fn others(&self) -> (usize, usize) {
        let clashing = self.clashing().count();
        (self.unit().len() - 1, clashing.saturating_sub(1))
    }

    /// Those of [`Asker::others`] known to hold other bytes than the files of their names there,
    /// and how many more [`Asker::compared`] was told nothing of.
    pub fn others_differing(&self) -> (Vec<usize>, usize) {
        let asked = self.asking().map(|(i, _)| i);
        let others = self.clashing().map(|(i, _)| i);
        let others: Vec<_> = others.filter(|i| Some(*i) != asked).collect();
        let unread = others.iter().filter(|i| !self.alike.contains_key(i));
        let unread = unread.count();
        let differ = |i: &usize| self.alike.get(i) == Some(&false);
        (others.into_iter().filter(differ).collect(), unread)
    }

    /// What the question asked is about.
    fn kind(&self) -> Option<Clash> {
        let (_, found) = self.asking()?;
        Some(match self.merging {
            Some(_) => Clash::File,
            None => found.clash,
        })
    }

    /// Whether the question asked takes [`Answer::KeepBoth`].
    pub fn takes_both(&self) -> bool {
        match self.keep {
            KeepBoth::Always => true,
            KeepBoth::Items => self.merging.is_none(),
            KeepBoth::Never => false,
        }
    }

    /// The answer for all that stands for the files inside a folder, but for those
    /// [`Asker::asks_for_good`] tells of.
    pub fn files_answer(&self) -> Option<Answer> {
        self.files
            .filter(|&a| a != Answer::KeepBoth || self.keep == KeepBoth::Always)
    }

    /// Whether the folder asked about holds a file that is asked about though a Yes for all files
    /// was given: a Yes deletes it for good, and no question said so yet.
    pub fn asks_for_good(&self) -> bool {
        let gone = |(i, found): (usize, &Found)| {
            files_of(i, found).any(|(at, ..)| self.gone.contains(&at))
        };
        self.files == Some(Answer::Yes) && !self.told && self.asking().is_some_and(gone)
    }

    /// Whether a later question of the same kind as the one asked may follow, for an answer for
    /// all to stand for.
    pub fn repeats(&self) -> bool {
        let Some(kind) = self.kind() else {
            return false;
        };
        let inside = (self.merging.as_ref().zip(self.asking()))
            .is_some_and(|((_, k), (_, found))| k + 1 < found.inside.len());
        let mut later = self.clashes.iter().skip(self.unit().end).flatten();
        inside || later.any(|f| f.clash == kind || (kind == Clash::File && !f.inside.is_empty()))
    }

    /// The files the questions after the one asked may be about, but for the folders an answer for
    /// all keeps from merging.
    pub fn later_files(&self) -> Vec<FileAt> {
        let within = |i: usize, found: &Found, from: usize| {
            let paths = found.inside.iter().skip(from);
            paths.map(|(p, _)| (i, Some(p.clone()))).collect::<Vec<_>>()
        };
        let mut files = match (self.asking(), &self.merging) {
            (Some((now, found)), Some((_, k))) => within(now, found, k + 1),
            _ => Vec::new(),
        };
        for (i, found) in self.clashes.iter().enumerate().skip(self.unit().end) {
            match found {
                Some(found) if found.clash == Clash::File => files.push((i, None)),
                Some(found) if matches!(self.folders, None | Some(Answer::Yes)) => {
                    files.extend(within(i, found, 0));
                }
                _ => {}
            }
        }
        files
    }

    /// Leaves out each later file in `same` unasked, before any answer for all. A photo and its
    /// files are left out only when each that is there is in `same`, and then those not there are
    /// put, beside the ones left out ([`crate::jobs::With::There`]). The question asked still waits
    /// for its own answer.
    pub fn skip_same(&mut self, same: BTreeMap<FileAt, Same>) {
        self.same = Some(same);
    }

    /// Whether [`Asker::skip_same`] was called.
    pub fn skips_same(&self) -> bool {
        self.same.is_some()
    }

    /// The files [`Asker::skip_same`] left out.
    pub fn into_skipped(self) -> Vec<Same> {
        self.skipped
    }

    /// The files asked about, if [`Asker::skip_same`] leaves each of them out.
    fn take_same(&mut self) -> Option<Vec<Same>> {
        let at = self.asked();
        let same = self.same.as_mut()?;
        (at.iter().all(|at| same.contains_key(at)))
            .then(|| at.iter().filter_map(|at| same.remove(at)).collect())
    }

    /// Records the verdicts that need no asking, up to the next question no answer stands for.
    fn settle(&mut self) {
        while self.verdicts.len() < self.clashes.len() {
            if self.asking().is_none() {
                self.give(Verdict::Put);
                continue;
            }
            if let Some(same) = self.take_same() {
                self.skipped.extend(same);
                let unit = self.unit();
                match self.merging {
                    Some(_) => self.apply(Answer::No),
                    None => self.verdicts.extend(unit.map(|i| match self.clashes[i] {
                        Some(_) => Verdict::Skip,
                        None => Verdict::Put,
                    })),
                }
                continue;
            }
            let standing = match self.kind() {
                Some(Clash::Folder) => self.folders,
                _ => self.files,
            };
            let stands = |&a: &Answer| match a {
                Answer::KeepBoth => self.takes_both(),
                Answer::Yes => self.told || !self.for_good(),
                _ => true,
            };
            match standing.filter(stands) {
                Some(a) => self.apply(a),
                None => return,
            }
        }
    }

    /// Records `verdict` for each item of the unit asked about.
    fn give(&mut self, verdict: Verdict) {
        let all = std::iter::repeat_n(verdict, self.unit().len());
        self.verdicts.extend(all);
    }

    /// Records answer `a` to the question asked.
    fn apply(&mut self, a: Answer) {
        let unit = self.unit();
        let mut clashing = unit.clone().filter_map(|i| self.clashes.get(i)?.as_ref());
        let Some(found) = clashing.next() else {
            return;
        };
        let over = |i: usize, found: &Found| Replacing {
            seen: found.seen,
            folder: found.folder.clone(),
            gone: (self.gone.contains(&(i, None)))
                .then(PathBuf::new)
                .into_iter()
                .collect(),
            keeps: found.clash == Clash::Folder && self.files == Some(Answer::No),
            ..Replacing::default()
        };
        let verdict = match &mut self.merging {
            Some((merge, k)) => {
                let (path, seen) = &found.inside[*k];
                match a {
                    Answer::Yes => {
                        if self.gone.contains(&(unit.start, Some(path.clone()))) {
                            merge.gone.insert(path.clone());
                        }
                        merge.files.insert(path.clone(), *seen);
                    }
                    Answer::KeepBoth => drop(merge.beside.insert(path.clone())),
                    Answer::No => drop(merge.skipped.insert(path.clone())),
                    Answer::Cancel => {}
                }
                *k += 1;
                if *k < found.inside.len() {
                    return;
                }
                Verdict::Replace(std::mem::take(merge))
            }
            None => match a {
                Answer::Yes if unit.len() > 1 => {
                    self.verdicts.extend(unit.map(|i| {
                        let Some(Some(found)) = self.clashes.get(i) else {
                            return Verdict::Put;
                        };
                        Verdict::Replace(over(i, found))
                    }));
                    return;
                }
                Answer::Yes => {
                    let over = over(unit.start, found);
                    if !found.inside.is_empty() {
                        self.merging = Some((over, 0));
                        return;
                    }
                    Verdict::Replace(over)
                }
                Answer::KeepBoth => Verdict::Beside,
                Answer::No | Answer::Cancel => Verdict::Skip,
            },
        };
        self.merging = None;
        self.give(verdict);
    }

    pub fn step(&self) -> Step {
        if self.cancelled {
            return Step::Cancelled;
        }
        match (self.asking(), &self.merging) {
            (Some((index, found)), Some((_, k))) => Step::Ask {
                index,
                clash: Clash::File,
                inside: Some(found.inside[*k].0.clone()),
            },
            (Some((index, found)), None) => Step::Ask {
                index,
                clash: found.clash,
                inside: None,
            },
            (None, _) => Step::Done(self.verdicts.clone()),
        }
    }

    /// Answer the question [`Asker::step`] asked. An answer with nothing
    /// asked, or one the question does not take, changes nothing.
    pub fn answer(&mut self, a: Answer) -> Step {
        let taken = a != Answer::KeepBoth || self.takes_both();
        if self.cancelled || self.asking().is_none() || !taken {
            return self.step();
        }
        match a {
            Answer::Cancel => self.cancelled = true,
            a => {
                self.apply(a);
                self.settle();
            }
        }
        self.step()
    }

    /// [`Asker::answer`] to this question and to each later one of its kind that takes `a`.
    pub fn answer_all(&mut self, a: Answer) -> Step {
        let taken = a != Answer::KeepBoth || self.takes_both();
        if taken && a != Answer::Cancel {
            match self.kind() {
                Some(Clash::File) => {
                    self.told = self.for_good();
                    self.files = Some(a);
                }
                Some(Clash::Folder) => self.folders = Some(a),
                None => {}
            }
        }
        self.answer(a)
    }
}

pub fn size_text(bytes: u64) -> String {
    let full = crate::props::format_size(bytes);
    match full.split_once(" (") {
        Some((short, _)) => short.to_string(),
        None => full,
    }
}

/// The folder the file `under` the merged folder `item` sits in, as the prompt names it: the
/// merged folder's name and the folders below it (`Reports/2024`).
pub fn merge_folder(item: &Path, under: &Path) -> String {
    let mut dir = PathBuf::from(item.file_name().unwrap_or_default());
    dir.extend(under.parent().filter(|up| !up.as_os_str().is_empty()));
    dir.to_string_lossy().into_owned()
}

/// The size line and the modified date for the file at `path`; a file that cannot be read
/// shows neither.
pub fn facts(path: &Path, is_12h: bool) -> (String, String) {
    use std::os::unix::fs::MetadataExt;
    match std::fs::symlink_metadata(path) {
        Ok(m) => (
            size_text(m.len()),
            crate::props::format_time(m.mtime(), is_12h),
        ),
        Err(_) => (String::new(), String::new()),
    }
}

/// The largest files [`same_contents`] reads, and for how long.
const SAME_MAX: u64 = 256 << 20;
const SAME_WITHIN: std::time::Duration = std::time::Duration::from_secs(3);

/// One of the two files [`same_contents`] compares, handed from one read of it to the next.
pub struct Part {
    file: std::fs::File,
    seen: Seen,
    /// What the last read gave, empty at the file's end.
    bytes: Vec<u8>,
}

/// One read of one file, for [`same_contents`]'s `run` to make.
pub type PartRead = Box<dyn FnOnce() -> std::io::Result<Part> + Send>;

/// Whether the files at `a` and `b` hold the same bytes, by reading both. False also when that was
/// not found out: over [`SAME_MAX`] or [`SAME_WITHIN`], `stop` set, a link or anything else that is
/// no regular file, or a file that changed meanwhile or ended before its length. `run` makes each
/// read, given its file.
pub fn same_contents(
    a: &Path,
    b: &Path,
    stop: &std::sync::atomic::AtomicBool,
    run: impl Fn(&Path, PartRead) -> std::io::Result<Part>,
) -> bool {
    let read = same_within(a, b, stop, (SAME_MAX, SAME_WITHIN), run);
    matches!(read, Ok(Bytes::Same(_)))
}

/// Whether each of a photo's `files`, an item's number with the file coming in and the one there,
/// holds the same bytes as that one, for [`Asker::compared`]. One is left out where [`SAME_WITHIN`]
/// for all of them was too short to find out, or it cannot be read. Nothing is read of one file
/// alone.
pub fn alike(files: &[(usize, [PathBuf; 2])]) -> BTreeMap<usize, bool> {
    let end = std::time::Instant::now() + SAME_WITHIN;
    let go = std::sync::atomic::AtomicBool::new(false);
    let same = |[src, dest]: &[PathBuf; 2]| {
        let within = end.saturating_duration_since(std::time::Instant::now());
        match same_within(src, dest, &go, (SAME_MAX, within), |_, read| read()) {
            Ok(Bytes::Same(_)) => Some(true),
            Ok(Bytes::Differ) => Some(false),
            Ok(Bytes::Unread) | Err(_) => None,
        }
    };
    let files = files.iter().filter(|_| files.len() > 1);
    files.filter_map(|(i, f)| Some((*i, same(f)?))).collect()
}

/// What [`same_within`] found.
#[derive(Debug)]
enum Bytes {
    /// The same bytes, with both files as they were.
    Same([Seen; 2]),
    Differ,
    /// Not read to the end.
    Unread,
}

/// [`same_contents`] reading at most `most` bytes for at most `within`.
fn same_within(
    a: &Path,
    b: &Path,
    stop: &std::sync::atomic::AtomicBool,
    (most, within): (u64, std::time::Duration),
    run: impl Fn(&Path, PartRead) -> std::io::Result<Part>,
) -> std::io::Result<Bytes> {
    let end = std::time::Instant::now() + within;
    let open = |p: &Path| {
        let at = p.to_path_buf();
        run(p, Box::new(move || Part::open(&at)))
    };
    let next = |p: &Path, part: Part| {
        let at = p.to_path_buf();
        run(p, Box::new(move || part.next(&at)))
    };
    let (mut x, mut y) = (open(a)?, open(b)?);
    if x.seen.len != y.seen.len {
        return Ok(Bytes::Differ);
    }
    if x.seen.len > most {
        return Ok(Bytes::Unread);
    }
    let mut read = 0;
    loop {
        if stop.load(std::sync::atomic::Ordering::Relaxed) || std::time::Instant::now() >= end {
            return Ok(Bytes::Unread);
        }
        (x, y) = (next(a, x)?, next(b, y)?);
        if x.bytes != y.bytes {
            return Ok(Bytes::Differ);
        }
        if x.bytes.is_empty() {
            return Ok(match read == x.seen.len {
                true => Bytes::Same([x.seen, y.seen]),
                false => Bytes::Unread,
            });
        }
        read += x.bytes.len() as u64;
    }
}

impl Part {
    fn open(path: &Path) -> std::io::Result<Part> {
        let seen = Seen::of(path).ok_or(std::io::ErrorKind::NotFound)?;
        Ok(Part {
            file: crate::ops::open_regular_nofollow(path)?,
            seen,
            bytes: Vec::new(),
        })
    }

    /// The next bytes; at the end, an error when `path` changed since [`Part::open`].
    fn next(mut self, path: &Path) -> std::io::Result<Part> {
        use std::io::Read;
        const STEP: u64 = 1 << 20;
        self.bytes.clear();
        (&mut self.file).take(STEP).read_to_end(&mut self.bytes)?;
        if self.bytes.is_empty() && Seen::of(path) != Some(self.seen) {
            return Err(std::io::Error::other("changed while it was read"));
        }
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_merged_file_is_named_from_the_merged_folder_down() {
        let item = Path::new("/srv/src/Reports");
        assert_eq!(merge_folder(item, Path::new("r.txt")), "Reports");
        assert_eq!(
            merge_folder(item, Path::new("2024/q1/r.txt")),
            "Reports/2024/q1"
        );
    }

    /// The clashes a copy and a Restore of a folder of 40 files, half of them in one inside, meet
    /// under a [`Look`](crate::progress::Look)'s `meter`, and the step count at each entry read.
    fn looked(meter: &std::sync::Arc<crate::progress::Meter>) -> [(Option<Found>, Vec<u64>); 2] {
        [false, true].map(|restore| {
            let t = tempfile::tempdir().unwrap();
            let (src, dest) = (t.path().join("src/Photos"), t.path().join("dest/Photos"));
            for dir in [&src, &dest] {
                std::fs::create_dir_all(dir.join("in")).unwrap();
                for i in 0..20 {
                    std::fs::write(dir.join(format!("{i}")), "x").unwrap();
                    std::fs::write(dir.join(format!("in/{i}")), "x").unwrap();
                }
            }
            crate::testfs::slow::set(&src, std::time::Duration::ZERO);
            let found = crate::progress::metered(meter, || match restore {
                false => clashes([(&*src, DropOp::Copy, false)], dest.parent().unwrap()),
                true => restore_clashes([(&*src, Some(&*dest))]),
            });
            let stirs = crate::testfs::slow::clear(&src);
            let stirs = stirs.into_iter().map(|s| s.expect("under the look"));
            (found.into_iter().next().unwrap(), stirs.collect())
        })
    }

    #[test]
    fn a_look_for_clashes_steps_at_each_entry_of_a_merge() {
        for (found, stirs) in looked(&Default::default()) {
            assert_eq!(found.map(|f| f.inside.len()), Some(40));
            assert_eq!(stirs.len(), 41);
            assert!(stirs.windows(2).all(|w| w[0] < w[1]), "{stirs:?}");
        }
    }

    #[test]
    fn a_cancelled_look_for_clashes_reads_nothing_more() {
        let meter = std::sync::Arc::new(crate::progress::Meter::default());
        meter.cancel();
        for (found, stirs) in looked(&meter) {
            assert_eq!((found, stirs), (None, Vec::new()));
        }
    }

    /// A clash of `kind` over a file seen as `Seen::default()`.
    fn c(kind: Clash) -> Option<Found> {
        Some(Found {
            clash: kind,
            seen: Seen::default(),
            inside: Vec::new(),
            folder: None,
        })
    }

    const R: Verdict = Verdict::Replace(Replacing {
        seen: Seen {
            dev: 0,
            ino: 0,
            mtime: (0, 0),
            ctime: (0, 0),
            len: 0,
            dir: false,
        },
        keeps: false,
        files: BTreeMap::new(),
        beside: BTreeSet::new(),
        skipped: BTreeSet::new(),
        gone: BTreeSet::new(),
        folder: None,
    });

    /// A folder clash whose merge would put files `names` over files.
    fn merging(names: &[&str]) -> Option<Found> {
        Some(Found {
            inside: names
                .iter()
                .map(|n| (PathBuf::from(n), Seen::default()))
                .collect(),
            ..c(Clash::Folder)?
        })
    }

    fn ask(index: usize, clash: Clash, inside: Option<&str>) -> Step {
        Step::Ask {
            index,
            clash,
            inside: inside.map(PathBuf::from),
        }
    }

    /// A merge's Replace with `yes` answered Yes and `no` answered No inside it.
    fn merged(yes: &[&str], no: &[&str]) -> Verdict {
        Verdict::Replace(Replacing {
            seen: Seen::default(),
            keeps: false,
            files: yes
                .iter()
                .map(|n| (PathBuf::from(n), Seen::default()))
                .collect(),
            beside: BTreeSet::new(),
            skipped: no.iter().map(PathBuf::from).collect(),
            gone: BTreeSet::new(),
            folder: None,
        })
    }

    #[test]
    fn only_a_copy_or_move_elsewhere_onto_the_same_kind_asks() {
        let c = |op, app, same, src, dest| clash(op, app, same, src, dest);
        assert_eq!(
            c(DropOp::Copy, false, false, false, Some(false)),
            Some(Clash::File)
        );
        assert_eq!(
            c(DropOp::Move, false, false, true, Some(true)),
            Some(Clash::Folder)
        );
        assert_eq!(c(DropOp::Copy, false, false, false, None), None, "free");
        assert_eq!(
            c(DropOp::Copy, false, true, false, Some(false)),
            None,
            "a copy into its own folder is named Copy of"
        );
        assert_eq!(c(DropOp::Shortcut, false, false, false, Some(false)), None);
        assert_eq!(c(DropOp::Copy, true, false, false, Some(false)), None);
        assert_eq!(
            c(DropOp::Move, false, false, false, Some(true)),
            None,
            "a file onto a folder is an error, not a question"
        );
    }

    #[test]
    fn clash_at_reads_the_disk() {
        let t = tempfile::tempdir().unwrap();
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        std::fs::create_dir_all(a.join("Reports")).unwrap();
        std::fs::create_dir_all(b.join("Reports")).unwrap();
        std::fs::write(a.join("x.txt"), "").unwrap();
        std::fs::write(b.join("x.txt"), "").unwrap();
        std::fs::write(a.join("y.txt"), "").unwrap();
        let at =
            |n: &str, dir: &Path| clash_at(&a.join(n), dir, DropOp::Copy, false).map(|f| f.clash);
        assert_eq!(at("x.txt", &b), Some(Clash::File));
        assert_eq!(at("Reports", &b), Some(Clash::Folder));
        assert_eq!(
            clash_at(&a.join("x.txt"), &b, DropOp::Copy, false).map(|f| f.seen),
            Seen::of(&b.join("x.txt")),
            "the clash keeps what held the name"
        );
        assert_eq!(at("y.txt", &b), None);
        assert_eq!(at("x.txt", &a), None);
    }

    #[test]
    fn a_phone_folder_asks_only_about_a_name_its_listing_holds() {
        use crate::trash::{GADGET_RENAME, UNLISTED};
        let t = tempfile::tempdir().unwrap();
        let (a, phone) = (t.path().join("a"), t.path().join("phone"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&phone).unwrap();
        std::fs::write(a.join("a.txt"), "new").unwrap();
        std::fs::write(phone.join("a.txt"), "renamed away").unwrap();
        GADGET_RENAME.set(Some(|_: &Path, _: &Path| None));
        let asks = || clash_at(&a.join("a.txt"), &phone, DropOp::Copy, false).map(|f| f.clash);
        let listed = asks();
        UNLISTED.set(Some("a.txt".into()));
        let unlisted = asks();
        UNLISTED.set(None);
        GADGET_RENAME.set(None);
        assert_eq!(listed, Some(Clash::File));
        assert_eq!(unlisted, None, "a lookup that still answers asks nothing");
    }

    /// Two items of one batch with the same name: only the first asks,
    /// files and folders alike; the second lands numbered.
    #[test]
    fn a_batch_asks_once_per_name() {
        let t = tempfile::tempdir().unwrap();
        let (a, b, dest) = (
            t.path().join("a"),
            t.path().join("b"),
            t.path().join("dest"),
        );
        for d in [&a, &b] {
            std::fs::create_dir_all(d.join("Reports")).unwrap();
            std::fs::write(d.join("x.txt"), "").unwrap();
        }
        std::fs::create_dir_all(dest.join("Reports")).unwrap();
        std::fs::write(dest.join("x.txt"), "").unwrap();
        let paths = [
            a.join("x.txt"),
            b.join("x.txt"),
            a.join("Reports"),
            b.join("Reports"),
        ];
        let got: Vec<_> = clashes(
            paths.iter().map(|p| (p.as_path(), DropOp::Copy, false)),
            &dest,
        )
        .into_iter()
        .map(|f| f.map(|f| f.clash))
        .collect();
        assert_eq!(got, [Some(Clash::File), None, Some(Clash::Folder), None]);
    }

    #[test]
    fn a_large_batch_looks_up_only_the_names_a_folder_of_its_size_lists() {
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        for d in [&src, &dest] {
            std::fs::create_dir(d).unwrap();
        }
        let paths: Vec<_> = (0..70).map(|n| src.join(format!("IMG_{n}.JPG"))).collect();
        for path in &paths {
            std::fs::write(path, "").unwrap();
        }
        for name in ["IMG_7.JPG", "img_8.jpg"] {
            std::fs::write(dest.join(name), "").unwrap();
        }
        let found = |dest: &Path| -> Vec<usize> {
            let items = paths.iter().map(|p| (p.as_path(), DropOp::Move, false));
            let got = clashes(items, dest);
            (0..got.len()).filter(|&i| got[i].is_some()).collect()
        };
        assert_eq!(found(&dest), [7], "img_8.jpg is another name here");
        assert_eq!(found(&t.path().join("none")), [0; 0]);

        // Whether a name that comes after the batch looked at the folder is told by a lookup.
        let late = dest.join("IMG_9.JPG");
        let looks_up = |count| {
            let names = crate::trash::Names::of_batch(&dest, count);
            std::fs::write(&late, "").unwrap();
            let taken = names.taken(&late).unwrap();
            std::fs::remove_file(&late).unwrap();
            taken
        };
        assert!(!looks_up(70), "listed");
        assert!(looks_up(2), "a small batch");
        std::fs::write(dest.join("\u{c9}t\u{e9}.jpg"), "").unwrap();
        assert!(!looks_up(70), "an accent is no ASCII letter");
        for name in ["\u{df}", "\u{1e9e}", "\u{17f}", "\u{212a}", "\u{fb01}"] {
            std::fs::write(dest.join(name), "").unwrap();
            assert!(looks_up(70), "{name} may stand for ASCII letters");
            std::fs::remove_file(dest.join(name)).unwrap();
        }
        for n in 0..70 * 32 {
            std::fs::write(dest.join(format!("{n}")), "").unwrap();
        }
        assert!(looks_up(70), "a folder far larger than the batch");
        assert_eq!(found(&dest), [7]);
    }

    #[test]
    fn clash_at_takes_a_linked_source_as_a_link_and_resolves_the_folder() {
        let t = tempfile::tempdir().unwrap();
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        std::fs::create_dir_all(a.join("real")).unwrap();
        std::fs::create_dir_all(b.join("Reports")).unwrap();
        std::os::unix::fs::symlink(a.join("real"), a.join("Reports")).unwrap();
        for op in [DropOp::Copy, DropOp::Move] {
            let at = clash_at(&a.join("Reports"), &b, op, false);
            assert_eq!(at, None, "a link onto a folder numbers, so it never asks");
        }
        std::os::unix::fs::symlink(&b, t.path().join("via")).unwrap();
        std::fs::write(b.join("x.txt"), "").unwrap();
        let beside =
            clash_at(&b.join("x.txt"), &t.path().join("via"), DropOp::Copy, false).map(|f| f.clash);
        assert_eq!(beside, None);
    }

    /// Items without a clash go through; each clash waits for its
    /// answer, in item order.
    #[test]
    fn yes_and_no_answer_one_clash_each() {
        let mut a = Asker::new(vec![None, c(Clash::File), None, c(Clash::Folder)]);
        assert_eq!(a.step(), ask(1, Clash::File, None));
        assert_eq!(a.answer(Answer::No), ask(3, Clash::Folder, None));
        assert_eq!(
            a.answer(Answer::Yes),
            Step::Done(vec![Verdict::Put, Verdict::Skip, Verdict::Put, R])
        );
    }

    #[test]
    fn keep_both_puts_the_item_beside_the_one_there() {
        let mut a = Asker::new(vec![c(Clash::File), c(Clash::File)]);
        assert_eq!(a.answer(Answer::KeepBoth), ask(1, Clash::File, None));
        assert_eq!(
            a.answer(Answer::No),
            Step::Done(vec![Verdict::Beside, Verdict::Skip])
        );
    }

    /// Two photos with two files each: the first's raw file and edits are there, then the second's
    /// photo and raw file. Then a photo alone, and one alone whose name is free.
    fn photos() -> Asker {
        let taken = || c(Clash::File);
        let clashes = vec![
            None,
            taken(),
            taken(),
            taken(),
            taken(),
            None,
            taken(),
            None,
        ];
        let along = [false, true, true, false, true, true, false, false];
        Asker::new(clashes).together(along.into())
    }

    #[test]
    fn a_photo_and_its_files_are_asked_about_once_and_share_the_answer() {
        use Verdict::{Beside, Put, Skip};
        for (answer, [free, taken]) in [
            (Answer::No, [Skip, Skip]),
            (Answer::KeepBoth, [Beside, Beside]),
            (Answer::Yes, [Put, R]),
        ] {
            let all = |v: [&Verdict; 7]| {
                let mut all: Vec<_> = v.into_iter().cloned().collect();
                all.push(Put);
                Step::Done(all)
            };
            let (f, t) = (&free, &taken);
            let mut a = photos();
            assert_eq!(a.step(), ask(1, Clash::File, None), "the photo is free");
            assert_eq!(a.others(), (2, 1));
            assert_eq!(a.answer(answer), ask(3, Clash::File, None));
            assert_eq!(a.others(), (2, 1));
            assert_eq!(a.answer(Answer::No), ask(6, Clash::File, None));
            assert_eq!((a.others(), a.repeats()), ((0, 0), false));
            let one = [f, t, t, &Skip, &Skip, &Skip, t];
            assert_eq!(a.answer(answer), all(one), "{answer:?}");
            let every = [f, t, t, t, t, f, t];
            assert_eq!(photos().answer_all(answer), all(every), "{answer:?}");
        }
        assert_eq!(photos().answer(Answer::Cancel), Step::Cancelled);
    }

    /// Yes must not put a file over one that differs under a question that shows another.
    #[test]
    fn the_question_is_about_the_first_file_of_a_photo_not_known_to_be_the_same() {
        for (found, asked, differing) in [
            (&[(1, true), (2, false)][..], 2, (vec![], 0)),
            (&[(1, false), (2, false)], 1, (vec![2], 0)),
            (&[(1, false), (2, true)], 1, (vec![], 0)),
            (&[(1, true), (2, true)], 1, (vec![], 0)),
            (&[(1, true)], 2, (vec![], 0)),
            (&[(1, false)], 1, (vec![], 1)),
            (&[(2, false)], 1, (vec![2], 0)),
        ] {
            let mut a = photos();
            assert_eq!(a.asked(), [(1, None), (2, None)]);
            a.compared(found.iter().copied().collect());
            assert_eq!(a.step(), ask(asked, Clash::File, None), "{found:?}");
            assert_eq!(a.others_differing(), differing, "{found:?}");
            assert_eq!(a.others(), (2, 1));
            assert_eq!(a.answer(Answer::Yes), ask(3, Clash::File, None));
            assert_eq!(a.verdicts, [Verdict::Put, R, R]);
        }
    }

    #[test]
    fn a_photo_is_skipped_as_the_same_only_when_each_of_its_files_there_is() {
        use Verdict::{Put, Skip};
        let mut a = photos();
        let later: Vec<_> = a.later_files().into_iter().map(|(i, _)| i).collect();
        assert_eq!(later, [3, 4, 6], "not the other file of the photo asked");
        let same = |of: &[usize]| {
            let same = |&i: &usize| {
                let [src, dest] = ["src", "dest"].map(|d| PathBuf::from(format!("{d}{i}")));
                let seen = [Seen::default(); 2];
                ((i, None), Same { src, dest, seen })
            };
            of.iter().map(same).collect::<BTreeMap<_, _>>()
        };
        a.skip_same(same(&[3, 6]));
        assert_eq!(
            a.answer(Answer::Yes),
            ask(3, Clash::File, None),
            "4 differs"
        );
        assert_eq!(
            a.answer(Answer::Yes),
            Step::Done(vec![Put, R, R, R, R, Put, Skip, Put])
        );
        assert_eq!(a.into_skipped().len(), 1);

        let mut a = photos();
        a.skip_same(same(&[3, 4, 6]));
        assert_eq!(
            a.answer(Answer::Yes),
            Step::Done(vec![Put, R, R, Skip, Skip, Put, Skip, Put]),
            "the file not there goes beside the same two"
        );
        let skipped: Vec<_> = a.into_skipped().into_iter().map(|s| s.src).collect();
        assert_eq!(skipped, ["src3", "src4", "src6"].map(PathBuf::from));

        let whole = [Clash::File; 3].map(c);
        let mut a = Asker::new(whole.into()).together([false, false, true].into());
        a.skip_same(same(&[1, 2]));
        assert_eq!(a.answer(Answer::Yes), Step::Done(vec![R, Skip, Skip]));
    }

    /// Keep both on a file inside a merge lists it to land beside the file there, and the merge
    /// asks on about the next file.
    #[test]
    fn keep_both_inside_a_merge_puts_that_file_beside() {
        let mut a = Asker::new(vec![merging(&["a.txt", "q1/b.txt"]), c(Clash::File)]);
        a.answer(Answer::Yes);
        assert_eq!(
            a.answer(Answer::KeepBoth),
            ask(0, Clash::File, Some("q1/b.txt"))
        );
        assert_eq!(a.answer(Answer::Yes), ask(1, Clash::File, None));
        let Step::Done(v) = a.answer(Answer::No) else {
            panic!("all asked");
        };
        let Verdict::Replace(r) = &v[0] else {
            panic!("the folder merges: {v:?}");
        };
        assert_eq!(r.files.keys().collect::<Vec<_>>(), [Path::new("q1/b.txt")]);
        assert_eq!(r.beside, BTreeSet::from([PathBuf::from("a.txt")]));
        assert_eq!(v[1], Verdict::Skip);
    }

    /// A folder's Yes asks about each file inside it the merge would put over a file, and only
    /// the files answered Yes are replaced; a folder's No asks nothing inside.
    #[test]
    fn a_merged_folder_asks_for_each_file_inside() {
        let mut a = Asker::new(vec![
            merging(&["a.txt", "q1/b.txt", "c.txt"]),
            c(Clash::File),
        ]);
        assert_eq!(a.step(), ask(0, Clash::Folder, None));
        assert_eq!(a.answer(Answer::Yes), ask(0, Clash::File, Some("a.txt")));
        assert_eq!(a.answer(Answer::Yes), ask(0, Clash::File, Some("q1/b.txt")));
        assert_eq!(a.answer(Answer::No), ask(0, Clash::File, Some("c.txt")));
        assert_eq!(a.answer(Answer::Yes), ask(1, Clash::File, None));
        assert_eq!(
            a.answer(Answer::No),
            Step::Done(vec![
                merged(&["a.txt", "c.txt"], &["q1/b.txt"]),
                Verdict::Skip
            ])
        );

        let mut a = Asker::new(vec![merging(&["a.txt"]), c(Clash::File)]);
        assert_eq!(
            a.answer(Answer::No),
            ask(1, Clash::File, None),
            "no file asked"
        );
    }

    /// An answer for all on a file inside a merge stands for the files still to come there, on
    /// the batch's later files and in its later merges, while the answers given before stay.
    #[test]
    fn an_answer_for_all_files_leaves_the_folders_to_be_asked() {
        let batch = || {
            vec![
                merging(&["a.txt", "b.txt", "c.txt"]),
                c(Clash::File),
                None,
                merging(&["d.txt"]),
            ]
        };
        let beside = |names: &[&str], no: &[&str]| {
            let Verdict::Replace(mut r) = merged(&[], no) else {
                panic!("a merge replaces");
            };
            r.beside.extend(names.iter().map(PathBuf::from));
            Verdict::Replace(r)
        };
        let keeping = |verdict| match verdict {
            Verdict::Replace(r) => Verdict::Replace(Replacing { keeps: true, ..r }),
            other => other,
        };
        for (all, first, file, last) in [
            (
                Answer::Yes,
                merged(&["b.txt", "c.txt"], &["a.txt"]),
                R,
                merged(&["d.txt"], &[]),
            ),
            (
                Answer::No,
                merged(&[], &["a.txt", "b.txt", "c.txt"]),
                Verdict::Skip,
                keeping(merged(&[], &["d.txt"])),
            ),
            (
                Answer::KeepBoth,
                beside(&["b.txt", "c.txt"], &["a.txt"]),
                Verdict::Beside,
                beside(&["d.txt"], &[]),
            ),
        ] {
            let mut a = Asker::new(batch());
            a.answer(Answer::Yes);
            a.answer(Answer::No);
            assert!(a.repeats(), "c.txt may ask");
            assert_eq!(
                a.answer_all(all),
                ask(3, Clash::Folder, None),
                "{all:?} for files answers no folder"
            );
            assert_eq!(
                a.answer(Answer::Yes),
                Step::Done(vec![first, file, Verdict::Put, last]),
                "{all:?}"
            );
        }
    }

    /// An answer for all on a folder stands for the later folders alone: each file inside a merge,
    /// and each file of the batch, is still asked about.
    #[test]
    fn an_answer_for_all_folders_answers_no_file() {
        let mut a = Asker::new(vec![
            merging(&["a.txt"]),
            merging(&["b.txt"]),
            c(Clash::File),
        ]);
        assert_eq!(
            a.answer_all(Answer::Yes),
            ask(0, Clash::File, Some("a.txt"))
        );
        assert_eq!(a.answer(Answer::No), ask(1, Clash::File, Some("b.txt")));
        assert_eq!(a.answer(Answer::Yes), ask(2, Clash::File, None));
        assert_eq!(
            a.answer(Answer::No),
            Step::Done(vec![
                merged(&[], &["a.txt"]),
                merged(&["b.txt"], &[]),
                Verdict::Skip
            ])
        );

        let mut a = Asker::new(vec![merging(&["a.txt"]), c(Clash::File), c(Clash::Folder)]);
        assert_eq!(a.answer_all(Answer::No), ask(1, Clash::File, None));
        assert_eq!(
            a.answer(Answer::Yes),
            Step::Done(vec![Verdict::Skip, R, Verdict::Skip])
        );
    }

    /// Keep both for all stops at a question that does not take it, which is asked; there it is no
    /// answer.
    #[test]
    fn keep_both_for_all_asks_where_it_cannot_be_done() {
        let batch = vec![c(Clash::File), merging(&["a.txt"]), c(Clash::File)];
        let mut a = Asker::new(batch.clone()).keeping(KeepBoth::Items);
        assert!(a.takes_both());
        assert_eq!(a.answer_all(Answer::KeepBoth), ask(1, Clash::Folder, None));
        assert_eq!(a.answer(Answer::Yes), ask(1, Clash::File, Some("a.txt")));
        assert!(!a.takes_both());
        for refused in [Asker::answer, Asker::answer_all] {
            assert_eq!(
                refused(&mut a, Answer::KeepBoth),
                ask(1, Clash::File, Some("a.txt"))
            );
        }
        assert_eq!(
            a.answer(Answer::No),
            Step::Done(vec![
                Verdict::Beside,
                merged(&[], &["a.txt"]),
                Verdict::Beside
            ]),
            "the last file takes the answer that stands"
        );
        assert!(!Asker::new(batch).keeping(KeepBoth::Never).takes_both());
    }

    #[test]
    fn a_yes_for_all_covers_a_file_gone_for_good_only_once_a_question_said_so() {
        let files = || {
            vec![
                c(Clash::File),
                c(Clash::File),
                c(Clash::File),
                c(Clash::File),
            ]
        };
        let gone = BTreeSet::from([(1, None), (3, None)]);
        let mut a = Asker::new(files()).losing(gone);
        assert!(!a.for_good());
        assert_eq!(a.answer_all(Answer::Yes), ask(1, Clash::File, None));
        assert!(a.for_good());
        let Step::Done(verdicts) = a.answer_all(Answer::Yes) else {
            panic!("the rest is answered");
        };
        let said = verdicts.iter().map(|v| match v {
            Verdict::Replace(over) => over.gone.contains(Path::new("")),
            _ => panic!("{v:?}"),
        });
        assert_eq!(said.collect::<Vec<_>>(), [false, true, false, true]);
    }

    /// Two folders and a file of 8 KiB over older ones, `old` bytes each.
    fn refresh(t: &Path, old: u64) -> (Vec<Option<Found>>, Vec<PathBuf>) {
        let files = ["R/a", "R/in/b", "R/new", "S/c", "d"];
        for (dir, len) in [("src", 8192), ("dest", old)] {
            for name in files {
                let path = t.join(dir).join(name);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                if (dir, name) != ("dest", "R/new") {
                    std::fs::File::create(path).unwrap().set_len(len).unwrap();
                }
            }
        }
        let srcs: Vec<_> = ["R", "S", "d"].map(|n| t.join("src").join(n)).into();
        let items = srcs.iter().map(|p| (p.as_path(), DropOp::Copy, false));
        (clashes(items, &t.join("dest")), srcs)
    }

    #[test]
    fn what_a_batch_replaces_past_a_limit_is_gone_for_good_and_its_box_says_so() {
        let at = |i: usize, under: &str| (i, (!under.is_empty()).then(|| PathBuf::from(under)));
        let all = || vec![at(0, "a"), at(0, "in/b"), at(1, "c"), at(2, "")];
        let t = tempfile::tempdir().unwrap();
        let (found, srcs) = refresh(t.path(), 8192);
        let bins = crate::trash::Bins::new(t.path().join("Trash"), Vec::new());
        let cap = bins.room_in(t.path()).unwrap().1;
        let puts = |op| {
            let dest = |src: &Path| t.path().join("dest").join(src.file_name().unwrap());
            let puts = srcs.iter().map(|src| (src.as_path(), op, dest(src)));
            puts.collect::<Vec<Put>>()
        };
        // The files of a merge and the batch's others count together.
        let sized = |len: u64| {
            let mut found = found.clone();
            for f in found.iter_mut().flatten() {
                f.inside.iter_mut().for_each(|(_, seen)| seen.len = len);
                f.seen.len = len;
            }
            found
        };
        for (len, kept) in [
            (cap / 4, 4),
            (cap / 3, 3),
            (cap / 2, 2),
            (cap, 1),
            (cap + 1, 0),
        ] {
            let gone = gone_for_good(
                &sized(len),
                &puts(DropOp::Move),
                Some(&bins),
                |_| None,
                COUNT_WITHIN,
            );
            assert_eq!(
                gone,
                BTreeSet::from_iter(all().split_off(kept)),
                "{kept} fit the bin"
            );
        }
        // 20 KiB for R/new and three folders (R, in, S), 8 KiB more while a file is written, and
        // 8 KiB for each old file kept.
        let free = |kib: u64| {
            let room = move |_: &Path| Some(kib << 10);
            gone_for_good(&found, &puts(DropOp::Copy), Some(&bins), room, COUNT_WITHIN)
        };
        for (kib, kept) in [(28 + 32, 4), (28 + 31, 3), (28 + 8, 1), (28 + 7, 0), (1, 0)] {
            assert_eq!(
                free(kib),
                BTreeSet::from_iter(all().split_off(kept)),
                "{kib} KiB free"
            );
        }
        let renames = gone_for_good(
            &found,
            &puts(DropOp::Move),
            Some(&bins),
            |_| Some(0),
            COUNT_WITHIN,
        );
        // Those past the limit of the bin give up their room, so only R/a is to be kept beside.
        let (large, copies) = (sized(cap), puts(DropOp::Copy));
        let beside = |free: u64| {
            gone_for_good(&large, &copies, Some(&bins), |_| Some(free), COUNT_WITHIN).len()
        };
        assert_eq!((beside((28 + 8) << 10), beside((28 + 7) << 10)), (3, 4));

        // A source that answers slowly is not waited for.
        SLOW_LOOK.set(std::time::Duration::from_millis(50));
        let started = std::time::Instant::now();
        let within = std::time::Duration::from_millis(120);
        let slow = gone_for_good(&found, &copies, Some(&bins), |_| Some(0), within);
        SLOW_LOOK.set(std::time::Duration::ZERO);
        assert!(
            started.elapsed() < std::time::Duration::from_millis(400),
            "of 9 looks"
        );
        assert_eq!(slow, [].into(), "there is taken to be room");

        assert_eq!(renames, [].into(), "a rename needs no room");

        let mut asker = Asker::new(found.clone()).losing(free(28 + 8));
        asker.answer_all(Answer::Yes);
        assert!(!asker.for_good(), "the first file goes to the bin");
        asker.answer_all(Answer::Yes);
        assert!(
            asker.for_good(),
            "a Yes for all stops at the next, whose box says so"
        );
        assert_eq!(
            every_file(&found),
            BTreeSet::from_iter(all()),
            "in a zip each is"
        );
    }

    /// The room of the drive that a link leads to counts, not that of the drive the link is on.
    #[test]
    fn a_put_through_a_link_needs_room_on_the_drive_it_leads_to() {
        let (t, far) = crate::testfs::two_drives();
        std::os::unix::fs::symlink(far.path(), t.path().join("link")).unwrap();
        let near = t.path().join("near");
        std::fs::create_dir(&near).unwrap();
        for file in [near.join("a"), far.path().join("a"), far.path().join("b")] {
            std::fs::write(file, [0; 8192]).unwrap();
        }
        let bins = crate::trash::Bins::new(
            t.path().join("Trash"),
            [t.path(), far.path()].map(Path::to_path_buf).into(),
        );
        let lost = |src: PathBuf, dest: PathBuf| {
            let found = vec![c(Clash::File).map(|found| Found {
                seen: Seen::of(&dest).unwrap(),
                ..found
            })];
            let puts = [(src.as_path(), DropOp::Move, dest)];
            !gone_for_good(&found, &puts, Some(&bins), |_| Some(0), COUNT_WITHIN).is_empty()
        };
        let through = |name: &str| t.path().join("link").join(name);
        assert!(
            lost(near.join("a"), through("a")),
            "a copy to the far drive"
        );
        assert!(!lost(far.path().join("b"), through("a")), "a rename there");
    }

    #[test]
    fn a_file_is_gone_for_good_where_its_drive_has_no_bin_or_one_too_small() {
        let t = tempfile::tempdir().unwrap();
        let puts = ["small", "big"].map(|n| (Path::new(n), DropOp::Copy, t.path().join(n)));
        let clashes = [10, 1 << 50].map(|len| {
            let found = c(Clash::File)?;
            let seen = Seen { len, ..found.seen };
            Some(Found { seen, ..found })
        });
        let mut bins = crate::trash::Bins::new(t.path().join("Trash"), Vec::new());
        let gone = |bins: Option<&_>| gone_for_good(&clashes, &puts, bins, |_| None, COUNT_WITHIN);
        assert_eq!(gone(Some(&bins)), [(1, None)].into());
        assert_eq!(gone(None), [(0, None), (1, None)].into());
        bins.policy.global.remove_immediately = true;
        assert_eq!(gone(Some(&bins)), [(0, None), (1, None)].into());
    }

    #[test]
    fn a_restore_loses_the_files_its_bin_does_not_take() {
        let t = tempfile::tempdir().unwrap();
        let drive = t.path().join("STICK");
        std::fs::create_dir_all(drive.join("D/sub")).unwrap();
        std::fs::create_dir_all(t.path().join("D/sub")).unwrap();
        let home = t.path().join("Trash");
        let mut bins =
            crate::trash::Bins::new(home.clone(), vec![t.path().to_path_buf(), drive.clone()]);
        let sized = |clash, len: u64| {
            let mut found = c(clash)?;
            found.seen.len = len;
            found.inside = match clash {
                Clash::File => Vec::new(),
                Clash::Folder => vec![
                    ("sub/big".into(), found.seen),
                    ("a".into(), Seen::default()),
                ],
            };
            Some(found)
        };
        let clashes = [
            sized(Clash::File, 1 << 50),
            None,
            sized(Clash::Folder, 1 << 50),
        ];
        let lost = |bins: &crate::trash::Bins, bin: &Path, at: &Path| {
            let to = [at.join("x"), at.join("y"), at.join("D")];
            let files = ["x", "y", "D"].map(|n| bin.join("files").join(n));
            let items = files.iter().zip(&to);
            losses_in(
                bins,
                &clashes,
                items.map(|(f, to)| (f.as_path(), Some(to.as_path()))),
            )
        };
        let inside = |under: &str| (2, Some(PathBuf::from(under)));
        assert_eq!(
            lost(&bins, &home, t.path()),
            [(0, None), inside("sub/big")].into()
        );
        let stick = drive.join(".Trash-1");
        assert!(lost(&bins, &stick, &drive).is_empty());
        bins.policy.global.remove_immediately = true;
        let all: BTreeSet<_> = [(0, None), inside("a"), inside("sub/big")].into();
        assert_eq!(lost(&bins, &home, t.path()), all);
        assert_eq!(lost(&bins, &stick, &drive), all);
    }

    #[test]
    fn the_look_at_the_bins_steps_per_folder_and_ends_once_it_is_given_up() {
        let t = tempfile::tempdir().unwrap();
        let bins = crate::trash::Bins::new(t.path().join("Trash"), Vec::new());
        let puts = ["a/x", "b/x", "b/y"].map(|n| (Path::new(n), DropOp::Copy, t.path().join(n)));
        let clashes = [0; 3].map(|_| {
            let found = c(Clash::File)?;
            let seen = Seen {
                len: 1 << 50,
                ..found.seen
            };
            Some(Found { seen, ..found })
        });
        let meter = std::sync::Arc::new(crate::progress::Meter::default());
        let look = || {
            crate::progress::metered(&meter, || {
                gone_for_good(&clashes, &puts, Some(&bins), |_| None, COUNT_WITHIN).len()
            })
        };
        let before = meter.stirring().0;
        assert_eq!(look(), 3);
        assert!(meter.stirring().0 >= before + 2, "a and b");
        meter.cancel();
        assert_eq!(look(), 0);
    }

    /// Cancel stops the batch whatever stands, and stands for nothing itself.
    #[test]
    fn cancel_for_all_is_a_cancel() {
        let mut a = Asker::new(vec![c(Clash::File), c(Clash::File)]);
        assert_eq!(a.answer_all(Answer::Cancel), Step::Cancelled);
        assert_eq!(a.answer_all(Answer::Yes), Step::Cancelled);
    }

    /// An answer for all is offered only while a later question of the same kind may follow.
    #[test]
    fn the_last_question_of_a_kind_repeats_nothing() {
        let (file, folder) = (|| c(Clash::File), || c(Clash::Folder));
        for (batch, repeats) in [
            (vec![file()], false),
            (vec![file(), None], false),
            (vec![file(), folder()], false),
            (vec![folder(), file()], false),
            (vec![file(), None, file()], true),
            (vec![folder(), folder()], true),
            (vec![file(), merging(&["a.txt"])], true),
            (vec![merging(&["a.txt", "b.txt"])], false),
            (vec![None], false),
        ] {
            assert_eq!(Asker::new(batch.clone()).repeats(), repeats, "{batch:?}");
        }
        let mut a = Asker::new(vec![merging(&["a.txt", "b.txt"])]);
        a.answer(Answer::Yes);
        assert!(a.repeats(), "b.txt follows");
        a.answer(Answer::Yes);
        assert!(!a.repeats(), "b.txt is the last");
    }

    /// Cancel on a file inside a merge stops the whole batch.
    #[test]
    fn cancel_inside_a_merge_stops_the_batch() {
        let mut a = Asker::new(vec![merging(&["a.txt", "b.txt"]), None]);
        a.answer(Answer::Yes);
        assert_eq!(a.answer(Answer::Cancel), Step::Cancelled);
    }

    /// A folder clash lists, from the disk, the files inside its merge would put over a file:
    /// not a file only one side has, nor a file meeting a folder.
    #[test]
    fn a_folder_clash_lists_the_files_its_merge_would_replace() {
        let t = tempfile::tempdir().unwrap();
        let (a, b) = (t.path().join("a/R"), t.path().join("b/R"));
        for d in [&a, &b] {
            std::fs::create_dir_all(d.join("q1/deep")).unwrap();
            std::fs::write(d.join("same.txt"), "").unwrap();
            std::fs::write(d.join("q1/deep/low.txt"), "").unwrap();
        }
        std::fs::write(a.join("mine.txt"), "").unwrap();
        std::fs::write(b.join("theirs.txt"), "").unwrap();
        std::fs::write(a.join("odd"), "").unwrap();
        std::fs::create_dir(b.join("odd")).unwrap();
        let found = clash_at(&a, &t.path().join("b"), DropOp::Copy, false).expect("a clash");
        assert_eq!(found.clash, Clash::Folder);
        let inside: Vec<(PathBuf, Option<Seen>)> = found
            .inside
            .into_iter()
            .map(|(p, seen)| (p, Some(seen)))
            .collect();
        assert_eq!(
            inside,
            [
                (
                    "q1/deep/low.txt".into(),
                    Seen::of(&b.join("q1/deep/low.txt"))
                ),
                ("same.txt".into(), Seen::of(&b.join("same.txt"))),
            ]
        );
    }

    #[test]
    fn cancel_stops_the_whole_batch() {
        let mut a = Asker::new(vec![None, c(Clash::File), c(Clash::File)]);
        assert_eq!(a.answer(Answer::Yes), a.step());
        assert_eq!(a.answer(Answer::Cancel), Step::Cancelled);
        assert_eq!(a.answer(Answer::Yes), Step::Cancelled, "nothing after");
    }

    /// A file is still what was seen only unchanged; a folder stays the
    /// same folder while its contents change.
    #[test]
    fn a_file_must_be_unchanged_and_a_folder_only_the_same() {
        let t = tempfile::tempdir().unwrap();
        let (f, d) = (t.path().join("f.txt"), t.path().join("d"));
        std::fs::write(&f, "one").unwrap();
        std::fs::create_dir(&d).unwrap();
        let (sf, sd) = (Seen::of(&f).unwrap(), Seen::of(&d).unwrap());
        assert!(sf.still(&f) && sd.still(&d));
        std::fs::write(d.join("new.txt"), "").unwrap();
        assert!(
            sd.still(&d),
            "a folder whose contents changed is the same folder"
        );
        assert_eq!(
            sf.renumbered().now(&f),
            Some(sf),
            "another inode number alone is no change, and the one it has now counts"
        );
        assert!(!sd.renumbered().still(&d), "another folder");
        std::fs::write(&f, "two!").unwrap();
        assert!(!sf.still(&f), "a rewritten file is not what was seen");
        assert!(!sf.renumbered().still(&f));
        std::fs::remove_dir_all(&d).unwrap();
        std::fs::write(&d, "a file now").unwrap();
        assert!(
            !sd.still(&d),
            "a file where the folder was is not the folder"
        );
        std::fs::remove_file(&d).unwrap();
        assert!(!sd.still(&d), "nothing there is not the folder");
    }

    #[test]
    fn only_files_read_to_the_end_with_equal_bytes_are_the_same() {
        use std::sync::atomic::AtomicBool;
        use std::time::Duration;
        let t = tempfile::tempdir().unwrap();
        let file = |name: &str, body: &[u8]| {
            let p = t.path().join(name);
            std::fs::write(&p, body).unwrap();
            p
        };
        let long = vec![7; 2500 << 10];
        let mut last = long.clone();
        *last.last_mut().unwrap() = 8;
        let (a, b) = (file("a", &long), file("b", &long));
        let (other, short) = (file("other", &last), file("short", &long[1..]));
        let link = t.path().join("link");
        std::os::unix::fs::symlink(&a, &link).unwrap();
        let go = AtomicBool::new(false);
        let run = |_: &Path, read: PartRead| read();
        assert!(same_contents(&a, &b, &go, run));
        assert!(same_contents(&file("e", b""), &file("f", b""), &go, run));
        for (p, why) in [
            (&other, "the last byte differs"),
            (&short, "a shorter file"),
            (&link, "a link"),
            (&t.path().join("gone"), "no file"),
            (&t.path().to_path_buf(), "a folder"),
        ] {
            assert!(!same_contents(&a, p, &go, run), "{why}");
            assert!(!same_contents(p, &a, &go, run), "{why}");
        }
        let gone = t.path().join("gone");
        let files = [&b, &other, &short, &gone].map(|p| [a.clone(), p.clone()]);
        let files: Vec<_> = files.into_iter().enumerate().collect();
        let found = BTreeMap::from([(0, true), (1, false), (2, false)]);
        assert_eq!(alike(&files), found, "nothing is said of one not read");
        assert!(alike(&files[..1]).is_empty(), "one alone is not read");
        let within = |most, time| {
            let read = same_within(&a, &b, &go, (most, time), run).unwrap();
            matches!(read, Bytes::Same(_))
        };
        let (len, time) = (long.len() as u64, Duration::from_secs(60));
        assert!(within(len, time));
        assert!(!within(len - 1, time), "over the size read");
        assert!(!within(len, Duration::ZERO), "out of time");
        assert!(
            !same_contents(&a, &b, &AtomicBool::new(true), run),
            "stopped"
        );

        let ends_early = |_: &Path, read: PartRead| {
            use std::io::Seek;
            let mut part = read()?;
            if part.file.stream_position()? > 1 << 20 {
                part.bytes.clear();
            }
            Ok(part)
        };
        assert!(
            !same_contents(&a, &other, &go, ends_early),
            "reads that end before the byte that differs"
        );

        // Each read is made for the file it reads.
        let hung = |p: &Path, read: PartRead| match p == b {
            true => Err(std::io::ErrorKind::TimedOut.into()),
            false => read().inspect(|part| assert_eq!(Some(part.seen), Seen::of(&a))),
        };
        assert!(!same_contents(&a, &b, &go, hung));
        assert!(!same_contents(&b, &a, &go, hung));
    }

    /// `src` and `dest` as they are, taken for the same.
    fn same(src: &Path, dest: &Path) -> Same {
        let seen = [src, dest].map(|p| Seen::of(p).unwrap_or_default());
        Same {
            src: src.to_path_buf(),
            dest: dest.to_path_buf(),
            seen,
        }
    }

    /// The later files found the same are answered No without being asked about, whatever answer
    /// stands for all files, and the rest is asked about or takes that answer.
    #[test]
    fn later_files_found_the_same_are_skipped_unasked() {
        let file = |i: usize| (i, None);
        let inside = |p: &str| (2, Some(PathBuf::from(p)));
        let batch = || {
            Asker::new(vec![
                c(Clash::File),
                c(Clash::File),
                merging(&["x", "y"]),
                c(Clash::File),
            ])
        };
        let found = || {
            let of = |n: &str| same(Path::new(n), Path::new("there"));
            BTreeMap::from([(file(1), of("b")), (inside("x"), of("x"))])
        };
        let mut a = batch();
        assert_eq!(
            a.later_files(),
            [file(1), inside("x"), inside("y"), file(3)]
        );
        assert!(!a.skips_same());
        a.skip_same(found());
        assert!(a.skips_same());
        assert_eq!(a.answer(Answer::No), ask(2, Clash::Folder, None));
        assert_eq!(a.answer(Answer::Yes), ask(2, Clash::File, Some("y")));
        assert_eq!(a.later_files(), [file(3)]);
        assert_eq!(a.answer(Answer::Yes), ask(3, Clash::File, None));
        assert_eq!(
            a.answer(Answer::No),
            Step::Done(vec![
                Verdict::Skip,
                Verdict::Skip,
                merged(&["y"], &["x"]),
                Verdict::Skip
            ])
        );
        let skipped: Vec<_> = a.into_skipped().into_iter().map(|s| s.src).collect();
        assert_eq!(skipped, [PathBuf::from("b"), PathBuf::from("x")]);

        let mut a = batch();
        a.skip_same(found());
        assert_eq!(a.answer_all(Answer::Yes), ask(2, Clash::Folder, None));
        assert_eq!(
            a.answer(Answer::Yes),
            Step::Done(vec![R, Verdict::Skip, merged(&["y"], &["x"]), R])
        );

        let mut a = batch();
        a.folders = Some(Answer::No);
        assert_eq!(a.later_files(), [file(1), file(3)], "no merge asks nothing");
        a.skip_same(found());
        a.answer_all(Answer::No);
        assert_eq!(a.into_skipped().len(), 1, "only what a question was about");
    }

    /// Two files are the same by their bytes alone, never by an equal size and date or when one
    /// could not be read, and no longer once either changed, even back to its old date.
    #[test]
    fn the_same_is_told_by_the_bytes_and_ends_with_a_change() {
        let t = tempfile::tempdir().unwrap();
        let date = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1 << 30);
        let write = |name: &str, body: &str| {
            let p = t.path().join(name);
            std::fs::write(&p, body).unwrap();
            let f = std::fs::File::options().write(true).open(&p).unwrap();
            f.set_modified(date).unwrap();
            p
        };
        let (a, b, other) = (write("a", "one"), write("b", "one"), write("c", "two"));
        let go = std::sync::atomic::AtomicBool::new(false);
        let run = |_: &Path, read: PartRead| read();
        let unreadable = |p: &Path, read: PartRead| match p == b {
            true => Err(std::io::ErrorKind::PermissionDenied.into()),
            false => read(),
        };
        assert_eq!(Same::of(&a, &other, &go, run), None, "equal size and date");
        assert_eq!(Same::of(&a, &b, &go, unreadable), None);
        for changed in ["a", "b"] {
            let found = Same::of(&a, &b, &go, run).expect("equal bytes");
            assert!(found.still());
            // Past the change time's granularity.
            std::thread::sleep(std::time::Duration::from_millis(20));
            write(changed, "two");
            assert!(!found.still(), "{changed} changed, its size and date kept");
            write(changed, "one");
        }
        let found = Same::of(&a, &b, &go, run).expect("equal bytes again");
        std::fs::remove_file(&b).unwrap();
        assert!(!found.still(), "the one there is gone");
    }

    #[test]
    fn a_batch_without_clashes_is_done_at_once() {
        let a = Asker::new(vec![None, None]);
        assert_eq!(a.step(), Step::Done(vec![Verdict::Put, Verdict::Put]));
    }

    #[test]
    fn the_size_line_is_short() {
        assert_eq!(size_text(512), "512 bytes");
        assert_eq!(size_text(1260), "1.24 KB");
    }
}
