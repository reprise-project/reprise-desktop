//! Photos and films by the date their camera wrote in them, else the one in their name: the read of
//! each one's date ([`read_all`]), the plan of a move into a folder per year or month ([`plan`]) and
//! the name a rename by date gives ([`stem`]). A date is the camera's own clock, so a folder or name
//! does not depend on where the computer stands, but for a film or name that gives it in UTC.
//!
//! A sort and a rename take a photo's raw files, edits (`.xmp`, `.aae`) and the short film of a Live
//! Photo along: the files beside it with its name up to the extension (`a.nef`, `a.xmp`, `a.mov` for
//! `a.jpg`) or its whole name (`a.jpg.xmp`), and the edits of such a raw file (`a.nef.xmp`). Each
//! goes with one photo, of several with its name the one the camera made ([`rank`]), else the first
//! of the list that moves. But edits named after a whole file of the folder are that file's alone and
//! stay when it stays, and a film that is not known to run at most [`LIVE_MOST`] seconds is one of
//! its own. While another picture of the name stays, not picked, the files that nobody picked stay
//! with it, unless the picked one is the camera's. A raw file is never sorted by itself; one no photo
//! has the name of leads its files in a rename.

use crate::orient::{self, Taken};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    Year,
    Month,
}

impl By {
    /// The folder for a photo of `t`: its digits alone, so folders list by date in every language.
    pub fn folder(self, t: Taken) -> String {
        match self {
            By::Year => format!("{:04}", t.year),
            By::Month => format!("{:04}-{:02}", t.year, t.month),
        }
    }
}

/// Where a photo's date comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Said {
    InFile,
    InName,
    /// The name gives a day alone.
    DayInName,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Date {
    /// At midnight for a [`Said::DayInName`].
    pub at: Taken,
    pub said: Said,
}

/// The name of a photo of `date` without its extension, `2024-07-15 20.05.00`, or `2024-07-15` for a
/// day alone: names list by date and every drive takes them.
pub fn stem(date: Date) -> String {
    let t = date.at;
    let day = format!("{:04}-{:02}-{:02}", t.year, t.month, t.day);
    match date.said {
        Said::DayInName => day,
        _ => format!("{day} {:02}.{:02}.{:02}", t.hour, t.minute, t.second),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Photo {
    pub path: PathBuf,
    pub taken: Option<Date>,
}

/// The extensions of cameras' raw files.
const RAW: [&str; 28] = [
    "3fr", "arw", "cr2", "cr3", "crw", "dcr", "dng", "erf", "fff", "gpr", "iiq", "k25", "kdc",
    "mef", "mos", "mrw", "nef", "nrw", "orf", "pef", "raf", "raw", "rw2", "rwl", "sr2", "srf",
    "srw", "x3f",
];

/// The extensions of pictures that can have raw files or edits, for [`part`].
const PICTURE: [&str; 13] = [
    "jpg", "jpeg", "jpe", "heic", "heif", "hif", "png", "tif", "tiff", "jxl", "webp", "avif", "gif",
];

/// What a file is to the photos beside it, by its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Photo,
    /// A raw file or edits, which a photo of its name takes along.
    Along,
    /// A film, which a photo of its name takes along, but which may be one of its own.
    Film,
}

/// The name a file of a photo shares with the rest of them, `a` for `a.jpg`, `a.nef` and
/// `a.jpg.xmp`, and what it is of them. None for a file no photo has to do with.
pub(crate) fn part(name: &str) -> Option<(&str, Part)> {
    let path = Path::new(name);
    let stem = |p: &'_ Path| p.file_stem()?.to_str().map(str::len);
    let own = &name[..stem(path)?];
    let whole = Path::new(own);
    if is_edits(path) && (is_raw(whole) || has_ext(whole, &PICTURE)) {
        return Some((&own[..stem(whole)?], Part::Along));
    }
    if is_film(path) {
        return Some((own, Part::Film));
    }
    match goes_along(path) {
        true => Some((own, Part::Along)),
        false => has_ext(path, &PICTURE).then_some((own, Part::Photo)),
    }
}

fn has_ext(name: &Path, any: &[&str]) -> bool {
    name.extension()
        .is_some_and(|e| any.iter().any(|a| e.eq_ignore_ascii_case(a)))
}

fn is_raw(name: &Path) -> bool {
    has_ext(name, &RAW)
}

/// Which of the pictures of one name the camera made and which are exports of it: the lower goes
/// first.
pub(crate) fn rank(photo: &Path) -> usize {
    let by_camera: [&[&str]; 3] = [&RAW, &["heic", "heif", "hif"], &["jpg", "jpeg", "jpe"]];
    let of = by_camera.iter().position(|any| has_ext(photo, any));
    of.unwrap_or(by_camera.len())
}

/// Whether `photo` has a type no camera writes ([`rank`]).
fn is_export(photo: &Path) -> bool {
    rank(photo) == 3
}

fn is_edits(name: &Path) -> bool {
    has_ext(name, &["xmp", "aae"])
}

/// The most seconds the film of a Live Photo runs.
const LIVE_MOST: u64 = 10;

/// Whether a film that says it runs `seconds` ([`crate::film::Film::seconds`]) can be a Live Photo's.
/// One that does not say is a longer one written in parts.
pub fn is_live(seconds: Option<u64>) -> bool {
    seconds.is_some_and(|s| (1..=LIVE_MOST).contains(&s))
}

fn is_film(name: &Path) -> bool {
    has_ext(name, &["mov", "mp4"])
}

/// The files of `beside` that would be a Live Photo's film by their names, for [`Beside::live`]
/// when their length says so ([`is_live`]).
pub fn films<'a>(pictures: &[PathBuf], beside: &'a Beside) -> Vec<&'a OsStr> {
    let named: HashSet<&OsStr> = pictures.iter().filter_map(|p| p.file_stem()).collect();
    (beside.files.iter().map(OsString::as_os_str))
        .filter(|f| is_film(Path::new(f)) && !beside.links.contains(*f))
        .filter(|f| (Path::new(f).file_stem()).is_some_and(|s| named.contains(s)))
        .collect()
}

/// Whether a photo takes a file of this name along when it belongs to one, whatever is in it.
fn goes_along(name: &Path) -> bool {
    is_raw(name) || is_edits(name)
}

/// Whether `name` is a raw file's, edits' or a film's, which can belong to a photo beside it.
pub fn may_belong(name: &str) -> bool {
    let name = Path::new(name);
    goes_along(name) || is_film(name)
}

/// What else the photos' folder holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Beside {
    /// The names in it that are no folder's.
    pub files: Vec<OsString>,
    /// Those of `files` that are links or no plain files, which go along with no photo.
    pub links: HashSet<OsString>,
    /// Those of `files` that are the film of a Live Photo ([`films`]).
    pub live: HashSet<OsString>,
    /// Those of `files` that a sort of some picked photos leaves out.
    pub unpicked: HashSet<OsString>,
    /// Those of [`folder_names`] that something other than a folder has.
    pub in_way: BTreeSet<String>,
}

impl Beside {
    /// Whether `name` is a file a photo takes along when it belongs to one.
    fn goes_along(&self, name: &OsStr) -> bool {
        (goes_along(Path::new(name)) || self.live.contains(name)) && !self.links.contains(name)
    }
}

/// A file a sort moves into `folder`, beside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Move {
    pub path: PathBuf,
    pub folder: String,
    /// The photo or raw file it goes along with, which moves before it, with nothing but files of
    /// the same photo between; None for a photo.
    pub with: Option<PathBuf>,
}

/// What a sort does with its photos.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub moves: Vec<Move>,
    /// The folders they go to by name, with how many files go into each, those that go along among
    /// them.
    pub folders: BTreeMap<String, usize>,
    /// The names of the photos whose date is the one in their name, by the folder they go to.
    pub by_name: BTreeMap<String, Vec<String>>,
    /// The folders that cannot be made, as a file has their name, with the photos that stay for it.
    pub blocked: BTreeMap<String, usize>,
    /// The files that go along with a photo.
    pub along: usize,
    /// Files named after a photo that moves, which stay.
    pub companions: usize,
    /// The names of the photos without a date that can be read, which stay.
    pub undated: Vec<String>,
    /// Photos whose folder has the name they would move to, which stay.
    pub placed: usize,
}

/// The sort of `photos`, taking the files that belong to them `along` or leaving them.
pub fn plan(photos: &[Photo], by: By, along: bool, beside: &Beside) -> Plan {
    let mut out = Plan::default();
    let name = |p: &Photo| {
        let name = p.path.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    };
    let live = |p: &Photo| (p.path.file_name()).is_some_and(|name| beside.live.contains(name));
    let (films, photos): (Vec<_>, Vec<_>) = photos.iter().partition(|p| live(p));
    let (raw, photos): (Vec<_>, Vec<_>) = photos.into_iter().partition(|p| is_raw(&p.path));
    let named: HashSet<&OsStr> = (photos.iter().filter(|p| !leaves(&p.path)))
        .flat_map(|p| names(&p.path))
        .collect();
    out.undated = (raw.iter())
        .filter(|p| p.path.file_stem().is_none_or(|s| !named.contains(s)))
        .map(|p| name(p))
        .collect();
    let led: HashSet<&OsStr> = raw.iter().filter_map(|p| p.path.file_stem()).collect();
    out.companions = (films.iter().filter_map(|p| p.path.file_stem()))
        .filter(|s| !named.contains(s) && !led.contains(s))
        .count();
    let mut moves = Vec::new();
    for p in &photos {
        let Some(folder) = p.taken.map(|t| by.folder(t.at)) else {
            out.undated.push(name(p));
            continue;
        };
        let held_by = p.path.parent().and_then(Path::file_name);
        if held_by == Some(folder.as_ref()) {
            out.placed += 1;
            continue;
        }
        if beside.in_way.contains(&folder) {
            *out.blocked.entry(folder).or_default() += 1;
            continue;
        }
        *out.folders.entry(folder.clone()).or_default() += 1;
        if p.taken.is_some_and(|t| t.said != Said::InFile) {
            let names = out.by_name.entry(folder.clone()).or_default();
            names.push(name(p));
        }
        moves.push((&p.path, folder));
    }
    let own: HashSet<&OsStr> = photos.iter().filter_map(|p| p.path.file_name()).collect();
    let picked = |name: &OsStr| !beside.unpicked.contains(name);
    let leading = moves.iter().map(|(p, _)| p.as_path()).enumerate();
    let mut leading: Vec<(usize, &Path)> = leading.collect();
    leading.sort_by_key(|(_, p)| rank(p));
    let named_after: Vec<&Path> = leading.iter().map(|(_, p)| *p).collect();
    out.companions += left(&named_after, &own, beside);
    let mut belong = belonging(leading.into_iter(), &own, &picked, beside);
    for (i, (photo, folder)) in moves.into_iter().enumerate() {
        let files = belong.remove(&i).unwrap_or_default();
        let of = |path: PathBuf, with| Move {
            path,
            folder: folder.clone(),
            with,
        };
        out.moves.push(of(photo.clone(), None));
        for (name, raw) in files {
            if !along || !beside.goes_along(name) {
                continue;
            }
            out.along += 1;
            *out.folders.entry(folder.clone()).or_default() += 1;
            let with = raw.map_or_else(|| photo.clone(), |raw| photo.with_file_name(raw));
            (out.moves).push(of(photo.with_file_name(name), Some(with)));
        }
    }
    out.companions -= out.along;
    out
}

/// The files of `beside` that go along with each of `photos`, by its place among them, when those
/// `picked` move. A raw file among `photos` leads its edits when no other of them has its name but
/// exports that nobody picked, else it goes along too.
pub(crate) fn along<'a>(
    photos: &[&'a Path],
    picked: &dyn Fn(&OsStr) -> bool,
    beside: &'a Beside,
) -> BTreeMap<usize, Vec<&'a OsStr>> {
    let stays = |p: &Path| is_export(p) && !p.file_name().is_some_and(picked);
    let named: HashSet<&OsStr> = (photos
        .iter()
        .filter(|p| !is_raw(p) && !leaves(p) && !stays(p)))
    .flat_map(|p| names(p))
    .collect();
    let leads = |p: &Path| !is_raw(p) || p.file_stem().is_none_or(|s| !named.contains(s));
    let leading = || (photos.iter().copied().enumerate()).filter(|(_, p)| leads(p));
    let own: HashSet<&OsStr> = leading().filter_map(|(_, p)| p.file_name()).collect();
    (belonging(leading(), &own, picked, beside).into_iter())
        .map(|(i, files)| {
            let files = files.into_iter().map(|(name, _)| name);
            (i, files.filter(|name| beside.goes_along(name)).collect())
        })
        .collect()
}

/// Whether `photo` is a film, which leaves a picture or raw file of its name the files that have
/// only that name.
fn leaves(photo: &Path) -> bool {
    !is_raw(photo) && !has_ext(photo, &PICTURE)
}

/// The names files that belong to `photo` have before their own extension.
fn names(photo: &Path) -> impl Iterator<Item = &OsStr> {
    [photo.file_stem(), photo.file_name()].into_iter().flatten()
}

/// How many files of the folder are named after one of the `renamed` photos and keep their names,
/// being none of `items`.
pub(crate) fn left<'a>(
    renamed: &[&'a Path],
    items: &HashSet<&'a OsStr>,
    beside: &'a Beside,
) -> usize {
    let renamed = renamed.iter().copied().enumerate();
    (belonging(renamed, items, &|_| true, beside).values())
        .map(Vec::len)
        .sum()
}

/// The files of `beside` that belong to each of `photos`, by the number given with it, with the raw
/// file one is the edits of, which comes before it. `own` are the photos of the sort, which belong
/// to none. Of several with one name the first has the files. While a picture stays that is not
/// `picked`, a picked one of its name that does not go before it by [`rank`] takes of the files they
/// share only the picked ones.
fn belonging<'a>(
    photos: impl Iterator<Item = (usize, &'a Path)>,
    own: &HashSet<&'a OsStr>,
    picked: &dyn Fn(&OsStr) -> bool,
    beside: &'a Beside,
) -> BTreeMap<usize, Vec<(&'a OsStr, Option<&'a OsStr>)>> {
    let pictured: HashSet<&OsStr> = (beside.files.iter().map(Path::new))
        .filter(|f| is_raw(f) || has_ext(f, &PICTURE))
        .filter_map(Path::file_stem)
        .collect();
    let mut staying: HashMap<&OsStr, usize> = HashMap::new();
    let pictures = (beside.files.iter().map(Path::new))
        .filter(|f| has_ext(f, &PICTURE) && !beside.links.contains(f.as_os_str()))
        .filter(|f| !picked(f.as_os_str()));
    for (stem, rank) in pictures.filter_map(|f| Some((f.file_stem()?, rank(f)))) {
        let best = staying.entry(stem).or_insert(rank);
        *best = rank.min(*best);
    }
    let mut first: HashMap<&OsStr, usize> = HashMap::new();
    let mut whole: HashMap<&OsStr, usize> = HashMap::new();
    let mut shares: HashSet<usize> = HashSet::new();
    for (i, photo) in photos {
        let leads = !is_raw(photo) && photo.file_name().is_some_and(picked);
        let other = photo.file_stem().and_then(|s| staying.get(s));
        if leads && other.is_some_and(|&other| other <= rank(photo)) {
            shares.insert(i);
        }
        let left = photo
            .file_stem()
            .filter(|s| leaves(photo) && pictured.contains(s));
        for name in names(photo).filter(|n| Some(*n) != left) {
            first.entry(name).or_insert(i);
        }
        whole.extend(photo.file_name().map(|name| (name, i)));
    }
    let there: HashSet<&OsStr> = beside.files.iter().map(OsString::as_os_str).collect();
    let photo_of = |file: &OsStr| first.get(Path::new(file).file_stem()?).copied();
    let of = |file: &'a OsStr| {
        let named = Path::new(file).file_stem()?;
        if !is_edits(Path::new(file)) || !there.contains(named) {
            return Some((photo_of(file)?, None));
        }
        let raw = is_raw(Path::new(named)) && beside.goes_along(named);
        match raw {
            true => Some((photo_of(named)?, Some(named))),
            false => Some((*whole.get(named)?, None)),
        }
    };
    let mut files: Vec<&OsStr> = there.difference(own).copied().collect();
    files.sort_unstable();
    let mut out: BTreeMap<usize, Vec<_>> = BTreeMap::new();
    for file in files {
        let Some((i, raw)) = of(file) else {
            continue;
        };
        let its_own = || Path::new(file).file_stem().and_then(|s| whole.get(s)) == Some(&i);
        if !shares.contains(&i) || picked(raw.unwrap_or(file)) || its_own() {
            out.entry(i).or_default().push((file, raw));
        }
    }
    out
}

/// Every folder a sort of `photos` may name, by year and by month.
pub fn folder_names(photos: &[Photo]) -> BTreeSet<String> {
    (photos.iter().filter_map(|p| p.taken))
        .flat_map(|t| [By::Year.folder(t.at), By::Month.folder(t.at)])
        .collect()
}

/// Whether something other than a folder is at `path`.
pub fn in_way(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok() && !path.is_dir()
}

/// When the photo `path` was taken, by the Exif of a JPEG, PNG, JPEG XL, HEIC or TIFF.
pub fn taken(path: &Path) -> Option<Taken> {
    let (_, exif) = crate::exif::opening(path)?;
    orient::exif_taken_at(&exif?)
}

/// When the photo or film `path` was taken: what is written in it, else the date in its name. A raw
/// file has none. A name's date with a time goes before a film's in UTC, as some cameras write their
/// own time there.
pub fn date(path: &Path) -> Option<Date> {
    if is_raw(path) {
        return None;
    }
    let now = Taken::now()?;
    let in_file = |at: Option<Taken>| {
        at.filter(|t| *t <= now).map(|at| Date {
            at,
            said: Said::InFile,
        })
    };
    if let Some(at) = taken(path) {
        return Some(Date {
            at,
            said: Said::InFile,
        });
    }
    let film = crate::film::read(path).unwrap_or_default();
    let named = crate::namedate::read(&path.file_name()?.to_string_lossy(), now);
    in_file(film.created)
        .or(named.filter(|d| d.said == Said::InName))
        .or_else(|| in_file(film.taken))
        .or(named)
}

/// The date of each of `paths`, each read by `read` ([`date`]), which holds it to a deadline. The
/// first that misses it fails them all, as the drive no longer answers. None once `stop` is set.
pub fn read_all(
    paths: Vec<PathBuf>,
    stop: &Arc<AtomicBool>,
    read: impl Fn(&Path) -> std::io::Result<Option<Date>>,
) -> Option<std::io::Result<Vec<Photo>>> {
    let mut out = Vec::with_capacity(paths.len());
    for path in paths {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        match read(&path) {
            Ok(taken) => out.push(Photo { taken, path }),
            Err(e) => return Some(Err(e)),
        }
    }
    Some(Ok(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(year: i32, month: i32) -> Option<Date> {
        let said = Said::InFile;
        moment(year, month).map(|at| Date { at, said })
    }

    fn moment(year: i32, month: i32) -> Option<Taken> {
        Some(Taken {
            year,
            month,
            day: 15,
            hour: 20,
            minute: 5,
            second: 0,
        })
    }

    fn photo(path: &str, taken: Option<Date>) -> Photo {
        Photo {
            path: path.into(),
            taken,
        }
    }

    #[test]
    fn photos_go_into_a_folder_per_year_or_month_and_undated_or_placed_ones_stay() {
        let photos = [
            photo("/p/2024/a.jpg", at(2024, 7)),
            photo("/p/2024/b.jpg", at(987, 12)),
            photo("/p/2024/c.jpg", None),
            photo("/p/2024/d.jpg", at(2024, 11)),
            photo("/p/2024/e.jpg", at(2024, 7)),
        ];
        let by_year = plan(&photos, By::Year, true, &Beside::default());
        assert_eq!(moved(&by_year), [("/p/2024/b.jpg", "0987", None)]);
        assert_eq!((by_year.undated.len(), by_year.placed), (1, 3));
        let by_month = plan(&photos, By::Month, true, &Beside::default());
        let folders: Vec<_> = by_month.folders.into_iter().collect();
        assert_eq!(
            folders,
            [
                ("0987-12".to_string(), 1),
                ("2024-07".to_string(), 2),
                ("2024-11".to_string(), 1)
            ]
        );
        assert_eq!((by_month.undated.len(), by_month.placed), (1, 0));
    }

    #[test]
    fn photos_whose_folder_is_a_files_name_stay_and_the_files_named_after_a_moving_one_count() {
        let photos = [
            photo("/p/a.jpg", at(2024, 7)),
            photo("/p/b.jpg", at(2023, 1)),
            photo("/p/a.png", None),
        ];
        let names: Vec<String> = folder_names(&photos).into_iter().collect();
        assert_eq!(names, ["2023", "2023-01", "2024", "2024-07"]);
        let files = [
            "a.jpg",
            "b.jpg",
            "a.png",
            "a.xmp",
            "a.jpg.xmp",
            "a.mov",
            "b.mov",
            "ab.mov",
        ];
        let beside = Beside {
            files: files.map(OsString::from).into(),
            in_way: ["2023".to_string()].into(),
            ..Beside::default()
        };
        let by_year = plan(&photos, By::Year, false, &beside);
        assert_eq!(moved(&by_year), [("/p/a.jpg", "2024", None)]);
        assert_eq!(by_year.blocked, [("2023".to_string(), 1)].into());
        assert_eq!(by_year.companions, 3, "a's two .xmp and its .mov, left");
        let by_month = plan(&photos, By::Month, false, &beside);
        assert_eq!((by_month.moves.len(), by_month.companions), (2, 4));
    }

    #[test]
    fn a_photos_raw_files_edits_and_film_go_along_after_it_and_no_other_kind_does() {
        let photos = [
            photo("/p/a.NEF", at(2020, 1)),
            photo("/p/a.jpg", at(2024, 7)),
            photo("/p/alone.nef", at(2020, 1)),
            photo("/p/b.jpg", None),
        ];
        let beside = Beside {
            files: [
                "a.NEF",
                "a.jpg",
                "a.XMP",
                "a.jpg.xmp",
                "a.NEF.xmp",
                "a.AAE",
                "a.MOV",
                "a.mp4",
                "a.txt",
                "a.dng",
                "ab.xmp",
                "alone.nef",
                "alone.xmp",
                "b.jpg",
                "b.nef",
                "b.xmp",
            ]
            .map(OsString::from)
            .into(),
            links: [OsString::from("a.dng")].into(),
            live: [OsString::from("a.MOV")].into(),
            ..Beside::default()
        };
        let sorted = plan(&photos, By::Year, true, &beside);
        let with = Some("/p/a.jpg");
        assert_eq!(
            moved(&sorted),
            [
                ("/p/a.jpg", "2024", None),
                ("/p/a.AAE", "2024", with),
                ("/p/a.MOV", "2024", with),
                ("/p/a.NEF", "2024", with),
                ("/p/a.NEF.xmp", "2024", Some("/p/a.NEF")),
                ("/p/a.XMP", "2024", with),
                ("/p/a.jpg.xmp", "2024", with),
            ]
        );
        assert_eq!(sorted.folders, [("2024".to_string(), 7)].into());
        assert_eq!(
            (sorted.along, sorted.companions),
            (6, 3),
            "a link and a long film stay"
        );
        assert_eq!(sorted.undated, ["alone.nef", "b.jpg"]);
        let left = plan(&photos, By::Year, false, &beside);
        assert_eq!(moved(&left), [("/p/a.jpg", "2024", None)]);
        assert_eq!((left.along, left.companions, left.undated.len()), (0, 9, 2));
        assert_eq!(left.folders, [("2024".to_string(), 1)].into());
    }

    #[test]
    fn only_a_film_with_a_pictures_name_may_be_a_live_photos() {
        let beside = Beside {
            files: ["a.heic", "a.mov", "a.xmp", "b.mp4", "c.mov", "c.heic"]
                .map(OsString::from)
                .into(),
            links: [OsString::from("c.mov")].into(),
            ..Beside::default()
        };
        let pictures = ["/p/a.heic", "/p/c.heic"].map(PathBuf::from);
        assert_eq!(films(&pictures, &beside), ["a.mov"]);
    }

    #[test]
    fn edits_named_after_a_whole_file_go_with_that_file_alone() {
        let sorted = |photos: &[Photo], files: &[&str], links: &[&str]| {
            let names = |of: &[&str]| of.iter().map(OsString::from).collect::<Vec<_>>();
            let beside = Beside {
                files: names(files),
                links: names(links).into_iter().collect(),
                ..Beside::default()
            };
            let sorted = plan(photos, By::Year, true, &beside);
            let names = moved(&sorted).into_iter().map(|m| m.0.to_string());
            names.collect::<Vec<_>>()
        };
        let moves = |name: &str| photo(name, at(2024, 1));
        // The raw file is no file of `a.nef.jpg`.
        let files = ["a.nef", "a.nef.jpg", "a.nef.jpg.xmp", "a.nef.xmp"];
        assert_eq!(
            sorted(&[moves("/p/a.nef.jpg")], &files, &[]),
            ["/p/a.nef.jpg", "/p/a.nef.jpg.xmp"]
        );
        let undated = [photo("/p/a.jpg", None), moves("/p/a.jpg.png")];
        let files = ["a.jpg", "a.jpg.png", "a.jpg.xmp"];
        assert_eq!(sorted(&undated, &files, &[]), ["/p/a.jpg.png"]);
        let picked = [moves("/p/a.jpg.png")];
        assert_eq!(sorted(&picked, &files, &[]), ["/p/a.jpg.png"]);
        assert_eq!(sorted(&picked, &files, &["a.jpg"]), ["/p/a.jpg.png"]);
        let both = [moves("/p/a.heic"), moves("/p/a.jpg")];
        let files = ["a.heic", "a.jpg", "a.jpg.xmp", "a.xmp"];
        assert_eq!(
            sorted(&both, &files, &[]),
            ["/p/a.heic", "/p/a.xmp", "/p/a.jpg", "/p/a.jpg.xmp"]
        );
        // Named after no file that is there.
        assert_eq!(
            sorted(&picked, &["a.jpg.png", "a.jpg.xmp"], &[]),
            ["/p/a.jpg.png", "/p/a.jpg.xmp"]
        );
    }

    #[test]
    fn a_name_says_the_date_only_of_a_photo_or_film_that_carries_none() {
        let dir = tempfile::tempdir().unwrap();
        let date = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            super::date(&path)
        };
        let day = |d: Option<Date>| d.map(|d| (stem(d), d.said));
        let film = crate::film::tests::sample(1_600_000_000, 3, Some("2020-09-13T14:26:40+0200"));
        let in_file = Some(("2020-09-13 14.26.40".to_string(), Said::InFile));
        assert_eq!(day(date("VID_20230501_120010.mp4", &film)), in_file);
        let ahead =
            crate::film::tests::sample(4_000_000_000 - 2_082_844_800 + 2_000_000_000, 3, None);
        let in_name = Some(("2023-05-01 12.00.10".to_string(), Said::InName));
        assert_eq!(
            day(date("VID_20230501_120010.mp4", &ahead)),
            in_name,
            "a film of the future"
        );
        assert_eq!(day(date("IMG_20230501_120010.jpg", b"")), in_name);
        let alone = Some(("2023-05-01".to_string(), Said::DayInName));
        assert_eq!(day(date("IMG-20230501-WA0001.jpg", b"")), alone);
        assert_eq!(
            day(date("2023-05-01 (2).jpg", b"")),
            alone,
            "as a rename names it"
        );
        assert_eq!(date("IMG_20230501_120010.dng", b""), None, "a raw file");
        assert_eq!(date("clip.mp4", b""), None);
    }

    #[test]
    fn a_time_in_a_films_name_goes_before_the_films_own_in_utc_but_a_day_alone_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let date = |name: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, crate::film::tests::sample(1_600_000_000, 3, None)).unwrap();
            super::date(&path).unwrap()
        };
        let in_file = Date {
            at: Taken::local(1_600_000_000).unwrap(),
            said: Said::InFile,
        };
        assert_eq!(date("clip.mp4"), in_file);
        assert_eq!(date("VID-20230501-WA0001.mp4"), in_file);
        let named = date("VID_20200913_142640.mp4");
        assert_eq!(
            (stem(named), named.said),
            ("2020-09-13 14.26.40".into(), Said::InName)
        );
    }

    #[test]
    fn only_a_film_that_says_it_is_short_is_a_live_photos() {
        let live = [None, Some(0), Some(1), Some(10), Some(11)].map(is_live);
        assert_eq!(live, [false, false, true, true, false]);
    }

    #[test]
    fn films_sort_by_themselves_unless_they_are_a_live_photos() {
        let by_name = |year, month| {
            at(year, month).map(|d| Date {
                said: Said::InName,
                ..d
            })
        };
        let photos = [
            photo("/p/a.MOV", at(2020, 1)),
            photo("/p/a.jpg", None),
            photo("/p/b.mov", at(2021, 1)),
            photo("/p/b.jpg", at(2024, 1)),
            photo("/p/c.mp4", by_name(2022, 1)),
            photo("/p/d.mov", at(2020, 1)),
        ];
        let beside = Beside {
            files: [
                "a.MOV",
                "a.jpg",
                "a.nef",
                "a.xmp",
                "a.MOV.xmp",
                "b.mov",
                "b.jpg",
                "c.mp4",
                "c.xmp",
                "d.mov",
                "d.jpg",
            ]
            .map(OsString::from)
            .into(),
            live: ["b.mov", "d.mov"].map(OsString::from).into(),
            ..Beside::default()
        };
        let sorted = plan(&photos, By::Year, true, &beside);
        assert_eq!(
            moved(&sorted),
            [
                ("/p/a.MOV", "2020", None),
                ("/p/a.MOV.xmp", "2020", Some("/p/a.MOV")),
                ("/p/b.jpg", "2024", None),
                ("/p/b.mov", "2024", Some("/p/b.jpg")),
                ("/p/c.mp4", "2022", None),
                ("/p/c.xmp", "2022", Some("/p/c.mp4")),
            ],
            "a.jpg stays with its raw file and edits"
        );
        assert_eq!(
            sorted.by_name,
            [("2022".to_string(), vec!["c.mp4".to_string()])].into()
        );
        assert_eq!(sorted.undated, ["a.jpg"]);
        assert_eq!(sorted.companions, 1, "d.mov without d.jpg");
        let photos = [photo("/p/e.mov", at(2020, 1)), photo("/p/e.nef", None)];
        let beside = Beside {
            files: ["e.mov", "e.nef", "e.nef.xmp"].map(OsString::from).into(),
            ..Beside::default()
        };
        let sorted = plan(&photos, By::Year, true, &beside);
        assert_eq!(moved(&sorted), [("/p/e.mov", "2020", None)]);
        assert_eq!(
            sorted.undated,
            ["e.nef"],
            "a long film does not lead a raw file"
        );
    }

    #[test]
    fn a_picked_picture_leaves_the_files_it_shares_with_one_that_is_not_picked() {
        let files = ["a.jpg", "a.nef", "a.nef.xmp", "a.tif", "a.tif.xmp", "a.xmp"];
        let sorted = |unpicked: &[&str]| {
            let beside = Beside {
                files: files.map(OsString::from).into(),
                unpicked: unpicked.iter().map(OsString::from).collect(),
                ..Beside::default()
            };
            plan(&[photo("/p/a.tif", at(2024, 1))], By::Year, true, &beside)
        };
        let names = |plan: &Plan| {
            let names = moved(plan).into_iter().map(|m| m.0[3..].to_string());
            names.collect::<Vec<_>>()
        };
        let export = sorted(&["a.jpg", "a.nef", "a.nef.xmp", "a.tif.xmp", "a.xmp"]);
        assert_eq!(names(&export), ["a.tif", "a.tif.xmp"]);
        assert_eq!(export.companions, 4, "the photo and its files stay");
        let with_raw = sorted(&["a.jpg", "a.nef.xmp", "a.tif.xmp", "a.xmp"]);
        let raw_too = ["a.tif", "a.nef", "a.nef.xmp", "a.tif.xmp"];
        assert_eq!(names(&with_raw), raw_too, "the raw file is picked");
        assert_eq!(with_raw.companions, 2);
        let edits = sorted(&["a.jpg", "a.nef", "a.tif.xmp", "a.xmp"]);
        assert_eq!(
            names(&edits),
            names(&export),
            "edits stay with their raw file"
        );
        assert_eq!(names(&sorted(&[])).len(), 5, "a.jpg moves too");
    }

    #[test]
    fn the_files_of_a_name_are_the_camera_photos_and_not_its_exports() {
        let sorted = |files: &[&str], photos: &[&str], unpicked: &[&str]| {
            let names = |of: &[&str]| of.iter().map(OsString::from).collect::<Vec<_>>();
            let beside = Beside {
                files: names(files),
                live: [OsString::from("a.mov")].into(),
                unpicked: names(unpicked).into_iter().collect(),
                ..Beside::default()
            };
            let photos: Vec<_> = (photos.iter())
                .map(|name| photo(&format!("/p/{name}"), at(2024, 1)))
                .collect();
            let moves = plan(&photos, By::Year, true, &beside).moves.into_iter();
            let names = moves.map(|m| m.path.file_name().unwrap().to_string_lossy().into_owned());
            names.collect::<Vec<_>>()
        };
        let heic = ["a.aae", "a.heic", "a.mov", "a.png"];
        let rest = ["a.aae", "a.mov", "a.png"];
        assert_eq!(
            sorted(&heic, &["a.heic"], &rest),
            ["a.heic", "a.aae", "a.mov"],
            "the export stays"
        );
        assert_eq!(
            sorted(&heic, &["a.png"], &["a.aae", "a.heic", "a.mov"]),
            ["a.png"],
            "the photo stays with its files"
        );
        for export in ["a.avif", "a.gif", "a.jpg", "a.webp"] {
            assert_eq!(
                sorted(&["a.aae", export, "a.heic"], &[export, "a.heic"], &[]),
                [export, "a.heic", "a.aae"]
            );
        }
        assert_eq!(
            sorted(
                &["a.jpg", "a.jpeg", "a.xmp"],
                &["a.jpg"],
                &["a.jpeg", "a.xmp"]
            ),
            ["a.jpg"],
            "either may be the photo"
        );
    }

    #[test]
    fn a_raw_file_of_two_photos_goes_once_with_the_first_that_moves() {
        let beside = Beside {
            files: ["a.heic", "a.jpg", "a.nef"].map(OsString::from).into(),
            ..Beside::default()
        };
        let raw = |heic, jpg| {
            let photos = [photo("/p/a.heic", heic), photo("/p/a.jpg", jpg)];
            let sorted = plan(&photos, By::Year, true, &beside);
            let raw: Vec<_> = (moved(&sorted).iter())
                .filter(|m| m.0 == "/p/a.nef")
                .map(|m| (m.1.to_string(), m.2.unwrap().to_string()))
                .collect();
            raw
        };
        let with = |folder: &str, photo: &str| vec![(folder.to_string(), photo.to_string())];
        assert_eq!(raw(at(2023, 1), at(2024, 1)), with("2023", "/p/a.heic"));
        assert_eq!(raw(None, at(2024, 1)), with("2024", "/p/a.jpg"));
        assert_eq!(raw(None, None), []);
    }

    fn moved(plan: &Plan) -> Vec<(&str, &str, Option<&str>)> {
        (plan.moves.iter())
            .map(|m| {
                let with = m.with.as_deref().and_then(Path::to_str);
                (m.path.to_str().unwrap(), m.folder.as_str(), with)
            })
            .collect()
    }

    #[test]
    fn a_png_a_jpeg_xl_a_heic_and_a_tiff_say_their_date_too_and_a_raw_file_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let taken = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            super::taken(&path)
        };
        let tiff = [
            &b"MM\0*\0\0\0\x08\0\x01\x87\x69\0\x04\0\0\0\x01\0\0\0\x1a\0\0\0\0"[..],
            b"\0\x01\x90\x03\0\x02\0\0\0\x14\0\0\0\x2c\0\0\0\0",
            b"2024:07:15 20:05:00\0",
        ]
        .concat();
        let want = moment(2024, 7);
        let px = [90u8; 12];
        use crate::stillfile::{Jxl, Pixels, PngLevel, Still, encode};
        for how in [Still::Jpg(90), Still::Png(PngLevel::Fast)] {
            let file = encode(Pixels::Rgb(&px), 2, 2, &how).unwrap();
            assert_eq!(taken("a", &file), None);
            let file = crate::exif::with_exif(&file, &how, &tiff).unwrap();
            assert_eq!(taken("a", &file), want, "{how:?}");
            assert_eq!(taken("a.heic", &file), want, "{how:?} by a wrong name");
        }
        let jxl = Still::Jxl(Jxl {
            lossless: false,
            quality: 90,
            effort: 7,
        });
        let file = crate::exif::with_exif(&[0xff, 0x0a, 0, 0], &jxl, &tiff).unwrap();
        assert_eq!(taken("a.jxl", &file), want);
        // Both past the first bytes read of a file.
        let far = crate::imagesize::HEAD_BYTES + 1;
        let item = [&[0; 4][..], &tiff].concat();
        let heic = crate::heif::tests::heic(&item, b"", far);
        assert_eq!(taken("a.HEIC", &heic), want);
        assert_eq!(taken("a.hif", &heic), want);
        let photo = crate::tifftext::tests::photo(false, far, vec![]);
        assert_eq!(taken("a.tif", &photo).map(|t| t.year), Some(2018));
        assert_eq!(taken("a.nef", &photo), None);
        assert_eq!(taken("a.dng", &photo), None);
        assert_eq!(taken("a.tif", &photo[..far]), None, "cut short");
    }

    #[test]
    fn a_read_that_fails_ends_the_reads_and_a_stop_drops_them() {
        let paths = || vec![PathBuf::from("/a"), "/b".into(), "/c".into()];
        let stop = Arc::new(AtomicBool::new(false));
        let asked = std::cell::Cell::new(0);
        let read = |p: &Path| {
            asked.set(asked.get() + 1);
            match p == Path::new("/b") {
                true => Err(std::io::ErrorKind::TimedOut.into()),
                false => Ok(None),
            }
        };
        assert!(matches!(read_all(paths(), &stop, read), Some(Err(_))));
        assert_eq!(asked.get(), 2);
        stop.store(true, Ordering::Relaxed);
        assert!(read_all(paths(), &stop, |_| Ok(None)).is_none());
    }
}
