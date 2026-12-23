//! Renaming several items at once: the new names a find and replace, a text put in front, a numbered
//! base name or the photos' dates give, which of them cannot be taken, and the order of renames that
//! applies them.
//! A photo or other file and those that go along with it ([`crate::bydate`]) keep one name:
//! [`together`] lists them behind it, picked or not, and [`plan`] gives them its new name.

use crate::bydate::{self, Beside, Date, Part, Sides};
use crate::ops::unfit::{Picky, Unfit, unfit};
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scheme {
    /// Every match of `find` becomes `with`; an empty `find` changes nothing.
    Replace {
        find: String,
        with: String,
        ignore_case: bool,
    },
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
    /// Holding `/` or NUL, the characters no name can have.
    Character(char),
    /// Not a name for the drive the item is on.
    Unfit(Unfit),
    /// Empty, `.` or `..`, or over 255 bytes.
    Invalid,
    /// Another item keeps this name, or another new name is the same.
    Taken,
    /// Files of another one have the name, and the two would be taken for one photo's or film's.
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

/// What a way of naming does to files that belong together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Naming {
    /// The extension may change, so each file is by itself.
    Apart,
    /// The old name with a change, which is the same for files of one name.
    Changed,
    /// A name that has nothing of the old one.
    New,
}

/// The items of a rename, each with whether it is a folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Items {
    pub items: Vec<(PathBuf, bool)>,
    /// The photo or other file each goes along with, by its place in `items`; None for one named by
    /// itself.
    pub with: Vec<Option<usize>>,
    /// Whether each was picked, or comes along with one that was.
    pub picked: Vec<bool>,
    /// The downloads picked that are not finished, which keep their names.
    pub loading: BTreeSet<PathBuf>,
    /// The other files picked that keep their names, as those they belong to do, or as a new name
    /// would part them from one of several.
    pub stay: HashSet<PathBuf>,
    /// The files picked that are of use with another one only ([`bydate::is_side`]), which nobody
    /// picked and which stays without them.
    pub apart: HashSet<PathBuf>,
    /// Which files go with another in each of the folders.
    sides: Vec<Sides>,
}

/// `picked` in their order, each photo or other file followed by those that go along with it
/// ([`bydate::kin`]). A file that nobody picked is among them only when it is a photo, a film or a
/// file of use with another one: a picked one brings those that belong to it, and the photo or film
/// it belongs to. Without the one it belongs to it is by itself, as `app.log.1` is without
/// `app.log`. Of the picked photos with one name, or those of them that are `dated`, the one the
/// camera made takes the files ([`bydate::rank`]), but none that nobody picked while another one
/// stays that is no export of it.
pub fn together(
    picked: &[(PathBuf, bool)],
    folders: &[Folder],
    naming: Naming,
    dated: impl Fn(&Path) -> bool,
) -> Items {
    let places: HashMap<&Path, usize> = (picked.iter().enumerate())
        .map(|(i, (p, _))| (p.as_path(), i))
        .collect();
    let mut out = Items::default();
    let mut units: HashMap<PathBuf, usize> = HashMap::new();
    let mut files: Vec<Vec<PathBuf>> = Vec::new();
    let mut loading: HashMap<PathBuf, PathBuf> = HashMap::new();
    let mut staying: HashSet<PathBuf> = HashSet::new();
    for f in folders {
        let at = |name: &OsStr| f.dir.join(name);
        let downloads = bydate::downloads(&f.beside);
        loading.extend(downloads.iter().map(|(name, of)| (at(name), at(of))));
        let mut pictures: Vec<&Path> = f.pictures.iter().map(PathBuf::as_path).collect();
        pictures.sort_by_key(|p| match places.get(p) {
            Some(&i) => (!dated(p), bydate::rank(p), i),
            None => (true, usize::MAX, usize::MAX),
        });
        let photos: HashSet<&OsStr> = pictures.iter().filter_map(|p| p.file_name()).collect();
        let picked =
            |name: &OsStr| !downloads.contains_key(name) && places.contains_key(at(name).as_path());
        let kin = bydate::kin(&pictures, &picked, &f.beside, &downloads);
        let unsure = kin.sides.unsure.iter().map(OsString::as_os_str);
        let leads: BTreeSet<&OsStr> = (kin.sides.of.keys().map(OsString::as_os_str))
            .chain(kin.along.keys().copied())
            .chain(unsure)
            .collect();
        let follows: HashSet<&OsStr> = (kin.sides.of.values().flatten())
            .map(OsString::as_os_str)
            .chain(kin.photo_of.keys().copied())
            .collect();
        for lead in leads.into_iter().filter(|lead| !follows.contains(lead)) {
            let along = kin.along.get(lead).into_iter().flatten();
            let mut unit: Vec<&OsStr> = [lead].into_iter().chain(along.copied()).collect();
            let sides = bydate::with_sides(unit.clone(), &kin.sides);
            if downloads.contains_key(lead)
                || naming == Naming::New && kin.sides.unsure.contains(lead)
            {
                unit.extend(sides.into_iter().map(|(side, _)| side));
                staying.extend(unit.into_iter().map(at));
                continue;
            }
            let of_lead = |name| (name, (name != lead).then_some(lead));
            let unit = unit.iter().copied().map(of_lead);
            let mut taken: HashMap<&OsStr, usize> = HashMap::new();
            for (name, of) in unit.chain(sides.into_iter().map(|(side, of)| (side, Some(of)))) {
                let is_side = bydate::is_side(Path::new(name));
                let comes = photos.contains(name) || kin.photo_of.contains_key(name) || is_side;
                if !picked(name) && !comes {
                    continue;
                }
                let unit = of.and_then(|of| taken.get(of).copied());
                if of.is_some() && unit.is_none() && is_side && picked(name) {
                    out.apart.insert(at(name));
                }
                let unit = unit.unwrap_or_else(|| {
                    files.push(Vec::new());
                    files.len() - 1
                });
                taken.insert(name, unit);
                units.insert(at(name), unit);
                files[unit].push(at(name));
            }
        }
        out.sides.push(kin.sides);
    }
    for (path, is_dir) in picked {
        if let Some(of) = loading.get(path).filter(|_| !is_dir) {
            out.loading.insert(of.clone());
            continue;
        }
        if !is_dir && naming != Naming::Apart {
            if staying.contains(path) {
                out.stay.insert(path.clone());
                continue;
            }
            if let Some(&unit) = units.get(path) {
                let lead = out.items.len();
                for (i, path) in std::mem::take(&mut files[unit]).into_iter().enumerate() {
                    out.picked.push(places.contains_key(path.as_path()));
                    out.items.push((path, false));
                    out.with.push((i > 0).then_some(lead));
                }
                continue;
            }
        }
        out.items.push((path.clone(), *is_dir));
        out.with.push(None);
        out.picked.push(true);
    }
    out
}

/// How many files of `folders`, those of [`together`], keep their names though they belong to one
/// that `rows` gives another name, or were picked and stay as the one they belong to does.
pub fn left(items: &Items, rows: &[Row], folders: &[Folder]) -> usize {
    let of = |(f, sides): (&Folder, &Sides)| {
        let pictures: HashSet<&Path> = f.pictures.iter().map(PathBuf::as_path).collect();
        let here =
            || (items.items.iter().zip(rows)).filter(|((p, _), _)| p.parent() == Some(&f.dir));
        let renamed: Vec<&Path> = (here().filter(|(_, r)| r.changes()))
            .map(|((p, _), _)| p.as_path())
            .collect();
        let names: Vec<&OsStr> = renamed.iter().filter_map(|p| p.file_name()).collect();
        let stems: HashSet<&str> = (renamed.iter())
            .filter(|p| p.file_name().is_some_and(|n| !sides.unsure.contains(n)))
            .filter_map(|p| p.file_stem()?.to_str())
            .collect();
        let named: HashSet<&OsStr> = here().filter_map(|((p, _), _)| p.file_name()).collect();
        let photos: Vec<&Path> = (renamed.iter().copied())
            .filter(|p| pictures.contains(p))
            .collect();
        let unsure = (sides.unsure.iter().map(OsString::as_os_str)).filter(|name| {
            let mut of = name.to_str().into_iter().flat_map(bydate::sides_of);
            of.any(|of| stems.contains(of))
        });
        let stay = items.stay.iter().filter(|p| p.parent() == Some(&f.dir));
        let downloads = bydate::downloads(&f.beside);
        let counted = |name: &OsStr| {
            let of = downloads.get(name).map(|of| f.dir.join(of));
            of.is_some_and(|of| items.loading.contains(&of))
        };
        let left: HashSet<&OsStr> = bydate::left(&photos, &named, &f.beside)
            .into_iter()
            .chain((bydate::with_sides(names, sides).into_iter()).map(|(side, _)| side))
            .chain(unsure)
            .chain(stay.filter_map(|p| p.file_name()))
            .filter(|name| !named.contains(name) && !counted(name))
            .collect();
        left.len()
    };
    folders.iter().zip(&items.sides).map(of).sum()
}

/// Names by their folders.
type Names<'a> = HashSet<(Option<&'a Path>, &'a str)>;

/// The photo or other file item `i` takes its name from, when `with` has one and it has that one's
/// stem, and what it has behind that. Edits of a Pixel's raw file have the raw file's extension too
/// where the photo has edits of its own among `names`.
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

/// The names of photos in use by folder, in any case of their letters, to keep one photo's files
/// from another's.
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

    /// Whether one of them had another name than `name`.
    fn other(&self, name: &str) -> bool {
        match self {
            From::None => false,
            From::One(had) => had != name,
            From::Several => true,
        }
    }
}

impl<'a> Shared<'a> {
    /// Takes in a file named `new` that was `old`.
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

/// What is of each name in use, by folder and in any case of its letters, by the names it had: no
/// file is to come between another one and its subtitles.
#[derive(Default)]
struct Paired<'a> {
    names: HashMap<(Option<&'a Path>, String), HashMap<String, Had>>,
    /// The names that files with no other to go with had before, for [`Paired::mixes`].
    before: HashSet<(Option<&'a Path>, String)>,
}

/// What there is of one old name.
#[derive(Default)]
struct Had {
    /// Such a file, or something of use with one that had it, wherever that one is by then.
    file: bool,
    /// A picture or raw file, which has the edits of its name whatever else has it.
    picture: bool,
    /// One of use with `file` only ([`bydate::sides_of`]), edits aside.
    side: bool,
    edits: bool,
}

impl<'a> Paired<'a> {
    /// Takes in a file named `new` that was `old`.
    fn add(&mut self, folder: Option<&'a Path>, old: &str, new: &str) {
        let (side, of) = Self::of(new);
        let part = bydate::part(new).map(|(_, part)| part);
        let from = Self::of(old).1;
        let owned = |from: &&String| self.before.contains(&(folder, from.to_string()));
        let owner = from.iter().find(owned).filter(|_| side).cloned();
        for (i, of) in of.into_iter().enumerate() {
            let Some(from) = owner.as_ref().or(from.get(i)) else {
                break;
            };
            let names = self.names.entry((folder, of)).or_default();
            let had = names.entry(from.clone()).or_default();
            had.file |= owner.is_some();
            match (side, part) {
                (true, Some(_)) => had.edits = true,
                (true, None) => had.side = true,
                (false, part) => {
                    had.file = true;
                    had.picture |= part.is_some_and(|part| part != Part::Film);
                }
            }
        }
    }

    /// Takes in a file that is named `old` before the rename.
    fn had(&mut self, folder: Option<&'a Path>, old: &str) {
        let (side, of) = Self::of(old);
        if !side {
            self.before.extend(of.into_iter().map(|of| (folder, of)));
        }
    }

    /// Whether `name` is of use with another file only, and the names that one may have, or its own.
    fn of(name: &str) -> (bool, Vec<String>) {
        let sides: Vec<String> = (bydate::sides_of(name))
            .map(|of| bydate::photo_stem(of).to_lowercase())
            .collect();
        if !sides.is_empty() {
            return (true, sides);
        }
        let stem = Path::new(name).file_stem().and_then(OsStr::to_str);
        let of = bydate::photo_stem(stem.unwrap_or(name));
        (false, vec![of.to_lowercase()])
    }

    /// Whether files of several names have the name of `new`, one of them with its subtitles.
    fn mixes(&self, folder: Option<&'a Path>, new: &str) -> bool {
        let mixed = |of: String| {
            let names = self.names.get(&(folder, of));
            let files = || (names.into_iter().flat_map(HashMap::values)).filter(|had| had.file);
            files().count() > 1 && files().any(|had| had.side || had.edits && !had.picture)
        };
        Self::of(new).1.into_iter().any(mixed)
    }

    /// Whether the file `old` as `new` would have the name of another one's subtitles, or it and
    /// its subtitles that of another file.
    fn joins(&self, folder: Option<&'a Path>, old: &str, new: &str) -> bool {
        let (side, from) = Self::of(old);
        let joined = |(of, from): (String, String)| {
            let names = self.names.get(&(folder, of)).into_iter().flatten();
            (names.filter(|(name, _)| **name != from))
                .any(|(_, had)| had.side || had.edits || side && had.file)
        };
        Self::of(new).1.into_iter().zip(from).any(joined)
    }
}

/// The rows for `items` in the order given. `others` are the paths listed beside them that are not
/// being renamed, each with whether it is a folder. Where a file keeps its name when a text is
/// replaced, a picked one that goes along with it (`film.en.srt`) has the text replaced in its own.
/// A name is taken only by another in the same folder, in the `picky` ones
/// ([`crate::ops::unfit::picky`]) also by one that differs in the case of its letters. What only
/// some drives of a kind refuse is left to the rename.
pub fn plan(
    items: &Items,
    others: &[(&Path, bool)],
    picky: &HashMap<PathBuf, Picky>,
    opts: &Options,
) -> Vec<Row> {
    let (with, picked) = (&items.with, &items.picked);
    let items = &items.items;
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
    let olds: Vec<String> = (items.iter())
        .map(|(path, _)| name(path).unwrap_or_default())
        .collect();
    // A date says nothing of a file's type.
    let keep_ext = opts.keep_ext || matches!(opts.scheme, Scheme::Taken(_));
    let split: Vec<(&str, &str)> = (olds.iter().zip(items))
        .map(|(old, (_, is_dir))| match keep_ext && !is_dir {
            true => split_ext(old),
            false => (old.as_str(), ""),
        })
        .collect();
    let folders: Vec<Option<&Path>> = items.iter().map(|(p, _)| p.parent()).collect();
    let names: Names = (folders.iter().copied())
        .zip(olds.iter().map(String::as_str))
        .collect();
    let photos: Vec<Option<(usize, Cow<str>)>> = (0..items.len())
        .map(|i| photo_of(i, with, folders[i], &olds, &split, &names))
        .collect();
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
    // The new names of the files that change though the one they go along with does not.
    let mut own: HashMap<(Option<&Path>, &str), String> = HashMap::new();
    let mut rows: Vec<Row> = Vec::with_capacity(items.len());
    for (i, old) in olds.iter().enumerate() {
        let (stem, ext) = split[i];
        let (stem, ext) = match (&photos[i], &opts.scheme) {
            (Some((photo, behind)), _) if stems[*photo] != split[*photo].0 => {
                (stems[*photo].clone(), behind.as_ref())
            }
            (
                Some((photo, _)),
                Scheme::Replace {
                    find,
                    with,
                    ignore_case,
                },
            ) => {
                let whole = Path::new(old).file_stem().and_then(OsStr::to_str);
                let whole = whole.filter(|whole| names.contains(&(folders[i], whole)));
                let new = match whole {
                    Some(whole) => (own.get(&(folders[i], whole)))
                        .map(|new| [new.as_str(), &old[whole.len()..]].concat()),
                    None => (picked[i] && old.starts_with(split[*photo].0))
                        .then(|| replace_all(stem, find, with, *ignore_case) + ext)
                        .filter(|new| new != old),
                };
                if let Some(new) = &new {
                    own.insert((folders[i], old), new.clone());
                }
                (new.unwrap_or_else(|| old.clone()), "")
            }
            (Some(_), _) => (old.clone(), ""),
            (
                None,
                Scheme::Replace {
                    find,
                    with,
                    ignore_case,
                },
            ) => (replace_all(stem, find, with, *ignore_case), ext),
            (None, Scheme::Front(text)) => ([text, stem].concat(), ext),
            (None, Scheme::Number { base, .. }) => {
                number += 1;
                (format!("{base} ({number:0digits$})"), ext)
            }
            (None, Scheme::Taken(_)) => (dated[i].clone(), ext),
        };
        rows.push(Row {
            new: [&stem, ext].concat(),
            old: old.clone(),
            problem: None,
        });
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
            others
                .iter()
                .filter_map(|(p, _)| Some((p.parent(), p.file_name()?.to_string_lossy()))),
        )
        .map(|(f, name)| (f, told(folds(f), name)))
        .collect();
    let (mut shared, mut paired) = (Shared::default(), Paired::default());
    let beside: Vec<(Option<&Path>, Cow<str>)> = (others.iter().filter(|(_, is_dir)| !is_dir))
        .filter_map(|(p, _)| Some((p.parent(), p.file_name()?.to_string_lossy())))
        .collect();
    let files = || (folders.iter().zip(&rows).zip(&dirs)).filter(|(_, is_dir)| !**is_dir);
    files().for_each(|((&f, r), _)| paired.had(f, &r.old));
    beside.iter().for_each(|(f, name)| paired.had(*f, name));
    for ((&f, r), _) in files() {
        shared.add(f, &r.old, &r.new);
        paired.add(f, &r.old, &r.new);
    }
    for (f, name) in &beside {
        shared.add(*f, name, name);
        paired.add(*f, name, name);
    }
    let problems: Vec<Option<Problem>> = (folders.iter().zip(&rows).zip(&dirs))
        .map(|((&f, r), is_dir)| {
            if !r.changes() {
                None
            } else if let Some(bad) = r.new.chars().find(|c| matches!(c, '/' | '\0')) {
                Some(Problem::Character(bad))
            } else if !valid(&r.new) {
                Some(Problem::Invalid)
            } else if let Some(bad) = strict(f).then(|| unfit(&r.new)).flatten() {
                Some(Problem::Unfit(bad))
            } else if let name = (f, told(folds(f), r.new.as_str().into()))
                && (kept.contains(&name) || given[&name] > 1)
            {
                Some(Problem::Taken)
            } else if !is_dir && (shared.mixes(f, &r.old, &r.new) || paired.mixes(f, &r.new)) {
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

/// The stem each item gets for its date in `taken`; `olds` are the names, `split` each one's stem
/// and extension, and an item with one of `photos` gets none. Equal dates count from ` (2)` past
/// every name in use, in any case of its letters, as some drives take `a.JPG` and `a.jpg` for one,
/// and past the names of other photos' files and of files that have subtitles. An item that has a
/// name of its date already keeps it, so a second rename changes nothing. `dirs` tells the folders
/// among the items.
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
        stem.strip_prefix(date)
            .is_some_and(|n| n.is_empty() || crate::names::is_paren(n))
    };
    let kept: Vec<bool> = (split.iter().zip(&want))
        .map(|((stem, _), want)| want.as_ref().is_none_or(|w| named(stem, w)))
        .collect();
    let mut along: HashMap<usize, Vec<(&str, &str)>> = HashMap::new();
    for (old, photo) in olds.iter().zip(photos) {
        if let Some((photo, behind)) = photo {
            along
                .entry(*photo)
                .or_default()
                .push((old, behind.as_ref()));
        }
    }
    let full = |stem: &str, ext: &str| (stem.to_owned() + ext).to_lowercase();
    let mut used: HashSet<(Option<&Path>, String)> = HashSet::new();
    let (mut shared, mut paired) = (Shared::default(), Paired::default());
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
            paired.add(f, &name, &name);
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
            let n = next.entry((folders[i], full(&want, ext))).or_insert(1);
            loop {
                let stem = match *n {
                    1 => want.clone(),
                    n => want.clone() + &crate::names::paren(n),
                };
                *n += 1;
                let free = files.iter().all(|(old, ext)| {
                    let new = stem.clone() + ext;
                    !used.contains(&(folders[i], new.to_lowercase()))
                        && !shared.mixes(folders[i], old, &new)
                        && !paired.joins(folders[i], old, &new)
                });
                if free {
                    for (old, ext) in &files {
                        used.insert((folders[i], full(&stem, ext)));
                        shared.add(folders[i], old, &(stem.clone() + ext));
                        paired.add(folders[i], old, &(stem.clone() + ext));
                    }
                    return stem;
                }
            }
        })
        .collect()
}

/// Whether `rows` can be applied: no problem, and at least one name changes.
pub fn ready(rows: &[Row]) -> bool {
    rows.iter().all(|r| r.problem.is_none()) && rows.iter().any(Row::changes)
}

/// The renames that apply `rows` to `paths` (parallel to them), in order. An item whose new name is
/// another's old one, or differs from it only in the case of its letters, waits until that one has
/// its own new name. Only where items wait for each other in a ring does one of them go through a
/// temporary name, which holds `tag` and as much of its old name as fits. So no rename lands on a
/// name still in use, and one that is killed halfway leaves no other file under a hidden name.
pub fn steps(paths: &[PathBuf], rows: &[Row], tag: &str) -> Vec<(PathBuf, PathBuf)> {
    let moves: Vec<(&PathBuf, &Row)> = paths
        .iter()
        .zip(rows)
        .filter(|(_, r)| r.changes())
        .collect();
    let mut holders: HashMap<(Option<&Path>, String), Vec<usize>> = HashMap::new();
    for (i, (p, r)) in moves.iter().enumerate() {
        let held = (p.parent(), r.old.to_lowercase());
        holders.entry(held).or_default().push(i);
    }
    let before: Vec<Vec<usize>> = moves
        .iter()
        .map(|(p, r)| holders.get(&(p.parent(), r.new.to_lowercase())))
        .map(|before| before.cloned().unwrap_or_default())
        .collect();
    let mut after = vec![Vec::new(); moves.len()];
    for (i, before) in before.iter().enumerate() {
        before.iter().for_each(|b| after[*b].push(i));
    }
    let mut waits: Vec<usize> = before.iter().map(Vec::len).collect();
    let mut free: VecDeque<usize> = (0..moves.len()).filter(|i| waits[*i] == 0).collect();
    let mut from: Vec<PathBuf> = moves.iter().map(|(p, _)| (*p).clone()).collect();
    let mut left = vec![false; moves.len()];
    let mut out = Vec::with_capacity(moves.len());
    for at in 0..=moves.len() {
        while let Some(i) = free.pop_front() {
            let (p, r) = moves[i];
            out.push((from[i].clone(), p.with_file_name(&r.new)));
            if !std::mem::replace(&mut left[i], true) {
                release(&after[i], &mut waits, &mut free);
            }
        }
        // One that still has its old name is in a ring.
        if at < moves.len() && !left[at] {
            let (p, r) = moves[at];
            let temp = p.with_file_name(temporary(&format!(".{tag}-{at}-"), &r.old));
            out.push((std::mem::replace(&mut from[at], temp.clone()), temp));
            left[at] = true;
            release(&after[at], &mut waits, &mut free);
        }
    }
    out
}

/// One of the items that each of `after` waits for has given up its name: those that wait for no
/// other go to `free`.
fn release(after: &[usize], waits: &mut [usize], free: &mut VecDeque<usize>) {
    for i in after {
        waits[*i] -= 1;
        if waits[*i] == 0 {
            free.push_back(*i);
        }
    }
}

/// `mark` and `old` as one name. An `old` too long for it loses the end of its stem.
fn temporary(mark: &str, old: &str) -> String {
    let (stem, ext) = split_ext(old);
    let room = NAME_MOST.saturating_sub(mark.len());
    let ext = if ext.len() > room { "" } else { ext };
    let cut = stem.floor_char_boundary(room - ext.len());
    [mark, &stem[..cut], ext].concat()
}

/// A rename of [`apply`] that failed: its source, the error, and the renames before it that
/// could not be reversed, for the undo stack.
#[derive(Debug)]
pub struct Failed {
    pub from: PathBuf,
    pub error: std::io::Error,
    pub left: Vec<(PathBuf, PathBuf)>,
}

/// Runs `steps` in order, none of them replacing a file. On a failure the renames already done
/// are reversed.
pub fn apply(steps: &[(PathBuf, PathBuf)]) -> Result<(), Failed> {
    for (i, (from, to)) in steps.iter().enumerate() {
        if let Err(error) = crate::hidden::rename(from, to) {
            let (name, dir) = (to.file_name(), to.parent());
            let error = match name.zip(dir) {
                Some((name, dir)) => crate::ops::unfit::met(error, name, dir),
                None => error,
            };
            return Err(Failed {
                from: from.clone(),
                error,
                left: reversed(&steps[..i]),
            });
        }
    }
    Ok(())
}

/// Reverses the renames `done`, last first, and gives those that could not be, in their order.
fn reversed(done: &[(PathBuf, PathBuf)]) -> Vec<(PathBuf, PathBuf)> {
    let mut left = Vec::new();
    for (from, to) in done.iter().rev() {
        if let Err(e) = crate::hidden::rename(to, from) {
            log::warn!("reprisefs: could not rename {} back: {e}", to.display());
            left.push((from.clone(), to.clone()));
        }
    }
    left.reverse();
    left
}

/// The most bytes a name has.
const NAME_MOST: usize = 255;

fn valid(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && name.len() <= NAME_MOST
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
    use crate::orient::Taken;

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
            ..Items::default()
        };
        let others: Vec<_> = others.iter().map(|p| (*p, false)).collect();
        super::plan(&items, &others, picky, opts)
    }

    fn replace(find: &str, with: &str, ignore_case: bool, keep_ext: bool) -> Options {
        Options {
            scheme: Scheme::Replace {
                find: find.into(),
                with: with.into(),
                ignore_case,
            },
            keep_ext,
        }
    }

    fn number(base: &str, keep_ext: bool) -> Options {
        Options {
            scheme: Scheme::Number {
                base: base.into(),
                zeros: false,
            },
            keep_ext,
        }
    }

    fn taken(times: &[Option<(i32, i32)>], keep_ext: bool) -> Options {
        let of = |(hour, minute)| Date {
            at: Taken::real([2024, 7, 5], [hour, minute, 0]).unwrap(),
            said: bydate::Said::InFile,
        };
        Options {
            scheme: Scheme::Taken(times.iter().map(|t| t.map(of)).collect()),
            keep_ext,
        }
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
        let zeros = Options {
            scheme: Scheme::Number {
                base: "Bill".into(),
                zeros: true,
            },
            keep_ext: true,
        };
        let ends = |count: usize| {
            let names: Vec<String> = (0..count).map(|n| format!("{n}.pdf")).collect();
            let items: Vec<_> = names.iter().map(|n| (Path::new(n), false)).collect();
            let rows = plan(&items, &[], &[], &zeros);
            [&rows[0], &rows[count - 1]].map(|r| r.new.clone())
        };
        assert_eq!(ends(9), ["Bill (01).pdf", "Bill (09).pdf"]);
        assert_eq!(ends(100), ["Bill (001).pdf", "Bill (100).pdf"]);
        let files: Vec<String> = (0..60)
            .flat_map(|n| [format!("{n}.jpg"), format!("{n}.nef")])
            .collect();
        let files: Vec<&str> = files.iter().map(String::as_str).collect();
        let pictures: Vec<&str> = files.iter().step_by(2).copied().collect();
        let photos = renamed(&pictures, &files, &files, |_| zeros.clone(), |_| false);
        assert_eq!(photos.len(), 120);
        assert_eq!(photos[119].1, "Bill (60).nef", "numbered by the photo");
    }

    #[test]
    fn a_text_goes_in_front_of_every_name_and_a_photos_files_get_it_once() {
        let front = |text: &str, keep_ext| Options {
            scheme: Scheme::Front(text.into()),
            keep_ext,
        };
        let items = [("a.pdf", false), (".profile", false), ("Bills", true)];
        for keep_ext in [true, false] {
            let rows = plan(&at(&items), &[], &[], &front("2024 ", keep_ext));
            assert_eq!(news(&rows), ["2024 a.pdf", "2024 .profile", "2024 Bills"]);
        }
        assert!(!ready(&plan(&at(&items), &[], &[], &front("", true))));
        let files = ["a.jpg", "a.jpg.xmp", "a.nef"];
        let photo = renamed(
            &["a.jpg"],
            &["a.jpg", "a.nef"],
            &files,
            |_| front("a", true),
            |_| false,
        );
        let names = [
            ("a.jpg", "aa.jpg"),
            ("a.jpg.xmp", "aa.jpg.xmp"),
            ("a.nef", "aa.nef"),
        ];
        assert_eq!(pairs(&photo), names);
        let taken = plan(
            &at(&items[..1]),
            &[],
            &[Path::new("2024 a.pdf")],
            &front("2024 ", true),
        );
        assert_eq!(taken[0].problem, Some(Problem::Taken));
        let long = plan(&at(&items[..1]), &[], &[], &front(&"n".repeat(251), true));
        assert_eq!(long[0].problem, Some(Problem::Invalid));
    }

    #[test]
    fn the_plan_refuses_what_a_drive_surely_does_and_names_alike_but_for_case() {
        let picky = |how| HashMap::from([(PathBuf::from("/usb"), how)]);
        let items = [("/usb/a.txt", false), ("/disk/a.txt", false)];
        let on = |how, text: &str, others: &[&str]| {
            let opts = Options {
                scheme: Scheme::Front(text.into()),
                keep_ext: true,
            };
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
            scheme: Scheme::Replace {
                find: "a.txt".into(),
                with: "a.".into(),
                ignore_case: false,
            },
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
        beside.live = (bydate::films(&pictures, &beside).into_iter())
            .map(Into::into)
            .collect();
        Folder {
            dir: "/p".into(),
            pictures,
            beside,
        }
    }

    /// The options for the items of a rename.
    type OptionsOf<'a> = &'a dyn Fn(&[(PathBuf, bool)]) -> Options;

    fn naming(opts: &Options) -> Naming {
        match opts.scheme {
            Scheme::Taken(_) => Naming::New,
            _ if !opts.keep_ext => Naming::Apart,
            Scheme::Number { .. } => Naming::New,
            _ => Naming::Changed,
        }
    }

    /// The items of the picked ones of a folder, their rows and how many files of others keep their
    /// names.
    fn picked_of(
        picked: &[&str],
        folder: Folder,
        opts: impl Fn(&[(PathBuf, bool)]) -> Options,
        dated: impl Fn(&Path) -> bool,
    ) -> (Items, Vec<Row>, usize) {
        let picked: Vec<_> = (picked.iter())
            .map(|n| (Path::new("/p").join(n), false))
            .collect();
        let folders = [folder];
        let items = together(&picked, &folders, naming(&opts(&[])), dated);
        let named: Vec<_> = (items.items.iter())
            .map(|(p, d)| (p.as_path(), *d))
            .collect();
        let files = folders[0].beside.files.iter();
        let others: Vec<PathBuf> = files.map(|n| Path::new("/p").join(n)).collect();
        let others: Vec<(&Path, bool)> = (others.iter().map(|p| (p.as_path(), false)))
            .filter(|p| !named.contains(p))
            .collect();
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
        rows.into_iter()
            .map(|r| (r.old, r.new, r.problem))
            .collect()
    }

    fn pairs(rows: &[(String, String, Option<Problem>)]) -> Vec<(&str, &str)> {
        (rows
            .iter()
            .map(|(old, new, _)| (old.as_str(), new.as_str())))
        .collect()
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
        let items = together(&picked, &[beside], Naming::New, |_| false);
        assert_eq!(
            items.with,
            [None, None, Some(1)],
            "a long film leads itself"
        );
        let named: Vec<_> = (items.items.iter())
            .map(|(p, d)| (p.as_path(), *d))
            .collect();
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
        assert!(
            olds("a.nef").eq(of_the_photo),
            "a raw file brings its photo"
        );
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
            [
                ("a.png", "P (1).png"),
                ("a.heic", "P (2).heic"),
                ("a.aae", "P (2).aae"),
            ]
        );
        let raw = [("b.nef", "P (1).nef"), ("b.xmp", "P (1).xmp")];
        assert_eq!(pairs(&rows(&["b.nef"])), raw);
    }

    #[test]
    fn the_files_named_after_a_renamed_photo_that_keep_their_names_are_counted() {
        let files = [
            "a.jpg",
            "a.jpg.pp3",
            "a.nef",
            "a.txt",
            "ab.txt",
            "b.jpg",
            "b.txt",
        ];
        let left = |picked: &[&str], opts: Options| {
            let folder = folder(&["a.jpg", "a.nef", "b.jpg"], &files);
            picked_of(picked, folder, |_| opts.clone(), |_| false).2
        };
        assert_eq!(left(&["a.jpg"], number("P", true)), 1);
        assert_eq!(left(&["a.jpg", "a.txt"], number("P", true)), 0);
        let all = number("P", false);
        assert_eq!(
            left(&["a.jpg"], all),
            3,
            "the raw file and the settings too"
        );
        let b = replace("b", "c", false, true);
        assert_eq!(left(&["a.jpg", "b.jpg"], b), 1, "a.jpg stays a.jpg");
    }

    #[test]
    fn a_file_goes_with_the_one_it_is_named_after_in_every_way_of_naming() {
        let files = [
            "a.nef",
            "a.nef.pp3",
            "bill.pdf",
            "bill.pdf.sig",
            "bill.txt",
            "film.mkv",
            "film.nfo",
            "film.srt",
            "film.srt.bak",
        ];
        let pictures = ["a.nef", "film.mkv"];
        let new = |picked: &[&str], opts: OptionsOf| {
            let (items, rows, left) = picked_of(picked, folder(&pictures, &files), opts, |_| false);
            assert!(rows.iter().all(|r| r.problem.is_none()), "{rows:?}");
            assert_eq!((left, items.loading.len()), (0, 0));
            rows.into_iter().map(|r| r.new).collect::<Vec<_>>()
        };
        let number = |_: &[(PathBuf, bool)]| number("P", true);
        let films = ["P (1).mkv", "P (1).nfo", "P (1).srt", "P (1).srt.bak"];
        assert_eq!(new(&["film.mkv", "film.srt.bak"], &number), films);
        let some = [
            "film.nfo",
            "film.srt.bak",
            "bill.txt",
            "bill.pdf.sig",
            "bill.pdf",
            "a.nef.pp3",
        ];
        assert_eq!(
            new(&some, &number)[4..],
            [
                "P (2).txt",
                "P (3).pdf",
                "P (3).pdf.sig",
                "P (4).nef",
                "P (4).nef.pp3"
            ]
        );
        let front = |_: &[(PathBuf, bool)]| Options {
            scheme: Scheme::Front("x ".into()),
            keep_ext: true,
        };
        let film = ["film.mkv", "film.srt", "film.srt.bak"];
        assert_eq!(new(&film, &front)[2], "x film.srt");
        let replace = |_: &[(PathBuf, bool)]| replace("srt", "x", false, true);
        assert_eq!(new(&film, &replace)[2], "film.srt");
        let dates = |items: &[(PathBuf, bool)]| taken(&vec![Some((8, 5)); items.len()], true);
        let day = "2024-07-05 08.05.00";
        assert_eq!(
            new(&["film.srt", "film.srt.bak", "a.nef"], &dates),
            [
                format!("{day}.mkv"),
                format!("{day}.nfo"),
                format!("{day}.srt"),
                format!("{day}.srt.bak"),
                format!("{day} (2).nef"),
                format!("{day} (2).nef.pp3"),
            ]
        );
    }

    #[test]
    fn a_file_nobody_picked_comes_along_only_as_a_photo_a_film_or_a_file_for_another() {
        let files = [
            "app.log",
            "app.log.1",
            "app.log.2",
            "film.mkv",
            "film.srt",
            "film.srt.bak",
            "song.lrc",
            "song.mp3",
        ];
        let of = |picked: &[&str]| {
            let opts = |_: &[(PathBuf, bool)]| number("P", true);
            let (items, rows, left) =
                picked_of(picked, folder(&["film.mkv"], &files), opts, |_| false);
            let rows = rows.iter().zip(&items.picked);
            let rows =
                rows.map(|(r, picked)| format!("{}{}", r.new, [" too", ""][*picked as usize]));
            let apart: Vec<_> = items.apart.into_iter().collect();
            (rows.collect::<Vec<_>>().join(", "), left, apart)
        };
        let new = |rows: &str, left| (rows.to_string(), left, Vec::<PathBuf>::new());
        assert_eq!(of(&["app.log.1", "app.log.2"]), new("P (1).1, P (2).2", 0));
        assert_eq!(
            of(&["app.log", "app.log.2"]),
            new("P (1).log, P (1).log.2", 1)
        );
        assert_eq!(of(&["film.srt"]), new("P (1).mkv too, P (1).srt", 1));
        assert_eq!(of(&["song.mp3"]), new("P (1).mp3, P (1).lrc too", 0));
        let lyrics = ("P (1).lrc".to_string(), 0, vec!["/p/song.lrc".into()]);
        assert_eq!(of(&["song.lrc"]), lyrics, "the song keeps its name");
    }

    #[test]
    fn edits_of_a_pixels_photo_and_of_its_raw_file_get_names_of_their_own() {
        let files = [
            "01.COVER.jpg",
            "01.COVER.xmp",
            "02.ORIGINAL.dng",
            "02.ORIGINAL.xmp",
        ]
        .map(|n| format!("PXL_20250101_120000000.RAW-{n}"));
        let files = files.each_ref().map(String::as_str);
        let folder = folder(&[files[0], files[2]], &files);
        let opts = |_: &[(PathBuf, bool)]| number("P", true);
        let (_, rows, _) = picked_of(&files, folder, opts, |_| false);
        assert!(ready(&rows), "{rows:?}");
        let mut new = news(&rows);
        new.sort();
        assert_eq!(
            new,
            ["P (1).dng", "P (1).dng.xmp", "P (1).jpg", "P (1).xmp"]
        );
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
        for picked in [
            [files[0], files[1]],
            [files[1], files[0]],
            [files[3], files[2]],
        ] {
            assert_eq!(
                of(&picked, number("P", true)),
                ends.map(|e| format!("P (1){e}"))
            );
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
            assert_eq!(
                same, files,
                "a photo that keeps its name leaves its files theirs"
            );
        }
    }

    #[test]
    fn a_films_new_name_leaves_its_subtitles_their_languages() {
        let files = [
            "film.en.forced.srt",
            "film.en.srt",
            "film.mkv",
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
            assert_eq!(of(&picked, number("P", true)), (new.into(), 0));
        }
        let (alone, left) = of(&["film.mkv"], number("P", false));
        assert_eq!((&alone[..], left), ("P (1)", 3));
        let day = "2024-07-05 08.05.00";
        let two = ["a.en.srt", "a.mkv", "b.avi"];
        let dates = |items: &[(PathBuf, bool)]| taken(&vec![Some((8, 5)); items.len()], true);
        let folder = folder(&["a.mkv", "b.avi"], &two);
        let (_, rows, _) = picked_of(&two, folder, dates, |_| false);
        let names = [
            format!("{day}.mkv"),
            format!("{day}.en.srt"),
            format!("{day} (2).avi"),
        ];
        assert_eq!(news(&rows), names);
    }

    #[test]
    fn a_file_that_may_belong_to_several_keeps_its_name_unless_all_change_alike() {
        let files = ["film.avi", "film.mkv", "film.srt", "film.srt.bak", "x.txt"];
        let of = |picked: &[&str], opts: Options| {
            let folder = folder(&["film.avi", "film.mkv"], &files);
            picked_of(picked, folder, |_| opts.clone(), |_| false)
        };
        let (_, rows, left) = of(&files, number("P", true));
        assert_eq!(news(&rows), ["P (1).avi", "P (2).mkv", "P (3).txt"]);
        assert_eq!(left, 2);
        let (_, rows, left) = of(&["film.mkv", "x.txt"], number("P", true));
        assert_eq!((rows.len(), left), (2, 2), "film.avi and film.srt stay");
        let (_, rows, left) = of(&["film.srt", "x.txt"], number("P", true));
        assert_eq!((news(&rows), left), (vec!["P (1).txt"], 1));
        let (_, rows, left) = of(&files[..4], replace("film", "P", false, true));
        assert_eq!(news(&rows), ["P.avi", "P.mkv", "P.srt", "P.srt.bak"]);
        assert!(ready(&rows) && left == 0);
    }

    #[test]
    fn a_download_that_is_not_finished_keeps_its_name_and_counts_once() {
        let files = [
            "a.iso",
            "a.iso.part",
            "a.iso.sig",
            "b.crdownload",
            "c.zip",
            "c.zip.sig",
        ];
        for opts in [
            number("P", true),
            number("P", false),
            replace("a", "P", false, true),
        ] {
            let apart = !opts.keep_ext;
            let (items, rows, left) =
                picked_of(&files, folder(&[], &files), |_| opts.clone(), |_| false);
            let olds: Vec<_> = rows.iter().map(|r| r.old.as_str()).collect();
            assert_eq!(items.loading.len(), 2);
            match apart {
                true => assert_eq!(
                    (&olds[..], left),
                    (&["a.iso.sig", "c.zip", "c.zip.sig"][..], 0)
                ),
                false => assert_eq!((&olds[..], left), (&["c.zip", "c.zip.sig"][..], 1)),
            }
        }
    }

    #[test]
    fn two_films_never_get_one_name_where_one_has_subtitles() {
        let files = [
            "a.mkv", "b.avi", "b.srt", "c.mp4", "d.pdf", "d.xmp", "e.txt",
        ];
        let pictures = ["a.mkv", "b.avi", "c.mp4"];
        let dates = |items: &[(PathBuf, bool)]| taken(&vec![Some((8, 5)); items.len()], true);
        let (_, rows, _) = picked_of(&files, folder(&pictures, &files), dates, |_| false);
        let day = "2024-07-05 08.05.00";
        assert_eq!(
            news(&rows),
            [
                format!("{day}.mkv"),
                format!("{day} (2).avi"),
                format!("{day} (2).srt"),
                format!("{day}.mp4"),
                format!("{day} (3).pdf"),
                format!("{day} (3).xmp"),
                format!("{day}.txt"),
            ]
        );
        let to = |old, new, pictures: &[&str], files: &[&str]| {
            let opts = |_: &[(PathBuf, bool)]| replace(old, new, false, true);
            let picked = [files[0]];
            picked_of(&picked, folder(pictures, files), opts, |_| false).1[0]
                .problem
                .clone()
        };
        let other = Some(Problem::OtherFile);
        assert_eq!(to("a", "b", &pictures, &files), other);
        let own = ["b.avi", "b.srt", "a.mkv"];
        assert_eq!(to("b", "a", &pictures, &own), other);
        assert_eq!(
            to("a", "b", &["a.mkv"], &["a.mkv", "b.srt"]),
            None,
            "it had none"
        );
        let photo = ["c.pdf", "b.jpg", "b.xmp"];
        assert_eq!(
            to("c", "b", &["b.jpg"], &photo),
            None,
            "edits are the photo's"
        );
        assert_eq!(to("e", "d", &[], &["e.txt", "d.pdf", "d.xmp"]), other);
        let files = [
            "Movie (1).avi",
            "Movie (1).mkv",
            "Movie (1).srt",
            "clip.mkv",
        ];
        let picked = [
            "clip.mkv",
            "Movie (1).avi",
            "Movie (1).mkv",
            "Movie (1).srt",
        ];
        let folder_of = folder(&["Movie (1).avi", "Movie (1).mkv", "clip.mkv"], &files);
        let opts = |_: &[(PathBuf, bool)]| number("Movie", true);
        let (_, rows, _) = picked_of(&picked, folder_of, opts, |_| false);
        assert_eq!(news(&rows)[0], "Movie (1).mkv");
        assert_eq!(rows[0].problem, other, "the subtitles there stay");
    }

    #[test]
    fn a_replaced_text_changes_a_photos_name_alone_and_its_files_follow() {
        let files = ["a.jpg", "a.jpg.xmp", "a.nef"];
        let opts = |_: &[(PathBuf, bool)]| replace("a", "jpg", false, true);
        let rows = renamed(&["a.jpg.xmp"], &["a.jpg", "a.nef"], &files, opts, |_| false);
        let want = [
            ("a.jpg", "jpg.jpg"),
            ("a.jpg.xmp", "jpg.jpg.xmp"),
            ("a.nef", "jpg.nef"),
        ];
        assert_eq!(pairs(&rows), want);
    }

    #[test]
    fn a_replaced_text_changes_a_picked_subtitles_own_ending_where_its_film_keeps_its_name() {
        let files = [
            "A.en.srt",
            "A.en.srt.bak",
            "A.fr.srt",
            "A.mkv",
            "B.en.srt",
            "B.mkv",
            "c.nef",
            "c.nef.pp3",
        ];
        let of = |picked: &[&str], find: &str, with: &str| {
            let opts = |_: &[(PathBuf, bool)]| replace(find, with, false, true);
            let folder = folder(&["A.mkv", "B.mkv", "c.nef"], &files);
            let (_, rows, left) = picked_of(picked, folder, opts, |_| false);
            assert!(rows.iter().all(|r| r.problem.is_none()), "{rows:?}");
            let changed = rows.iter().filter(|r| r.changes());
            let changed: Vec<_> = changed.map(|r| format!("{} {}", r.old, r.new)).collect();
            (changed.join(", "), left)
        };
        let both = ["A.en.srt", "B.en.srt"];
        let new = "A.en.srt A.srt, B.en.srt B.srt";
        assert_eq!(of(&both, ".en", "").0, new);
        assert_eq!(
            of(&["A.mkv", "A.fr.srt"], "fr", "de").0,
            "A.fr.srt A.de.srt"
        );
        assert_eq!(
            of(&["A.en.srt", "A.en.srt.bak"], ".en", "").0,
            "A.en.srt A.srt, A.en.srt.bak A.srt.bak"
        );
        assert_eq!(of(&["A.mkv"], ".en", ""), (String::new(), 0), "not picked");
        let settings = of(&["c.nef", "c.nef.pp3"], "nef", "raw");
        assert_eq!(settings.0, "", "the settings stay with their file");
    }

    #[test]
    fn a_photo_never_takes_a_name_other_photos_files_have() {
        let files = [
            "a.jpg",
            "a.nef",
            "b.jpg",
            "v.mov",
            "x.png",
            "y.nef",
            "z.jpg.xmp",
        ];
        let pictures = ["a.jpg", "a.nef", "b.jpg", "x.png", "y.nef"];
        let to = |with: &'static str| {
            let opts = move |_: &[(PathBuf, bool)]| replace("b", with, false, true);
            renamed(&["b.jpg"], &pictures, &files, opts, |_| false)[0]
                .2
                .clone()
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
        let files = [
            "2024-07-05 08.05.00.nef",
            "a.heic",
            "b.jpg",
            "b.nef",
            "b.png",
        ];
        let pictures = [
            "2024-07-05 08.05.00.nef",
            "a.heic",
            "b.jpg",
            "b.nef",
            "b.png",
        ];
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
        let items = [
            ("IMG_001.JPG", false),
            ("img_002.jpg", false),
            ("Straße img", false),
        ];
        let rows = plan(
            &at(&items),
            &[],
            &[],
            &replace("img_", "Holiday ", true, true),
        );
        assert_eq!(
            news(&rows),
            ["Holiday 001.JPG", "Holiday 002.jpg", "Straße img"]
        );
        let rows = plan(
            &at(&items),
            &[],
            &[],
            &replace("img_", "Holiday ", false, true),
        );
        assert_eq!(
            news(&rows),
            ["IMG_001.JPG", "Holiday 002.jpg", "Straße img"]
        );
        let rows = plan(
            &at(&[("STRASSE", false)]),
            &[],
            &[],
            &replace("straße", "x", true, true),
        );
        assert_eq!(
            news(&rows),
            ["STRASSE"],
            "no match across a folded expansion"
        );
    }

    #[test]
    fn an_empty_find_changes_nothing_and_is_not_ready() {
        let rows = plan(
            &at(&[("a", false), ("b", false)]),
            &[],
            &[],
            &replace("", "x", false, true),
        );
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
        let items = [
            (Path::new("/a/x.txt"), false),
            (Path::new("/b/x.txt"), false),
        ];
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
        let items = [("a", false), ("b", false), ("c", false)];
        for (with, problem) in [
            ("x/y", Problem::Character('/')),
            (".", Problem::Invalid),
            ("..", Problem::Invalid),
            (&"n".repeat(256), Problem::Invalid),
        ] {
            let rows = plan(&at(&items[..1]), &[], &[], &replace("a", with, false, true));
            assert_eq!(rows[0].problem, Some(problem), "{with:?}");
        }
        let rows = plan(&at(&items), &[], &[], &replace("b", "\0", false, true));
        assert_eq!(rows[1].problem, Some(Problem::Character('\0')));
    }

    #[test]
    fn names_taken_by_each_other_go_through_temporary_names() {
        let dir = PathBuf::from("/home/u/Pictures");
        let paths = vec![dir.join("a"), dir.join("b"), dir.join("c")];
        let items = [("a", false), ("b", false), ("c", false)];
        let rows = plan(&at(&items), &[], &[], &number("x", true));
        assert_eq!(
            steps(&paths, &rows, "t"),
            vec![
                (dir.join("a"), dir.join("x (1)")),
                (dir.join("b"), dir.join("x (2)")),
                (dir.join("c"), dir.join("x (3)")),
            ]
        );
        let rows = plan(&at(&items[..2]), &[], &[], &replace("", "", false, true));
        assert!(steps(&paths[..2], &rows, "t").is_empty());
        let rows = vec![
            Row {
                old: "a".into(),
                new: "b".into(),
                problem: None,
            },
            Row {
                old: "b".into(),
                new: "a".into(),
                problem: None,
            },
        ];
        assert_eq!(
            steps(&paths[..2], &rows, "t"),
            vec![
                (dir.join("a"), dir.join(".t-0-a")),
                (dir.join("b"), dir.join("a")),
                (dir.join(".t-0-a"), dir.join("b")),
            ]
        );
        let case = Row {
            old: "a".into(),
            new: "A".into(),
            problem: None,
        };
        assert_eq!(
            steps(&paths[..1], &[case], "t"),
            [
                (dir.join("a"), dir.join(".t-0-a")),
                (dir.join(".t-0-a"), dir.join("A")),
            ],
            "a drive may take both for one name"
        );
        assert_eq!(temporary(".t-0-", "Bill.pdf"), ".t-0-Bill.pdf");
        let long = temporary(".t-0-", &format!("{}.jpg", "\u{e9}".repeat(125)));
        let kept = "\u{e9}".repeat(123);
        assert_eq!(long, format!(".t-0-{kept}.jpg"), "254 of 255 bytes");
    }

    #[test]
    fn only_names_that_wait_for_each_other_in_a_ring_go_through_a_hidden_one() {
        let dir = PathBuf::from("/home/u/Pictures");
        let run = |names: &[(&str, &str)]| {
            let paths: Vec<PathBuf> = names.iter().map(|(old, _)| dir.join(old)).collect();
            let rows: Vec<Row> = (names.iter())
                .map(|(old, new)| Row {
                    old: (*old).into(),
                    new: (*new).into(),
                    problem: None,
                })
                .collect();
            let name = |p: &Path| p.file_name().unwrap().to_string_lossy().into_owned();
            let steps = steps(&paths, &rows, "t");
            let mut there: HashMap<String, &str> =
                names.iter().map(|(old, _)| ((*old).into(), *old)).collect();
            for (from, to) in &steps {
                let file = there.remove(&name(from)).expect("a file to rename");
                let taken = |n: &String| n.to_lowercase() == name(to).to_lowercase();
                assert!(!there.keys().any(taken), "{to:?} is taken");
                there.insert(name(to), file);
            }
            let want: HashMap<String, &str> = names
                .iter()
                .map(|(old, new)| ((*new).into(), *old))
                .collect();
            assert_eq!(there, want);
            steps
                .iter()
                .filter(|(_, to)| name(to).starts_with(".t-"))
                .count()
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
        let paths: Vec<PathBuf> = (2..=50_001).map(at).collect();
        let rows: Vec<Row> = (2..=50_001)
            .map(|i| Row {
                old: format!("x ({i}).jpg"),
                new: format!("x ({}).jpg", i - 1),
                problem: None,
            })
            .collect();
        let steps = steps(&paths, &rows, "t");
        assert_eq!(steps.len(), 50_000);
        assert_eq!(steps[0], (at(2), at(1)));
    }

    #[test]
    fn apply_swaps_names_and_a_failure_puts_every_name_back() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let d = dir.path();
        std::fs::write(d.join("a"), "A").expect("write");
        std::fs::write(d.join("b"), "B").expect("write");
        let paths = vec![d.join("a"), d.join("b")];
        let rows = vec![
            Row {
                old: "a".into(),
                new: "b".into(),
                problem: None,
            },
            Row {
                old: "b".into(),
                new: "a".into(),
                problem: None,
            },
        ];
        apply(&steps(&paths, &rows, "t")).expect("the swap applies");
        assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "B");
        assert_eq!(std::fs::read_to_string(d.join("b")).unwrap(), "A");

        std::fs::write(d.join("c"), "C").expect("write");
        let s = vec![(d.join("a"), d.join("x")), (d.join("b"), d.join("c"))];
        let failed = apply(&s).expect_err("c is taken");
        assert_eq!(failed.from, d.join("b"));
        assert!(failed.left.is_empty(), "the first rename was reversed");
        assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "B");
        assert!(!d.join("x").exists());
    }

    #[test]
    fn a_name_that_cannot_go_back_keeps_no_other_from_it() {
        let dir = tempfile::tempdir().unwrap();
        let at = |n: &str| dir.path().join(n);
        for n in ["a", "x", "y", "z"] {
            std::fs::write(at(n), n).unwrap();
        }
        let done = [("b", "x"), ("a", "y"), ("c", "z")].map(|(a, b)| (at(a), at(b)));
        assert_eq!(reversed(&done), done[1..2], "another file took the name a");
        for (n, was) in [("a", "a"), ("b", "x"), ("c", "z"), ("y", "y")] {
            assert_eq!(std::fs::read_to_string(at(n)).unwrap(), was);
        }
    }

    #[test]
    fn a_rotation_among_the_items_is_not_a_clash() {
        let items = [("Photo (1)", false), ("Photo (2)", false)];
        let rows = plan(
            &at(&items),
            &[],
            &[],
            &replace("Photo", "Photo", false, true),
        );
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
                    Some(Problem::Character('/'))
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
        for p in [
            None,
            Some(Problem::Taken),
            Some(Problem::Invalid),
            Some(Problem::Character('/')),
        ] {
            assert!(seen.contains(&p), "the sample gives {p:?}");
        }
    }

    #[test]
    fn planning_twenty_thousand_items_finishes_in_seconds() {
        let paths: Vec<PathBuf> = (0..40_000)
            .map(|i| PathBuf::from(format!("/home/u/Pictures/photo {i}.jpg")))
            .collect();
        let (picked, rest) = paths.split_at(20_000);
        let items: Vec<(&Path, bool)> = picked.iter().map(|p| (p.as_path(), false)).collect();
        let others: Vec<&Path> = rest.iter().map(PathBuf::as_path).collect();
        let start = std::time::Instant::now();
        for opts in [
            number("holiday", true),
            replace("photo", "image", false, true),
        ] {
            let rows = plan(&items, &[], &others, &opts);
            assert!(ready(&rows), "{opts:?}");
            assert_eq!(steps(picked, &rows, "t").len(), 20_000);
        }
        let took = start.elapsed();
        assert!(
            took < std::time::Duration::from_secs(10),
            "two plans and steps of 20,000 items beside 20,000 others take under 10 s, took {took:?}"
        );
    }
}
