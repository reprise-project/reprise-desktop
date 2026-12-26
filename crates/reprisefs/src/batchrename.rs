//! Renaming several items at once: the new names, which of them cannot be taken, and the order of
//! renames that applies them. A photo or film and the files that go along with it
//! ([`crate::bydate`]) keep one name: [`together`] lists them behind it, picked or not, and
//! [`plan`] gives them its new name.

use crate::bydate::{self, Beside, Date, Part};
use crate::names::{NAME_MAX, numbered_as};
use crate::ops::unfit::{Picky, Unfit, unfit};
use crate::progress::{Meter, Totals};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scheme {
    /// Every match of `find` becomes `with`; an empty `find` changes nothing.
    Replace { find: String, with: String, ignore_case: bool },
    /// This text and the old name.
    Front(String),
    /// `base (1)`, `base (2)`... in the order given. With `zeros` the numbers have the digits of the
    /// last one, at least two: `base (01)`.
    Number { base: String, zeros: bool },
    /// The date each item was taken or changed ([`crate::bydate::stem`]), in the items' order. An item
    /// without one keeps its name.
    Taken(Vec<Option<Date>>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    pub scheme: Scheme,
    /// The extension stays as it was and the scheme works on the rest of the name.
    pub keep_ext: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    Slash,
    /// Not a name for the drive the item is on.
    Unfit(Unfit),
    /// Empty, `.` or `..`, or over 255 bytes.
    Invalid,
    /// Another item keeps this name, or another new name is the same.
    Taken,
    /// Files of another photo have the name, and the two would be taken for one photo's.
    OtherFile,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub old: String,
    pub new: String,
    pub problem: Option<Problem>,
}

impl Row {
    pub fn changes(&self) -> bool {
        self.old != self.new
    }
}

/// A folder of the picked items, for [`together`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Folder {
    pub dir: PathBuf,
    /// The pictures right in it, raw files among them.
    pub pictures: Vec<PathBuf>,
    pub beside: Beside,
}

/// The items of a rename, each with whether it is a folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Items {
    pub items: Vec<(PathBuf, bool)>,
    /// The place in `items` of the photo or film each goes along with; None for one named by itself.
    pub with: Vec<Option<usize>>,
    /// Whether each was picked, or comes along with one that was.
    pub picked: Vec<bool>,
}

/// `picked` in their order without unfinished downloads, each photo or film followed by the files
/// that go along with it, picked or not. The `dated` one of several photos with a name has them.
pub fn together(
    picked: &[(PathBuf, bool)],
    folders: &[Folder],
    dated: impl Fn(&Path) -> bool,
) -> Items {
    let places: HashMap<&Path, usize> =
        (picked.iter().enumerate()).map(|(i, (p, _))| (p.as_path(), i)).collect();
    let mut out = Items::default();
    let mut units: HashMap<PathBuf, usize> = HashMap::new();
    let mut files: Vec<Vec<PathBuf>> = Vec::new();
    for f in folders {
        let at = |name: &OsStr| f.dir.join(name);
        let coming = |p: &&Path| p.file_name().is_some_and(|name| f.beside.links.contains(name));
        let mut pictures: Vec<&Path> =
            f.pictures.iter().map(PathBuf::as_path).filter(|p| !coming(p)).collect();
        pictures.sort_by_key(|p| match places.get(p) {
            Some(&i) => (!dated(p), bydate::rank(p), i),
            None => (true, usize::MAX, usize::MAX),
        });
        let picked = |name: &OsStr| places.contains_key(at(name).as_path());
        for (photo, along) in bydate::along(&pictures, &picked, &f.beside) {
            let unit: Vec<PathBuf> =
                [pictures[photo].to_owned()].into_iter().chain(along.into_iter().map(at)).collect();
            units.extend(unit.iter().map(|path| (path.clone(), files.len())));
            files.push(unit);
        }
    }
    for (path, is_dir) in picked {
        if !is_dir && bydate::is_loading(path) {
            continue;
        }
        let unit = units.get(path).map(|&unit| std::mem::take(&mut files[unit]));
        let lead = out.items.len();
        for (i, path) in unit.unwrap_or_else(|| vec![path.clone()]).into_iter().enumerate() {
            out.picked.push(places.contains_key(path.as_path()));
            out.items.push((path, *is_dir));
            out.with.push((i > 0).then_some(lead));
        }
    }
    out
}

/// How many files of `folders` keep their names though they belong to a photo or film that `rows`
/// gives another one.
pub fn left(items: &Items, rows: &[Row], folders: &[Folder]) -> usize {
    // Search results may lie in as many folders as there are files.
    let mut by_folder: HashMap<Option<&Path>, Vec<(&Path, &Row)>> = HashMap::new();
    for ((path, _), row) in items.items.iter().zip(rows) {
        by_folder.entry(path.parent()).or_default().push((path, row));
    }
    let of = |f: &Folder| {
        let pictures: HashSet<&Path> = f.pictures.iter().map(PathBuf::as_path).collect();
        let here = by_folder.get(&Some(f.dir.as_path())).map_or(&[][..], Vec::as_slice);
        let renamed = here.iter().filter(|(path, r)| r.changes() && pictures.contains(path));
        let photos: Vec<&Path> = renamed.map(|(path, _)| *path).collect();
        let named: HashSet<&OsStr> = here.iter().filter_map(|(path, _)| path.file_name()).collect();
        bydate::left(&photos, &named, &f.beside).len()
    };
    folders.iter().map(of).sum()
}

type Names<'a> = HashSet<(Option<&'a Path>, &'a str)>;

/// The photo or film item `i` takes its name from, and what it has behind that. Edits of a Pixel's
/// raw file keep the raw file's extension too where the photo has edits of its own among `names`.
fn photo_of<'a>(
    i: usize,
    with: &[Option<usize>],
    folder: Option<&Path>,
    olds: &'a [String],
    split: &[(&str, &str)],
    names: &Names,
) -> Option<(usize, Cow<'a, str>)> {
    let photo = with.get(i).copied().flatten()?;
    let (old, stem) = (olds[i].as_str(), split[photo].0);
    let behind = bydate::behind(old, stem)?;
    let two = !old.starts_with(stem)
        && bydate::is_edits(Path::new(old))
        && names.contains(&(folder, [stem, behind].concat().as_str()));
    let behind = match two {
        true => Cow::Owned([".dng", behind].concat()),
        false => behind.into(),
    };
    Some((photo, behind))
}

/// Names of photos by folder, in any case, to keep one photo's files from another's.
#[derive(Default)]
struct Shared<'a>(HashMap<(Option<&'a Path>, String), Owners>);

/// The names the files of one name had before.
#[derive(Default)]
struct Owners {
    photos: From,
    along: From,
    films: From,
}

/// The one name some files had, or that they had several.
#[derive(Default, PartialEq, Eq)]
enum From {
    #[default]
    None,
    One(String),
    Several,
}

impl From {
    fn add(&mut self, name: &str) {
        *self = match self {
            From::None => From::One(name.to_owned()),
            From::One(had) if had == name => return,
            _ => From::Several,
        };
    }

    fn other(&self, name: &str) -> bool {
        match self {
            From::None => false,
            From::One(had) => had != name,
            From::Several => true,
        }
    }
}

impl<'a> Shared<'a> {
    fn add(&mut self, folder: Option<&'a Path>, old: &str, new: &str) {
        let Some((name, part)) = bydate::part(new) else {
            return;
        };
        let from = bydate::part(old).map_or(old.into(), |(n, _)| n);
        let from = from.to_lowercase();
        let owners = self.0.entry((folder, name.to_lowercase())).or_default();
        let had = match part {
            Part::Photo => &mut owners.photos,
            Part::Along => &mut owners.along,
            Part::Film => &mut owners.films,
        };
        had.add(&from);
    }

    /// Whether `old` as `new` would mix files of two photos.
    fn mixes(&self, folder: Option<&'a Path>, old: &str, new: &str) -> bool {
        let Some((name, part)) = bydate::part(new) else {
            return false;
        };
        let Some(owners) = self.0.get(&(folder, name.to_lowercase())) else {
            return false;
        };
        let from = bydate::part(old).map_or(old.into(), |(n, _)| n);
        let from = from.to_lowercase();
        let (photos, along) = (owners.photos.other(&from), owners.along.other(&from));
        let films = owners.films.other(&from);
        match part {
            Part::Photo => along || films,
            Part::Along => photos || along || films,
            Part::Film => photos || along,
        }
    }
}

/// The rows for `items` in their order. `others`, the paths beside them, keep their names. Where a
/// film keeps its name when a text is replaced, its picked subtitles have it replaced in theirs.
pub fn plan(
    items: &Items,
    others: &[(&Path, bool)],
    picky: &HashMap<PathBuf, Picky>,
    opts: &Options,
) -> Vec<Row> {
    let (with, picked) = (&items.with, &items.picked);
    let items = &items.items;
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
    let olds: Vec<String> =
        (items.iter()).map(|(path, _)| name(path).unwrap_or_default()).collect();
    // A date says nothing of a file's type.
    let keep_ext = opts.keep_ext || matches!(opts.scheme, Scheme::Taken(_));
    let split: Vec<(&str, &str)> = (olds.iter().zip(items))
        .map(|(old, (_, is_dir))| match keep_ext && !is_dir {
            true => split_ext(old),
            false => (old.as_str(), ""),
        })
        .collect();
    let folders: Vec<Option<&Path>> = items.iter().map(|(p, _)| p.parent()).collect();
    let names: Names = (folders.iter().copied()).zip(olds.iter().map(String::as_str)).collect();
    let photos: Vec<Option<(usize, Cow<str>)>> =
        (0..items.len()).map(|i| photo_of(i, with, folders[i], &olds, &split, &names)).collect();
    let dirs: Vec<bool> = items.iter().map(|(_, is_dir)| *is_dir).collect();
    let dated = match &opts.scheme {
        Scheme::Taken(taken) => dated(&folders, &olds, &split, &photos, taken, &dirs, others),
        _ => Vec::new(),
    };
    let last = photos.iter().filter(|photo| photo.is_none()).count();
    let digits = match opts.scheme {
        Scheme::Number { zeros: true, .. } => last.to_string().len().max(2),
        _ => 1,
    };
    let mut number = 0;
    let mut stems: Vec<String> = Vec::with_capacity(items.len());
    let mut rows: Vec<Row> = Vec::with_capacity(items.len());
    for (i, old) in olds.iter().enumerate() {
        let (stem, ext) = split[i];
        let (stem, ext) = match (&photos[i], &opts.scheme) {
            (Some((photo, behind)), _) if stems[*photo] != split[*photo].0 => {
                (stems[*photo].clone(), behind.as_ref())
            }
            (Some(_), Scheme::Replace { find, with, ignore_case })
                if picked[i]
                    && bydate::is_subtitle(Path::new(old))
                    && !names.contains(&(folders[i], stem)) =>
            {
                (replace_all(stem, find, with, *ignore_case), ext)
            }
            (Some(_), _) => (old.clone(), ""),
            (None, Scheme::Replace { find, with, ignore_case }) => {
                (replace_all(stem, find, with, *ignore_case), ext)
            }
            (None, Scheme::Front(text)) => ([text, stem].concat(), ext),
            (None, Scheme::Number { base, .. }) => {
                number += 1;
                (format!("{base} ({number:0digits$})"), ext)
            }
            (None, Scheme::Taken(_)) => (dated[i].clone(), ext),
        };
        rows.push(Row { new: [&stem, ext].concat(), old: old.clone(), problem: None });
        stems.push(stem);
    }
    let folds = |f: Option<&Path>| f.is_some_and(|f| picky.contains_key(f));
    let strict = |f: Option<&Path>| f.and_then(|f| picky.get(f)) == Some(&Picky::Strict);
    fn told<'a>(folds: bool, name: Cow<'a, str>) -> Cow<'a, str> {
        match folds {
            true => name.to_lowercase().into(),
            false => name,
        }
    }
    let mut given: HashMap<(Option<&Path>, Cow<str>), usize> = HashMap::new();
    for (&f, r) in folders.iter().zip(&rows) {
        let name = told(folds(f), r.new.as_str().into());
        *given.entry((f, name)).or_default() += 1;
    }
    let kept: HashSet<(Option<&Path>, Cow<str>)> = (folders.iter().zip(&rows))
        .filter(|(_, r)| !r.changes())
        .map(|(&f, r)| (f, Cow::Borrowed(r.old.as_str())))
        .chain(
            others.iter().filter_map(|(p, _)| Some((p.parent(), p.file_name()?.to_string_lossy()))),
        )
        .map(|(f, name)| (f, told(folds(f), name)))
        .collect();
    let mut shared = Shared::default();
    let files = (folders.iter().zip(&rows).zip(&dirs)).filter(|(_, is_dir)| !**is_dir);
    files.for_each(|((&f, r), _)| shared.add(f, &r.old, &r.new));
    for (p, _) in others.iter().filter(|(_, is_dir)| !is_dir) {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        shared.add(p.parent(), &name, &name);
    }
    let problems: Vec<Option<Problem>> = (folders.iter().zip(&rows).zip(&dirs))
        .map(|((&f, r), is_dir)| {
            if !r.changes() {
                None
            } else if r.new.contains('/') {
                Some(Problem::Slash)
            } else if !valid(&r.new) {
                Some(Problem::Invalid)
            } else if let Some(bad) = strict(f).then(|| unfit(&r.new)).flatten() {
                Some(Problem::Unfit(bad))
            } else if let name = (f, told(folds(f), r.new.as_str().into()))
                && (kept.contains(&name) || given[&name] > 1)
            {
                Some(Problem::Taken)
            } else if !is_dir && shared.mixes(f, &r.old, &r.new) {
                Some(Problem::OtherFile)
            } else {
                None
            }
        })
        .collect();
    for (r, p) in rows.iter_mut().zip(problems) {
        r.problem = p;
    }
    rows
}

/// The stem each item gets for its date in `taken`. Equal dates count from ` (2)` past names in
/// use, in any case of their letters, as some drives take `a.JPG` and `a.jpg` for one.
fn dated(
    folders: &[Option<&Path>],
    olds: &[String],
    split: &[(&str, &str)],
    photos: &[Option<(usize, Cow<str>)>],
    taken: &[Option<Date>],
    dirs: &[bool],
    others: &[(&Path, bool)],
) -> Vec<String> {
    let want: Vec<Option<String>> = (0..split.len())
        .map(|i| taken.get(i).copied().flatten().map(crate::bydate::stem))
        .collect();
    let named = |stem: &str, date: &str| {
        stem.strip_prefix(date).is_some_and(|n| n.is_empty() || crate::names::is_paren(n))
    };
    let kept: Vec<bool> = (split.iter().zip(&want))
        .map(|((stem, _), want)| want.as_ref().is_none_or(|w| named(stem, w)))
        .collect();
    let mut along: HashMap<usize, Vec<(&str, &str)>> = HashMap::new();
    for (old, photo) in olds.iter().zip(photos) {
        if let Some((photo, behind)) = photo {
            along.entry(*photo).or_default().push((old, behind.as_ref()));
        }
    }
    let full = |stem: &str, ext: &str| (stem.to_owned() + ext).to_lowercase();
    let mut used: HashSet<(Option<&Path>, String)> = HashSet::new();
    let mut shared = Shared::default();
    // The stems in use, each with whether a subtitle has it.
    let mut stems: HashMap<(Option<&Path>, String), bool> = HashMap::new();
    let beside = (others.iter())
        .filter_map(|(p, is_dir)| Some((p.parent(), p.file_name()?.to_string_lossy(), *is_dir)))
        .chain(
            (0..split.len())
                .filter(|&i| kept[photos[i].as_ref().map_or(i, |(photo, _)| *photo)])
                .map(|i| (folders[i], Cow::Borrowed(olds[i].as_str()), dirs[i])),
        );
    for (f, name, is_dir) in beside {
        used.insert((f, name.to_lowercase()));
        if !is_dir {
            shared.add(f, &name, &name);
            let path = Path::new(&*name);
            let subtitle = bydate::is_subtitle(path);
            let films = bydate::film_names(path).filter(|_| subtitle);
            for of in path.file_stem().into_iter().chain(films) {
                *stems.entry((f, of.to_string_lossy().into_owned())).or_default() |= subtitle;
            }
        }
    }
    let mut next: HashMap<(Option<&Path>, String), u64> = HashMap::new();
    (want.into_iter().enumerate())
        .map(|(i, want)| {
            let (stem, ext) = split[i];
            let Some(want) = want.filter(|_| !kept[i] && photos[i].is_none()) else {
                return stem.to_owned();
            };
            let files: Vec<(&str, &str)> = std::iter::once((olds[i].as_str(), ext))
                .chain(along.get(&i).into_iter().flatten().copied())
                .collect();
            let subtitled = files.iter().any(|(old, _)| bydate::is_subtitle(Path::new(old)));
            let n = next.entry((folders[i], full(&want, ext))).or_insert(1);
            loop {
                let stem = match *n {
                    1 => want.clone(),
                    n => want.clone() + &crate::names::paren(n),
                };
                *n += 1;
                let had = stems.get(&(folders[i], stem.clone()));
                let alone = had.is_none_or(|had| !had && !subtitled);
                let free = alone
                    && files.iter().all(|(old, ext)| {
                        let new = stem.clone() + ext;
                        !used.contains(&(folders[i], new.to_lowercase()))
                            && !shared.mixes(folders[i], old, &new)
                    });
                if free {
                    *stems.entry((folders[i], stem.clone())).or_default() |= subtitled;
                    for (old, ext) in &files {
                        used.insert((folders[i], full(&stem, ext)));
                        shared.add(folders[i], old, &(stem.clone() + ext));
                    }
                    return stem;
                }
            }
        })
        .collect()
}

pub fn ready(rows: &[Row]) -> bool {
    rows.iter().all(|r| r.problem.is_none()) && rows.iter().any(Row::changes)
}

/// In an order in which each new name is free. In a ring one item goes through a free number after
/// its old name, which a window shows if the process is killed there.
pub fn steps(
    items: &[(PathBuf, bool)],
    rows: &[Row],
    others: &[(PathBuf, bool)],
) -> Vec<(PathBuf, PathBuf)> {
    let moves: Vec<(&(PathBuf, bool), &Row)> =
        items.iter().zip(rows).filter(|(_, r)| r.changes()).collect();
    let named = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    let mut taken: HashSet<(Option<&Path>, String)> = (items.iter().chain(others))
        .map(|(p, _)| (p.parent(), named(p)))
        .chain(moves.iter().map(|((p, _), r)| (p.parent(), r.new.to_lowercase())))
        .collect();
    let mut holders: HashMap<(Option<&Path>, String), Vec<usize>> = HashMap::new();
    for (i, ((p, _), r)) in moves.iter().enumerate() {
        let held = (p.parent(), r.old.to_lowercase());
        holders.entry(held).or_default().push(i);
    }
    let before: Vec<Vec<usize>> = moves
        .iter()
        .map(|((p, _), r)| holders.get(&(p.parent(), r.new.to_lowercase())))
        .map(|before| before.cloned().unwrap_or_default())
        .collect();
    let mut after = vec![Vec::new(); moves.len()];
    for (i, before) in before.iter().enumerate() {
        before.iter().for_each(|b| after[*b].push(i));
    }
    let mut waits: Vec<usize> = before.iter().map(Vec::len).collect();
    let mut free: VecDeque<usize> = (0..moves.len()).filter(|i| waits[*i] == 0).collect();
    let mut from: Vec<PathBuf> = moves.iter().map(|((p, _), _)| p.clone()).collect();
    let mut left = vec![false; moves.len()];
    let mut out = Vec::with_capacity(moves.len());
    for at in 0..=moves.len() {
        while let Some(i) = free.pop_front() {
            let ((p, _), r) = moves[i];
            out.push((from[i].clone(), p.with_file_name(&r.new)));
            if !std::mem::replace(&mut left[i], true) {
                release(&after[i], &mut waits, &mut free);
            }
        }
        // One that still has its old name is in a ring.
        if at < moves.len() && !left[at] {
            let ((p, is_dir), _) = moves[at];
            let temp = numbered_as(p.file_name().unwrap_or_default(), *is_dir)
                .map(|name| p.with_file_name(name))
                .find(|temp| taken.insert((p.parent(), named(temp))))
                .expect("an unbounded range yields a free name");
            out.push((std::mem::replace(&mut from[at], temp.clone()), temp));
            left[at] = true;
            release(&after[at], &mut waits, &mut free);
        }
    }
    out
}

/// An item that `after` waits for gave up its name: those that wait for no other go to `free`.
fn release(after: &[usize], waits: &mut [usize], free: &mut VecDeque<usize>) {
    for i in after {
        waits[*i] -= 1;
        if waits[*i] == 0 {
            free.push_back(*i);
        }
    }
}

/// With the renames before it that could not be reversed, for the undo stack.
#[derive(Debug)]
pub struct Failed {
    pub from: PathBuf,
    pub error: std::io::Error,
    pub left: Vec<(PathBuf, PathBuf)>,
}

/// How many items have their new names after each of `steps`: one in a ring takes two of them.
pub fn renamed_after(steps: &[(PathBuf, PathBuf)]) -> Vec<u64> {
    let mut later = HashSet::new();
    let mut lasts: Vec<bool> = (steps.iter().rev())
        .map(|(from, to)| {
            later.insert(from);
            !later.contains(to)
        })
        .collect();
    lasts.reverse();
    let mut items = 0;
    let count = |last| {
        items += u64::from(last);
        items
    };
    lasts.into_iter().map(count).collect()
}

/// None of them replaces a file. On a failure or a cancel the renames already done are reversed;
/// when only the drive's flush of one fails, they stay with it.
pub fn apply(steps: &[(PathBuf, PathBuf)], m: &Meter) -> Result<(), Failed> {
    let renamed = renamed_after(steps);
    let put_back = |done: usize, from: &Path, error| match reversed(&steps[..done], &renamed, m) {
        Some(stuck) if m.cancelled() => stuck,
        stuck => Failed { from: from.into(), error, left: stuck.map_or(Vec::new(), |f| f.left) },
    };
    let (mut dir, mut drive) = (None, None);
    for (i, (from, to)) in steps.iter().enumerate() {
        if dir != from.parent() {
            (dir, drive) = (from.parent(), answering(from.parent()));
        }
        let done = m.hold().and_then(|()| {
            m.set_current(from.file_name().unwrap_or_default());
            crate::hidden::rename(from, to)
        });
        if let Err(error) = done {
            let there = |p: &Path| std::fs::symlink_metadata(p).is_ok();
            // By its old name, not by one in between.
            let named = steps[..i].iter().rev().fold(from, |at, (old, new)| match new == at {
                true => old,
                false => at,
            });
            // A share that ended does not tell whether this one landed, and it may answer again
            // while names go back: Undo looks. A Cancel came before this one.
            let cancel = error.kind() == std::io::ErrorKind::Interrupted;
            let ended = !cancel && drive.is_some() && answering(dir) != drive;
            if ended || there(to) && !there(from) {
                return Err(Failed { from: named.clone(), error, left: steps[..=i].to_vec() });
            }
            return Err(put_back(i, named, error));
        }
        m.settle(Totals { bytes: 0, items: renamed[i] });
    }
    // A Cancel during the last one.
    m.hold().map_err(|error| put_back(steps.len(), Path::new(""), error))
}

/// The drive of `dir` while it answers: opened, as the kernel looks a path up in what it kept.
fn answering(dir: Option<&Path>) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    Some(std::fs::File::open(dir?).ok()?.metadata().ok()?.dev())
}

/// Reverses the renames `done`, last first, `renamed` as [`renamed_after`]. The first that could
/// not be, by its new name, with all of those in their order.
fn reversed(done: &[(PathBuf, PathBuf)], renamed: &[u64], m: &Meter) -> Option<Failed> {
    let mut stuck: Option<Failed> = None;
    for (i, (from, to)) in done.iter().enumerate().rev() {
        m.set_current(to.file_name().unwrap_or_default());
        if let Err(error) = crate::hidden::rename(to, from) {
            log::warn!("reprisefs: could not rename {} back: {error}", to.display());
            #[cfg(test)]
            crate::testfs::dead::at("name back", to);
            let first = || Failed { from: to.clone(), error, left: Vec::new() };
            stuck.get_or_insert_with(first).left.push((from.clone(), to.clone()));
        }
        m.settle(Totals { bytes: 0, items: i.checked_sub(1).map_or(0, |i| renamed[i]) });
    }
    if let Some(f) = &mut stuck {
        f.left.reverse();
    }
    stuck
}

fn valid(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && name.len() <= NAME_MAX
}

/// The stem and extension as [`crate::names::numbered`] splits them.
fn split_ext(name: &str) -> (&str, &str) {
    name.split_at(crate::names::ext_at(name.as_bytes()))
}

fn replace_all(hay: &str, find: &str, with: &str, ignore_case: bool) -> String {
    if find.is_empty() {
        return hay.to_string();
    }
    if !ignore_case {
        return hay.replace(find, with);
    }
    let needle: Vec<char> = find.chars().flat_map(char::to_lowercase).collect();
    let mut out = String::with_capacity(hay.len());
    let mut rest = hay;
    while let Some(c) = rest.chars().next() {
        match folded_prefix(rest, &needle) {
            Some(len) => {
                out.push_str(with);
                rest = &rest[len..];
            }
            None => {
                out.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    out
}

/// The byte length of the start of `s` whose lowercase is `needle`.
fn folded_prefix(s: &str, needle: &[char]) -> Option<usize> {
    let mut want = needle.iter();
    let mut len = 0;
    for c in s.chars() {
        for l in c.to_lowercase() {
            if want.next() != Some(&l) {
                return None;
            }
        }
        len += c.len_utf8();
        if want.len() == 0 {
            return Some(len);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orient::real;

    fn plan(
        items: &[(&Path, bool)],
        with: &[Option<usize>],
        others: &[&Path],
        opts: &Options,
    ) -> Vec<Row> {
        plan_on(items, with, others, &HashMap::new(), opts)
    }

    fn plan_on(
        items: &[(&Path, bool)],
        with: &[Option<usize>],
        others: &[&Path],
        picky: &HashMap<PathBuf, Picky>,
        opts: &Options,
    ) -> Vec<Row> {
        let items = Items {
            items: items.iter().map(|(p, d)| (p.to_path_buf(), *d)).collect(),
            with: with.to_vec(),
            picked: vec![true; items.len()],
        };
        let others: Vec<_> = others.iter().map(|p| (*p, false)).collect();
        super::plan(&items, &others, picky, opts)
    }

    fn replace(find: &str, with: &str, ignore_case: bool, keep_ext: bool) -> Options {
        Options {
            scheme: Scheme::Replace { find: find.into(), with: with.into(), ignore_case },
            keep_ext,
        }
    }

    fn number(base: &str, keep_ext: bool) -> Options {
        Options { scheme: Scheme::Number { base: base.into(), zeros: false }, keep_ext }
    }

    fn taken(times: &[Option<(i32, i32)>], keep_ext: bool) -> Options {
        let of = |(hour, minute)| Date {
            at: real([2024, 7, 5], [hour, minute, 0]).unwrap(),
            said: bydate::Said::InFile,
        };
        Options { scheme: Scheme::Taken(times.iter().map(|t| t.map(of)).collect()), keep_ext }
    }

    fn at<'a>(items: &[(&'a str, bool)]) -> Vec<(&'a Path, bool)> {
        items.iter().map(|&(n, d)| (Path::new(n), d)).collect()
    }

    fn news(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|r| r.new.as_str()).collect()
    }

    #[test]
    fn numbering_follows_the_order_given_and_keeps_extensions() {
        let items = [("b.jpg", false), ("a.png", false), ("Notes", true)];
        let rows = plan(&at(&items), &[], &[], &number("Photo", true));
        assert_eq!(news(&rows), ["Photo (1).jpg", "Photo (2).png", "Photo (3)"]);
        assert!(ready(&rows));
        let rows = plan(&at(&items), &[], &[], &number("Photo", false));
        assert_eq!(news(&rows), ["Photo (1)", "Photo (2)", "Photo (3)"]);
    }

    #[test]
    fn leading_zeros_give_every_number_the_digits_of_the_last_one_and_at_least_two() {
        let zeros =
            Options { scheme: Scheme::Number { base: "Bill".into(), zeros: true }, keep_ext: true };
        let ends = |count: usize| {
            let names: Vec<String> = (0..count).map(|n| format!("{n}.pdf")).collect();
            let items: Vec<_> = names.iter().map(|n| (Path::new(n), false)).collect();
            let rows = plan(&items, &[], &[], &zeros);
            [&rows[0], &rows[count - 1]].map(|r| r.new.clone())
        };
        assert_eq!(ends(9), ["Bill (01).pdf", "Bill (09).pdf"]);
        assert_eq!(ends(100), ["Bill (001).pdf", "Bill (100).pdf"]);
        let files: Vec<String> =
            (0..60).flat_map(|n| [format!("{n}.jpg"), format!("{n}.nef")]).collect();
        let files: Vec<&str> = files.iter().map(String::as_str).collect();
        let pictures: Vec<&str> = files.iter().step_by(2).copied().collect();
        let photos = renamed(&pictures, &files, &files, |_| zeros.clone(), |_| false);
        assert_eq!(photos.len(), 120);
        assert_eq!(photos[119].1, "Bill (60).nef", "numbered by the photo");
    }

    #[test]
    fn a_text_goes_in_front_of_every_name_and_a_photos_files_get_it_once() {
        let front = |text: &str, keep_ext| Options { scheme: Scheme::Front(text.into()), keep_ext };
        let items = [("a.pdf", false), (".profile", false), ("Bills", true)];
        for keep_ext in [true, false] {
            let rows = plan(&at(&items), &[], &[], &front("2024 ", keep_ext));
            assert_eq!(news(&rows), ["2024 a.pdf", "2024 .profile", "2024 Bills"]);
        }
        assert!(!ready(&plan(&at(&items), &[], &[], &front("", true))));
        let files = ["a.jpg", "a.jpg.xmp", "a.nef"];
        let photo =
            renamed(&["a.jpg"], &["a.jpg", "a.nef"], &files, |_| front("a", true), |_| false);
        let names = [("a.jpg", "aa.jpg"), ("a.jpg.xmp", "aa.jpg.xmp"), ("a.nef", "aa.nef")];
        assert_eq!(pairs(&photo), names);
        let taken = plan(&at(&items[..1]), &[], &[Path::new("2024 a.pdf")], &front("2024 ", true));
        assert_eq!(taken[0].problem, Some(Problem::Taken));
        let long = plan(&at(&items[..1]), &[], &[], &front(&"n".repeat(251), true));
        assert_eq!(long[0].problem, Some(Problem::Invalid));
    }

    #[test]
    fn the_plan_refuses_what_a_drive_surely_does_and_names_alike_but_for_case() {
        let picky = |how| HashMap::from([(PathBuf::from("/usb"), how)]);
        let items = [("/usb/a.txt", false), ("/disk/a.txt", false)];
        let on = |how, text: &str, others: &[&str]| {
            let opts = Options { scheme: Scheme::Front(text.into()), keep_ext: true };
            let others: Vec<_> = others.iter().map(Path::new).collect();
            let rows = plan_on(&at(&items), &[], &others, &picky(how), &opts);
            [rows[0].problem.clone(), rows[1].problem.clone()]
        };
        let problems = |text: &str, others: &[&str]| on(Picky::Strict, text, others);
        let unfit = |what| [Some(Problem::Unfit(what)), None];
        assert_eq!(problems("10:15 ", &[]), unfit(Unfit::Chars(":".into())));
        assert_eq!(problems("x\n", &[]), unfit(Unfit::Control));
        assert_eq!(problems("Bill ", &[]), [None, None]);
        let others = ["/usb/bill A.TXT", "/disk/bill A.TXT"];
        assert_eq!(problems("Bill ", &others), [Some(Problem::Taken), None]);
        let share = |text: &str| on(Picky::Lenient, text, &others);
        assert_eq!(share("What now? "), [None, None], "the drive decides");
        assert_eq!(share("Bill "), [Some(Problem::Taken), None]);
        let whole = Options {
            scheme: Scheme::Replace { find: "a.txt".into(), with: "a.".into(), ignore_case: false },
            keep_ext: false,
        };
        let rows = plan_on(&at(&items), &[], &[], &picky(Picky::Strict), &whole);
        assert_eq!(rows[0].problem, Some(Problem::Unfit(Unfit::Dot)));
        assert_eq!(rows[1].problem, None);
    }

    #[test]
    fn dates_name_photos_equal_ones_count_past_names_in_use_and_undated_ones_keep_theirs() {
        let items = [
            ("/p/a.jpg", false),
            ("/p/b.JPG", false),
            ("/p/c.jpg", false),
            ("/p/a.png", false),
            ("/p/notes.txt", false),
            ("/q/d.jpg", false),
            ("/p/e.jpg", false),
        ];
        let eight = Some((8, 5));
        let times = [eight, eight, eight, eight, None, eight, Some((20, 0))];
        let others = [Path::new("/p/2024-07-05 08.05.00 (2).jpg")];
        let rows = plan(&at(&items), &[], &others, &taken(&times, true));
        let unticked = plan(&at(&items), &[], &others, &taken(&times, false));
        assert_eq!(rows, unticked, "a date always keeps the extension");
        assert_eq!(
            news(&rows),
            [
                "2024-07-05 08.05.00.jpg",
                "2024-07-05 08.05.00 (3).JPG",
                "2024-07-05 08.05.00 (4).jpg",
                "2024-07-05 08.05.00.png",
                "notes.txt",
                "2024-07-05 08.05.00.jpg",
                "2024-07-05 20.00.00.jpg",
            ]
        );
        assert!(ready(&rows));
    }

    #[test]
    fn a_second_rename_by_date_changes_nothing() {
        let items = [
            ("2024-07-05 08.05.00 (2).jpg", false),
            ("2024-07-05 08.05.00.jpg", false),
            ("2024-07-05 08.05.00 (x).jpg", false),
        ];
        let rows = plan(&at(&items), &[], &[], &taken(&[Some((8, 5)); 3], true));
        let changed: Vec<_> = rows.iter().filter(|r| r.changes()).collect();
        assert_eq!(changed.len(), 1, "{changed:?}");
        assert_eq!(changed[0].new, "2024-07-05 08.05.00 (3).jpg");
        assert!(!ready(&rows[..2]));
    }

    fn folder(pictures: &[&str], files: &[&str]) -> Folder {
        let at = |n: &&str| Path::new("/p").join(n);
        let pictures: Vec<PathBuf> = pictures.iter().map(at).collect();
        let other = |n: &&&str| !pictures.contains(&at(n)) && !n.ends_with(".mov");
        let mut beside = Beside {
            files: files.iter().map(|n| n.into()).collect(),
            others: files.iter().filter(other).map(|n| n.into()).collect(),
            ..Beside::default()
        };
        beside.live = (bydate::films(&pictures, &beside).into_iter()).map(Into::into).collect();
        Folder { dir: "/p".into(), pictures, beside }
    }

    /// The items of the picked ones of a folder, their rows and how many files of others keep their
    /// names.
    fn picked_of(
        picked: &[&str],
        folder: Folder,
        opts: impl Fn(&[(PathBuf, bool)]) -> Options,
        dated: impl Fn(&Path) -> bool,
    ) -> (Items, Vec<Row>, usize) {
        let picked: Vec<_> = (picked.iter()).map(|n| (Path::new("/p").join(n), false)).collect();
        let folders = [folder];
        let ext_stays = opts(&[]);
        let ext_stays = ext_stays.keep_ext || matches!(ext_stays.scheme, Scheme::Taken(_));
        let items = together(&picked, if ext_stays { &folders } else { &[] }, dated);
        let named: Vec<_> = (items.items.iter()).map(|(p, d)| (p.as_path(), *d)).collect();
        let files = folders[0].beside.files.iter();
        let others: Vec<PathBuf> = files.map(|n| Path::new("/p").join(n)).collect();
        let others: Vec<(&Path, bool)> =
            (others.iter().map(|p| (p.as_path(), false))).filter(|p| !named.contains(p)).collect();
        let rows = super::plan(&items, &others, &HashMap::new(), &opts(&items.items));
        let left = left(&items, &rows, &folders);
        (items, rows, left)
    }

    /// The new names of the picked ones of a folder with `files`, in the order shown.
    fn renamed(
        picked: &[&str],
        pictures: &[&str],
        files: &[&str],
        opts: impl Fn(&[(PathBuf, bool)]) -> Options,
        dated: impl Fn(&Path) -> bool,
    ) -> Vec<(String, String, Option<Problem>)> {
        let (_, rows, _) = picked_of(picked, folder(pictures, files), opts, dated);
        rows.into_iter().map(|r| (r.old, r.new, r.problem)).collect()
    }

    fn pairs(rows: &[(String, String, Option<Problem>)]) -> Vec<(&str, &str)> {
        (rows.iter().map(|(old, new, _)| (old.as_str(), new.as_str()))).collect()
    }

    #[test]
    fn a_photo_and_its_files_get_one_number_picked_or_not() {
        let files = [
            "a.jpg",
            "a.jpg.xmp",
            "a.nef",
            "a.nef.xmp",
            "a.txt",
            "b.jpg",
            "b.mov",
            "c.nef",
            "c.xmp",
        ];
        let pictures = ["a.jpg", "a.nef", "b.jpg", "c.nef"];
        let rows = |picked: &[&str]| {
            let opts = |_: &[(PathBuf, bool)]| number("P", true);
            renamed(picked, &pictures, &files, opts, |_| false)
        };
        let want = [
            ("b.jpg", "P (1).jpg"),
            ("b.mov", "P (1).mov"),
            ("a.jpg", "P (2).jpg"),
            ("a.jpg.xmp", "P (2).jpg.xmp"),
            ("a.nef", "P (2).nef"),
            ("a.nef.xmp", "P (2).nef.xmp"),
            ("a.txt", "P (3).txt"),
            ("c.nef", "P (4).nef"),
            ("c.xmp", "P (4).xmp"),
        ];
        let all = ["b.jpg", "a.nef", "a.txt", "a.jpg", "a.nef.xmp", "c.xmp"];
        assert_eq!(pairs(&rows(&all)), want);
        assert!(rows(&all).iter().all(|r| r.2.is_none()));
        let opts = |_: &[(PathBuf, bool)]| number("P", true);
        let (pictures, files) = (["e.mov", "e.nef"], ["e.mov", "e.nef", "e.nef.xmp"]);
        let mut beside = folder(&pictures, &files);
        beside.beside.live.clear();
        let picked = files.map(|n| (Path::new("/p").join(n), false));
        let items = together(&picked, &[beside], |_| false);
        assert_eq!(items.with, [None, None, Some(1)], "a long film leads itself");
        let named: Vec<_> = (items.items.iter()).map(|(p, d)| (p.as_path(), *d)).collect();
        let long = plan(&named, &items.with, &[], &opts(&items.items));
        assert_eq!(news(&long), ["P (1).mov", "P (2).nef", "P (2).nef.xmp"]);
    }

    #[test]
    fn a_picked_picture_leaves_the_files_of_one_of_its_name_that_is_not_picked() {
        let files = ["a.jpg", "a.mov", "a.nef", "a.tif", "a.tif.xmp", "a.xmp"];
        let rows = |picked: &[&str]| {
            let opts = |_: &[(PathBuf, bool)]| number("P", true);
            let pictures = ["a.jpg", "a.nef", "a.tif"];
            renamed(picked, &pictures, &files, opts, |_| false)
        };
        let export = [("a.tif", "P (1).tif"), ("a.tif.xmp", "P (1).tif.xmp")];
        assert_eq!(pairs(&rows(&["a.tif"])), export);
        let with_raw = rows(&["a.tif", "a.nef"]);
        let olds: Vec<_> = with_raw.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(olds, ["a.tif", "a.nef", "a.tif.xmp"]);
        assert_eq!(rows(&["a.tif", "a.jpg"]).len(), 6, "none stays behind");
        let olds = |picked| rows(&[picked]).into_iter().map(|r| r.0);
        let of_the_photo = ["a.jpg", "a.mov", "a.nef", "a.xmp"];
        assert!(olds("a.nef").eq(of_the_photo), "a raw file brings its photo");
    }

    #[test]
    fn a_camera_photo_has_its_files_and_an_export_of_it_none() {
        let files = ["a.aae", "a.heic", "a.png", "b.nef", "b.png", "b.xmp"];
        let pictures = ["a.heic", "a.png", "b.nef", "b.png"];
        let rows = |picked: &[&str]| {
            let opts = |_: &[(PathBuf, bool)]| number("P", true);
            renamed(picked, &pictures, &files, opts, |_| false)
        };
        let photo = [("a.heic", "P (1).heic"), ("a.aae", "P (1).aae")];
        assert_eq!(pairs(&rows(&["a.heic"])), photo);
        assert_eq!(pairs(&rows(&["a.png"])), [("a.png", "P (1).png")]);
        let both = rows(&["a.png", "a.heic"]);
        assert_eq!(
            pairs(&both),
            [("a.png", "P (1).png"), ("a.heic", "P (2).heic"), ("a.aae", "P (2).aae"),]
        );
        let raw = [("b.nef", "P (1).nef"), ("b.xmp", "P (1).xmp")];
        assert_eq!(pairs(&rows(&["b.nef"])), raw);
    }

    #[test]
    fn the_files_named_after_a_renamed_photo_that_keep_their_names_are_counted() {
        let files = ["a.jpg", "a.jpg.pp3", "a.nef", "a.txt", "ab.txt", "b.jpg", "b.txt"];
        let left = |picked: &[&str], opts: Options| {
            let folder = folder(&["a.jpg", "a.nef", "b.jpg"], &files);
            picked_of(picked, folder, |_| opts.clone(), |_| false).2
        };
        assert_eq!(left(&["a.jpg"], number("P", true)), 1);
        assert_eq!(left(&["a.jpg", "a.txt"], number("P", true)), 0);
        let all = number("P", false);
        assert_eq!(left(&["a.jpg"], all), 3, "the raw file and the settings too");
        let b = replace("b", "c", false, true);
        assert_eq!(left(&["a.jpg", "b.jpg"], b), 1, "a.jpg stays a.jpg");
    }

    #[test]
    fn edits_of_a_pixels_photo_and_of_its_raw_file_get_names_of_their_own() {
        let files = ["01.COVER.jpg", "01.COVER.xmp", "02.ORIGINAL.dng", "02.ORIGINAL.xmp"]
            .map(|n| format!("PXL_20250101_120000000.RAW-{n}"));
        let files = files.each_ref().map(String::as_str);
        let folder = folder(&[files[0], files[2]], &files);
        let opts = |_: &[(PathBuf, bool)]| number("P", true);
        let (_, rows, _) = picked_of(&files, folder, opts, |_| false);
        assert!(ready(&rows), "{rows:?}");
        let mut new = news(&rows);
        new.sort();
        assert_eq!(new, ["P (1).dng", "P (1).dng.xmp", "P (1).jpg", "P (1).xmp"]);
    }

    #[test]
    fn a_pixels_photo_and_its_raw_file_get_one_stem_and_keep_theirs_together() {
        let shot = "PXL_20250101_120000000";
        let files = [
            format!("{shot}.RAW-01.COVER.jpg"),
            format!("{shot}.RAW-02.ORIGINAL.dng"),
            format!("{shot}.RAW-02.ORIGINAL.dng.pp3"),
            format!("{shot}.RAW-02.ORIGINAL.xmp"),
        ];
        let files = files.each_ref().map(String::as_str);
        let of = |picked: &[&str], opts: Options| {
            let folder = folder(&files[..2], &files);
            let dated = |items: &[(PathBuf, bool)]| match &opts.scheme {
                Scheme::Taken(_) => taken(&vec![Some((8, 5)); items.len()], true),
                _ => opts.clone(),
            };
            let (_, rows, left) = picked_of(picked, folder, dated, |_| false);
            assert_eq!((rows.len(), left), (4, 0));
            assert!(rows.iter().all(|r| r.problem.is_none()), "{rows:?}");
            rows.into_iter().map(|r| r.new).collect::<Vec<_>>()
        };
        let ends = [".jpg", ".dng", ".dng.pp3", ".xmp"];
        for picked in [[files[0], files[1]], [files[1], files[0]], [files[3], files[2]]] {
            assert_eq!(of(&picked, number("P", true)), ends.map(|e| format!("P (1){e}")));
            assert_eq!(
                of(&picked, taken(&[], true)),
                ends.map(|e| format!("2024-07-05 08.05.00{e}"))
            );
            let day = replace("20250101", "New Year", false, true);
            assert_eq!(
                of(&picked, day),
                ends.map(|e| format!("PXL_New Year_120000000.RAW-01.COVER{e}"))
            );
            let mut same = of(&picked, replace("ORIGINAL", "x", false, true));
            same.sort();
            assert_eq!(same, files, "a photo that keeps its name leaves its files theirs");
        }
    }

    #[test]
    fn a_films_new_name_leaves_its_subtitles_their_languages() {
        let files = [
            "film.en.forced.srt",
            "film.en.srt",
            "film.mkv",
            "film.nfo",
            "film.pt-BR.srt",
            "x.en.srt",
        ];
        let of = |picked: &[&str], opts: Options| {
            let folder = folder(&["film.mkv"], &files);
            let (_, rows, left) = picked_of(picked, folder, |_| opts.clone(), |_| false);
            assert!(rows.iter().all(|r| r.problem.is_none()), "{rows:?}");
            (news(&rows).join(", "), left)
        };
        let new = "P (1).mkv, P (1).en.forced.srt, P (1).en.srt, P (1).pt-BR.srt, P (2).srt";
        for picked in [["film.mkv", "x.en.srt"], ["film.pt-BR.srt", "x.en.srt"]] {
            assert_eq!(of(&picked, number("P", true)), (new.into(), 1), "film.nfo");
        }
        let (alone, left) = of(&["film.mkv"], number("P", false));
        assert_eq!((&alone[..], left), ("P (1)", 4));
        let day = "2024-07-05 08.05.00";
        let films = ["a.en.srt", "a.mkv", "b.avi", "c.mkv", "c.srt"];
        let dates = |items: &[(PathBuf, bool)]| taken(&vec![Some((8, 5)); items.len()], true);
        let folder = folder(&["a.mkv", "b.avi", "c.mkv"], &films);
        let (_, rows, _) = picked_of(&films, folder, dates, |_| false);
        let names = [".mkv", ".en.srt", " (2).avi", " (3).mkv", " (3).srt"];
        let names = names.map(|end| [day, end].concat());
        assert_eq!(news(&rows), names);
    }

    #[test]
    fn a_replaced_text_changes_a_photos_name_alone_and_its_files_follow() {
        let files = ["a.jpg", "a.jpg.xmp", "a.nef"];
        let opts = |_: &[(PathBuf, bool)]| replace("a", "jpg", false, true);
        let rows = renamed(&["a.jpg.xmp"], &["a.jpg", "a.nef"], &files, opts, |_| false);
        let want = [("a.jpg", "jpg.jpg"), ("a.jpg.xmp", "jpg.jpg.xmp"), ("a.nef", "jpg.nef")];
        assert_eq!(pairs(&rows), want);
    }

    #[test]
    fn a_replaced_text_changes_a_picked_subtitles_own_ending_where_its_film_keeps_its_name() {
        let films = ["A.mp4", "B.mkv", "sub.srt"];
        let files = ["A.en.srt", "A.fr.srt", "B.en.srt", "c.nef", "c.nef.pp3"];
        let files = [&films[..], &files].concat();
        let of = |picked: &[&str], find: &str, with: &str| {
            let opts = |_: &[(PathBuf, bool)]| replace(find, with, false, true);
            let folder = folder(&["A.mp4", "B.mkv", "c.nef"], &files);
            let (_, rows, left) = picked_of(picked, folder, opts, |_| false);
            assert!(rows.iter().all(|r| r.problem.is_none()), "{rows:?}");
            let changed = rows.iter().filter(|r| r.changes());
            let changed: Vec<_> = changed.map(|r| format!("{} {}", r.old, r.new)).collect();
            (changed.join(", "), left)
        };
        let both = ["A.en.srt", "B.en.srt"];
        let new = "A.en.srt A.srt, B.en.srt B.srt";
        assert_eq!(of(&both, ".en", "").0, new);
        assert_eq!(of(&["sub.srt"], "sub", "A").0, "sub.srt A.srt", "its film's name");
        assert_eq!(of(&["A.mp4", "A.fr.srt"], "fr", "de").0, "A.fr.srt A.de.srt");
        assert_eq!(of(&["A.mp4"], ".en", ""), (String::new(), 0), "not picked");
        let settings = of(&["c.nef", "c.nef.pp3"], "nef", "raw");
        assert_eq!(settings.0, "", "the settings stay with their file");
    }

    #[test]
    fn a_photo_never_takes_a_name_other_photos_files_have() {
        let files = ["a.jpg", "a.nef", "b.jpg", "v.mov", "x.png", "y.nef", "z.jpg.xmp"];
        let pictures = ["a.jpg", "a.nef", "b.jpg", "x.png", "y.nef"];
        let to = |with: &'static str| {
            let opts = move |_: &[(PathBuf, bool)]| replace("b", with, false, true);
            renamed(&["b.jpg"], &pictures, &files, opts, |_| false)[0].2.clone()
        };
        for with in ["v", "y", "Y", "z", "a "] {
            let want = (with != "a ").then_some(Problem::OtherFile);
            assert_eq!(to(with), want, "{with}");
        }
        assert_eq!(to("x"), None, "two pictures may share a name");
        let opts = |_: &[(PathBuf, bool)]| replace("a", "x", false, true);
        let rows = renamed(&["a.jpg"], &pictures, &files, opts, |_| false);
        assert_eq!(rows[1].2, Some(Problem::OtherFile), "x.nef beside x.png");
        let opts = |_: &[(PathBuf, bool)]| replace("w", "v", false, true);
        let rows = renamed(&["w.mp4"], &[], &["v.mov", "w.mp4"], opts, |_| false);
        assert_eq!(rows[0].2, None, "two films of their own may share a name");
    }

    #[test]
    fn photos_of_one_second_count_past_the_names_of_other_photos_files() {
        let files = ["2024-07-05 08.05.00.nef", "a.heic", "b.jpg", "b.nef", "b.png"];
        let pictures = ["2024-07-05 08.05.00.nef", "a.heic", "b.jpg", "b.nef", "b.png"];
        let opts = |items: &[(PathBuf, bool)]| {
            let of = |p: &PathBuf| (!p.ends_with("b.jpg")).then_some((8, 5));
            let times: Vec<_> = items.iter().map(|(p, _)| of(p)).collect();
            taken(&times, true)
        };
        let dated = |p: &Path| !p.ends_with("b.jpg");
        let picked = ["a.heic", "b.jpg", "b.png"];
        let rows = renamed(&picked, &pictures, &files, opts, dated);
        assert_eq!(
            pairs(&rows),
            [
                ("a.heic", "2024-07-05 08.05.00 (2).heic"),
                ("b.jpg", "b.jpg"),
                ("b.png", "2024-07-05 08.05.00 (3).png"),
                ("b.nef", "2024-07-05 08.05.00 (3).nef"),
            ],
            "the raw file goes with the photo that has a date"
        );
        assert!(rows.iter().all(|r| r.2.is_none()));
    }

    #[test]
    fn numbering_a_compressed_tar_keeps_both_parts_of_its_extension() {
        let items = [("s1.tar.gz", false), ("mods.tar.xz", false)];
        let rows = plan(&at(&items), &[], &[], &number("Game file", true));
        assert_eq!(rows[0].new, "Game file (1).tar.gz");
        assert_eq!(rows[1].new, "Game file (2).tar.xz");
    }

    #[test]
    fn a_folder_keeps_its_dots_and_a_dot_file_has_no_extension() {
        let items = [("v1.2", true), (".bashrc", false), ("Mr. Smith", false)];
        let rows = plan(&at(&items), &[], &[], &replace(".", "_", false, true));
        assert_eq!(news(&rows), ["v1_2", "_bashrc", "Mr_ Smith"]);
    }

    #[test]
    fn find_and_replace_works_on_the_stem_unless_extensions_are_off() {
        let items = [("draft.txt", false), ("txt notes.txt", false)];
        let rows = plan(&at(&items), &[], &[], &replace("txt", "md", false, true));
        assert_eq!(news(&rows), ["draft.txt", "md notes.txt"]);
        let rows = plan(&at(&items), &[], &[], &replace("txt", "md", false, false));
        assert_eq!(news(&rows), ["draft.md", "md notes.md"]);
    }

    #[test]
    fn ignoring_case_matches_any_case_and_keeps_the_rest() {
        let items = [("IMG_001.JPG", false), ("img_002.jpg", false), ("Straße img", false)];
        let rows = plan(&at(&items), &[], &[], &replace("img_", "Holiday ", true, true));
        assert_eq!(news(&rows), ["Holiday 001.JPG", "Holiday 002.jpg", "Straße img"]);
        let rows = plan(&at(&items), &[], &[], &replace("img_", "Holiday ", false, true));
        assert_eq!(news(&rows), ["IMG_001.JPG", "Holiday 002.jpg", "Straße img"]);
        let rows = plan(&at(&[("STRASSE", false)]), &[], &[], &replace("straße", "x", true, true));
        assert_eq!(news(&rows), ["STRASSE"], "no match across a folded expansion");
    }

    #[test]
    fn an_empty_find_changes_nothing_and_is_not_ready() {
        let rows =
            plan(&at(&[("a", false), ("b", false)]), &[], &[], &replace("", "x", false, true));
        assert_eq!(news(&rows), ["a", "b"]);
        assert!(rows.iter().all(|r| r.problem.is_none()));
        assert!(!ready(&rows), "nothing to rename");
    }

    #[test]
    fn a_name_kept_elsewhere_or_given_twice_is_taken() {
        let others = [Path::new("Photo (2).jpg")];
        let items = [("a.jpg", false), ("b.jpg", false)];
        let rows = plan(&at(&items), &[], &others, &number("Photo", true));
        assert_eq!(rows[0].problem, None);
        assert_eq!(rows[1].problem, Some(Problem::Taken));
        assert!(!ready(&rows));

        let items = [("a1.txt", false), ("a2.txt", false), ("a", false)];
        let rows = plan(&at(&items), &[], &[], &replace("1", "2", false, true));
        assert_eq!(rows[0].problem, Some(Problem::Taken), "a2.txt stays");
        assert_eq!(rows[1].problem, None, "unchanged");
        let rows = plan(&at(&items), &[], &[], &replace("a", "", false, false));
        assert_eq!(news(&rows), ["1.txt", "2.txt", ""]);
        assert_eq!(rows[2].problem, Some(Problem::Invalid));

        let items = [("x.a", false), ("x.b", false)];
        let rows = plan(&at(&items), &[], &[], &replace("x", "y", false, false));
        assert!(ready(&rows));
        let rows = plan(&at(&items), &[], &[], &replace(".a", ".b", false, false));
        assert_eq!(rows[0].problem, Some(Problem::Taken), "x.b keeps its name");
    }

    #[test]
    fn a_name_is_taken_only_within_its_own_folder() {
        let items = [(Path::new("/a/x.txt"), false), (Path::new("/b/x.txt"), false)];
        let others = [Path::new("/c/y.txt")];
        let rows = plan(&items, &[], &others, &replace("x", "y", false, true));
        assert!(ready(&rows), "y.txt is free in /a and /b");
        let others = [Path::new("/b/y.txt")];
        let rows = plan(&items, &[], &others, &replace("x", "y", false, true));
        assert_eq!(rows[0].problem, None);
        assert_eq!(rows[1].problem, Some(Problem::Taken), "/b keeps a y.txt");
    }

    #[test]
    fn slashes_dots_and_long_names_are_not_valid() {
        for (with, problem) in [
            ("x/y", Problem::Slash),
            (".", Problem::Invalid),
            ("..", Problem::Invalid),
            (&"n".repeat(256), Problem::Invalid),
        ] {
            let rows = plan(&at(&[("a", false)]), &[], &[], &replace("a", with, false, true));
            assert_eq!(rows[0].problem, Some(problem), "{with:?}");
        }
    }

    #[test]
    fn names_taken_by_each_other_go_through_a_free_number_after_the_old_one() {
        let dir = PathBuf::from("/home/u/Pictures");
        let paths = ["a", "b", "c"].map(|n| (dir.join(n), false));
        let items = [("a", false), ("b", false), ("c", false)];
        let rows = plan(&at(&items), &[], &[], &number("x", true));
        assert_eq!(
            steps(&paths, &rows, &[]),
            vec![
                (dir.join("a"), dir.join("x (1)")),
                (dir.join("b"), dir.join("x (2)")),
                (dir.join("c"), dir.join("x (3)")),
            ]
        );
        let rows = plan(&at(&items[..2]), &[], &[], &replace("", "", false, true));
        assert!(steps(&paths[..2], &rows, &[]).is_empty());
        let rows = vec![
            Row { old: "a".into(), new: "b".into(), problem: None },
            Row { old: "b".into(), new: "a".into(), problem: None },
        ];
        for (beside, via) in [(&[][..], "a (2)"), (&["A (2)", "a (3)"], "a (4)")] {
            let others: Vec<_> = beside.iter().map(|n| (dir.join(n), false)).collect();
            assert_eq!(
                steps(&paths[..2], &rows, &others),
                [("a", via), ("b", "a"), (via, "b")].map(|(a, b)| (dir.join(a), dir.join(b)))
            );
        }
        let case = Row { old: "a".into(), new: "A".into(), problem: None };
        assert_eq!(
            steps(&paths[..1], &[case], &[]),
            [("a", "a (2)"), ("a (2)", "A")].map(|(a, b)| (dir.join(a), dir.join(b))),
            "a drive may take both for one name"
        );
    }

    #[test]
    fn only_names_that_wait_for_each_other_in_a_ring_go_through_another_one() {
        let dir = PathBuf::from("/home/u/Pictures");
        let run = |names: &[(&str, &str)]| {
            let paths: Vec<_> = names.iter().map(|(old, _)| (dir.join(old), false)).collect();
            let rows: Vec<Row> = (names.iter())
                .map(|(old, new)| Row { old: (*old).into(), new: (*new).into(), problem: None })
                .collect();
            let name = |p: &Path| p.file_name().unwrap().to_string_lossy().into_owned();
            let steps = steps(&paths, &rows, &[]);
            let mut there: HashMap<String, &str> =
                names.iter().map(|(old, _)| ((*old).into(), *old)).collect();
            for (from, to) in &steps {
                let file = there.remove(&name(from)).expect("a file to rename");
                let taken = |n: &String| n.to_lowercase() == name(to).to_lowercase();
                assert!(!there.keys().any(taken), "{to:?} is taken");
                there.insert(name(to), file);
            }
            let want: HashMap<String, &str> =
                names.iter().map(|(old, new)| ((*new).into(), *old)).collect();
            assert_eq!(there, want);
            assert_eq!(renamed_after(&steps).last(), Some(&(names.len() as u64)));
            steps.len() - names.len()
        };
        assert_eq!(run(&[("2", "1"), ("3", "2"), ("4", "3")]), 0, "down by one");
        assert_eq!(run(&[("1", "2"), ("2", "3"), ("3", "4")]), 0, "up by one");
        assert_eq!(run(&[("a", "b"), ("b", "c"), ("c", "a")]), 1, "a ring");
        assert_eq!(run(&[("a", "b"), ("b", "c"), ("c", "b2"), ("d", "a")]), 0);
        let behind = [("x", "a"), ("a", "b"), ("b", "a2"), ("p", "q"), ("q", "p")];
        assert_eq!(run(&behind), 1);
        let case = [("a", "b"), ("A", "c"), ("c", "B2"), ("d", "D")];
        assert_eq!(run(&case), 1, "d and D may be one name");
    }

    #[test]
    fn a_long_chain_of_names_takes_one_rename_each() {
        let at = |i: usize| PathBuf::from(format!("/home/u/Pictures/x ({i}).jpg"));
        let paths: Vec<_> = (2..=50_001).map(|i| (at(i), false)).collect();
        let rows: Vec<Row> = (2..=50_001)
            .map(|i| Row {
                old: format!("x ({i}).jpg"),
                new: format!("x ({}).jpg", i - 1),
                problem: None,
            })
            .collect();
        let steps = steps(&paths, &rows, &[]);
        assert_eq!(steps.len(), 50_000);
        assert_eq!(steps[0], (at(2), at(1)));
    }

    #[test]
    fn apply_swaps_names_and_a_failure_puts_every_name_back() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let d = dir.path();
        std::fs::write(d.join("a"), "A").expect("write");
        std::fs::write(d.join("b"), "B").expect("write");
        let paths = [(d.join("a"), false), (d.join("b"), false)];
        let rows = vec![
            Row { old: "a".into(), new: "b".into(), problem: None },
            Row { old: "b".into(), new: "a".into(), problem: None },
        ];
        let (meter, swap) = (Meter::default(), steps(&paths, &rows, &[]));
        apply(&swap, &meter).expect("the swap applies");
        assert_eq!(meter.snapshot().items, 2);
        assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "B");
        assert_eq!(std::fs::read_to_string(d.join("b")).unwrap(), "A");

        std::fs::write(d.join("c"), "C").expect("write");
        let s = vec![(d.join("a"), d.join("x")), (d.join("b"), d.join("c"))];
        let failed = apply(&s, &meter).expect_err("c is taken");
        assert_eq!(failed.from, d.join("b"));
        assert!(failed.left.is_empty(), "the first rename was reversed");
        assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "B");
        assert!(!d.join("x").exists());

        let s = vec![(d.join("a"), d.join("a (2)")), (d.join("a (2)"), d.join("c"))];
        assert_eq!(apply(&s, &meter).expect_err("c is taken").from, d.join("a"));

        let s = vec![(d.join("a"), d.join("x")), (d.join("b"), d.join("y"))];
        let failed =
            crate::testfs::unflushable(0x4d44, || apply(&s, &meter)).expect_err("no flush");
        assert_eq!(failed.left, s[..1], "Undo can take it back");
        assert!(d.join("b").exists(), "none is renamed after it");
    }

    #[test]
    fn a_name_that_cannot_go_back_keeps_no_other_from_it() {
        let dir = tempfile::tempdir().unwrap();
        let at = |n: &str| dir.path().join(n);
        for n in ["a", "x", "y", "z"] {
            std::fs::write(at(n), n).unwrap();
        }
        let done = [("b", "x"), ("a", "y"), ("c", "z")].map(|(a, b)| (at(a), at(b)));
        let stuck =
            reversed(&done, &[1, 2, 3], &Meter::default()).expect("another file took the name a");
        assert_eq!((stuck.from, &stuck.left[..]), (at("y"), &done[1..2]));
        for (n, was) in [("a", "a"), ("b", "x"), ("c", "z"), ("y", "y")] {
            assert_eq!(std::fs::read_to_string(at(n)).unwrap(), was);
        }
    }

    #[test]
    fn names_on_a_share_that_ended_go_back_also_when_it_answers_again_meanwhile() {
        use crate::testfs::dead;
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        let ring = [("c", "d"), ("a", "a (2)"), ("b", "a"), ("a (2)", "b")];
        let (plain, shift) = ([("a", "x"), ("b", "y")], [("b", "x"), ("a", "b")]);
        for (steps, (lands, cancel)) in [&ring[..2], &ring[..3], &ring, &plain, &shift]
            .into_iter()
            .flat_map(|s| [(false, false), (true, false), (false, true)].map(|how| (s, how)))
        {
            let row = format!("{steps:?}, lands {lands}, cancel {cancel}");
            let t = tempfile::tempdir().unwrap();
            let at = |n: &str| t.path().join(n);
            for n in ["a", "b", "c"] {
                std::fs::write(at(n), n).unwrap();
            }
            let steps: Vec<_> = steps.iter().map(|(x, y)| (at(x), at(y))).collect();
            let [.., (_, before), (from, to)] = &steps[..] else { unreachable!() };
            // The share answers again once this name did not go back, or none is to go back.
            let first = if cancel { before } else { to };
            dead::hold("rename", before);
            dead::hold("name back", first);
            let meter = Meter::default();
            let done = std::thread::scope(|s| {
                let renamed = s.spawn(|| {
                    let done = apply(&steps, &meter);
                    dead::at("name back", first);
                    done
                });
                let reached = |step, at: &Path| {
                    std::panic::catch_unwind(|| dead::reached_soon(step, at)).is_ok()
                };
                let held = reached("rename", before);
                if lands {
                    std::fs::rename(from, to).unwrap();
                }
                if cancel {
                    meter.cancel();
                }
                let mut mount = crate::testfs::StoppedMount::over(t.path());
                mount.iter_mut().for_each(|m| m.die());
                dead::let_go("rename", before);
                let back = reached("name back", first);
                let mounted = mount.take().is_some();
                dead::let_go("name back", first);
                let done = renamed.join().unwrap();
                assert!(held && back, "{row}");
                mounted.then_some(done)
            });
            let Some(done) = done else {
                return;
            };
            let left = done.expect_err(&row).left;
            assert_eq!(left.len() == steps.len(), !cancel, "{row}: {left:?}");
            let mut u = crate::undo::UndoStack::default();
            let step = |(from, to)| crate::undo::Undoable::Rename { from, to, id: None };
            u.push_all(left.into_iter().map(step).collect());
            let (_, error, reversed) = u.take().unwrap().reverse(None, false);
            assert!(error.is_none() && reversed.passed.is_empty(), "{row}: {error:?} {reversed:?}");
            for n in ["a", "b", "c"] {
                assert_eq!(std::fs::read_to_string(at(n)).unwrap(), n, "{row}");
            }
            assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 3, "{row}");
        }
    }

    #[test]
    fn a_rotation_among_the_items_is_not_a_clash() {
        let items = [("Photo (1)", false), ("Photo (2)", false)];
        let rows = plan(&at(&items), &[], &[], &replace("Photo", "Photo", false, true));
        assert!(!ready(&rows), "nothing changes");
        let items = [("Photo (2)", false), ("Photo (1)", false)];
        let rows = plan(&at(&items), &[], &[], &number("Photo", true));
        assert_eq!(news(&rows), ["Photo (1)", "Photo (2)"]);
        assert!(ready(&rows), "each name is freed by the other's rename");
    }

    /// The problems of `rows` checked pair by pair: a changed, valid name is taken when an item
    /// kept in the same folder has it or another row in that folder is given it too.
    fn pairwise(items: &[(&Path, bool)], others: &[&Path], rows: &[Row]) -> Vec<Option<Problem>> {
        let folder = |p: &Path| p.parent().map(Path::to_path_buf);
        let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
        let kept: Vec<(Option<PathBuf>, String)> = (items.iter().zip(rows))
            .filter(|(_, r)| !r.changes())
            .map(|((p, _), r)| (folder(p), r.old.clone()))
            .chain(others.iter().filter_map(|p| Some((folder(p), name(p)?))))
            .collect();
        (items.iter().zip(rows))
            .map(|((p, _), r)| {
                let f = folder(p);
                let given = (items.iter().zip(rows))
                    .filter(|((q, _), o)| folder(q) == f && o.new == r.new)
                    .count();
                if !r.changes() {
                    None
                } else if r.new.contains('/') {
                    Some(Problem::Slash)
                } else if !valid(&r.new) {
                    Some(Problem::Invalid)
                } else if kept.contains(&(f, r.new.clone())) || given > 1 {
                    Some(Problem::Taken)
                } else {
                    None
                }
            })
            .collect()
    }

    #[test]
    fn problems_follow_the_pairwise_rule_across_folders() {
        let items: Vec<(PathBuf, bool)> = (0..60)
            .map(|i| {
                let dir = ["/a", "/b", "/a/c"][i % 3];
                let name = match i % 5 {
                    0 => format!("x{}.txt", i % 4),
                    1 => format!("y{}.txt", i % 7),
                    2 => format!("y{i}"),
                    3 => format!("x{i}.txt"),
                    _ => "keep".to_string(),
                };
                (Path::new(dir).join(name), i % 11 == 0)
            })
            .collect();
        let items: Vec<(&Path, bool)> = items.iter().map(|(p, d)| (p.as_path(), *d)).collect();
        let others = [
            Path::new("/a/y1.txt"),
            Path::new("/b/y3.txt"),
            Path::new("/a/c/y0.txt"),
            Path::new("/d/y2.txt"),
            Path::new("/b/y (7).txt"),
        ];
        let mut seen = Vec::new();
        for opts in [
            replace("x", "y", false, true),
            replace("X", "y", true, false),
            replace("x", "", false, true),
            replace("txt", "/", false, false),
            replace("keep", "", false, false),
            number("y", true),
        ] {
            let rows = plan(&items, &[], &others, &opts);
            let found: Vec<_> = rows.iter().map(|r| r.problem.clone()).collect();
            assert_eq!(found, pairwise(&items, &others, &rows), "{opts:?}");
            seen.extend(found);
        }
        for p in [None, Some(Problem::Taken), Some(Problem::Invalid), Some(Problem::Slash)] {
            assert!(seen.contains(&p), "the sample gives {p:?}");
        }
    }

    #[test]
    fn planning_twenty_thousand_items_finishes_in_seconds() {
        let paths: Vec<PathBuf> =
            (0..40_000).map(|i| PathBuf::from(format!("/home/u/Pictures/photo {i}.jpg"))).collect();
        let (picked, rest) = paths.split_at(20_000);
        let items: Vec<(&Path, bool)> = picked.iter().map(|p| (p.as_path(), false)).collect();
        let renamed: Vec<_> = picked.iter().map(|p| (p.clone(), false)).collect();
        let others: Vec<&Path> = rest.iter().map(PathBuf::as_path).collect();
        let start = std::time::Instant::now();
        for opts in [number("holiday", true), replace("photo", "image", false, true)] {
            let rows = plan(&items, &[], &others, &opts);
            assert!(ready(&rows), "{opts:?}");
            assert_eq!(steps(&renamed, &rows, &[]).len(), 20_000);
        }
        let took = start.elapsed();
        assert!(
            took < std::time::Duration::from_secs(10),
            "two plans and steps of 20,000 items beside 20,000 others take under 10 s, took {took:?}"
        );
    }
}
