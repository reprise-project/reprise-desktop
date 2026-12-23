//! Photos and films by the date their camera wrote in them, else the one in their name, and any file
//! by the date it was changed: the read of each one's date ([`read_all`]), the plan of a move into a
//! folder per year or month ([`plan`]) and the name a rename by date gives ([`stem`]). A photo's date
//! is the camera's own clock, so a folder or name does not depend on where the computer stands, but
//! for a film or name that gives it in UTC.
//!
//! A sort and a rename take a photo's raw files, edits (`.xmp`, `.aae`, `.pp3`, `.dop`) and the
//! short film of a Live Photo along: the files beside it with its name up to the extension (`a.nef`,
//! `a.xmp`, `a.mov` for `a.jpg`) or its whole name (`a.jpg.xmp`), and the edits of such a raw file
//! (`a.nef.xmp`). A Pixel gives a photo and its raw file a name of their own each ([`raw_stem`]).
//! Each goes with one photo, of several with its name the one the camera made ([`rank`]), else the first
//! of the list that moves. But edits named after a whole file of the folder are that file's alone and
//! stay when it stays, and a film that is not known to run at most [`LIVE_MOST`] seconds is one of
//! its own. While another picture of the name stays, not picked, the files that nobody picked stay
//! with it, unless the picked one is the camera's. A raw file no photo has the name of leads its
//! files in a rename and a sort by the date of change; by the date taken none is sorted by itself.
//!
//! In a rename and a sort by the date of change a file also goes with the one it is named after
//! ([`kin`]): `bill.pdf.sig` with `bill.pdf`, and `film.srt` or `film.en.srt` with `film.mkv` when no other
//! file has that name.

use crate::orient::{self, Taken};
use std::borrow::Cow;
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

/// Where a date comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Said {
    InFile,
    InName,
    /// The name gives a day alone.
    DayInName,
    /// The file system: when the file was last written to.
    Changed,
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

/// What a Pixel puts behind the name of a photo that it keeps the raw file of too, and behind that
/// file's.
const PIXEL: [&str; 2] = [".RAW-01.COVER", ".RAW-02.ORIGINAL"];

/// The `stem` of a file by a Pixel with the ending `from` of [`PIXEL`], `PXL_`, a day and a time to
/// the millisecond before it, with `to` in its place.
fn pixel(stem: &str, from: &str, to: &str) -> Option<String> {
    let shot = stem.strip_suffix(from)?;
    let digits = |s: &str, n| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    let (day, time) = shot.strip_prefix("PXL_")?.split_once('_')?;
    (digits(day, 8) && digits(time, 9)).then(|| [shot, to].concat())
}

/// The stem the raw file of the photo named `stem` up to the extension has, where it is another one:
/// `PXL_20250101_120000000.RAW-02.ORIGINAL` for `PXL_20250101_120000000.RAW-01.COVER`.
pub(crate) fn raw_stem(stem: &str) -> Option<String> {
    pixel(stem, PIXEL[0], PIXEL[1])
}

/// The stem of the photo a file named `stem` up to the extension is of ([`raw_stem`]).
pub(crate) fn photo_stem(stem: &str) -> Cow<'_, str> {
    pixel(stem, PIXEL[1], PIXEL[0]).map_or(Cow::Borrowed(stem), Cow::Owned)
}

/// What the file `name` of a photo has behind the photo's `stem`, or behind its own ([`raw_stem`]).
pub(crate) fn behind<'a>(name: &'a str, stem: &str) -> Option<&'a str> {
    let raw = || name.strip_prefix(raw_stem(stem)?.as_str());
    name.strip_prefix(stem).or_else(raw)
}

/// The name a file of a photo shares with the rest of them, `a` for `a.jpg`, `a.nef` and
/// `a.jpg.xmp`, and what it is of them. None for a file no photo has to do with.
pub(crate) fn part(name: &str) -> Option<(Cow<'_, str>, Part)> {
    let path = Path::new(name);
    let stem = |p: &'_ Path| p.file_stem()?.to_str().map(str::len);
    let own = &name[..stem(path)?];
    let whole = Path::new(own);
    if is_edits(path) && (is_raw(whole) || has_ext(whole, &PICTURE)) {
        return Some((photo_stem(&own[..stem(whole)?]), Part::Along));
    }
    if is_film(path) {
        return Some((own.into(), Part::Film));
    }
    match goes_along(path) {
        true => Some((photo_stem(own), Part::Along)),
        false => has_ext(path, &PICTURE).then_some((own.into(), Part::Photo)),
    }
}

/// Files that say something of another one of their name, as lyrics do.
const SIDE: [&str; 4] = ["cue", "lrc", "nfo", "thm"];

/// Subtitles, which are the same to a film and may name their language.
const SUBTITLE: [&str; 9] = [
    "ass", "idx", "sbv", "smi", "srt", "ssa", "sub", "sup", "vtt",
];

/// Whether `name` is of use with another file of its name only.
pub(crate) fn is_side(name: &Path) -> bool {
    has_ext(name, &SIDE) || has_ext(name, &SUBTITLE) || is_edits(name)
}

/// What a subtitle's name says of it beside its language.
const TRACK: [&str; 6] = ["cc", "default", "forced", "foreign", "hi", "sdh"];

/// The names the film of a subtitle may have up to the extension when the subtitle's own goes on
/// with its language: `film` for `film.pt-BR.srt`, and `film.en` and `film` for
/// `film.en.forced.srt`.
fn film_names(name: &Path) -> impl Iterator<Item = &OsStr> {
    fn is_tag(s: &str) -> bool {
        let (language, region) = s.split_once('-').unwrap_or((s, "xx"));
        let language =
            matches!(language.len(), 2 | 3) && language.bytes().all(|b| b.is_ascii_alphabetic());
        let mut region = region.splitn(2, '-');
        let region = region
            .all(|r| (2..=4).contains(&r.len()) && r.bytes().all(|b| b.is_ascii_alphanumeric()));
        language && region || TRACK.iter().any(|t| t.eq_ignore_ascii_case(s))
    }
    fn shorter<'a>(stem: &&'a str) -> Option<&'a str> {
        let (film, last) = stem.rsplit_once('.')?;
        (is_tag(last) && !film.is_empty()).then_some(film)
    }
    let stem = has_ext(name, &SUBTITLE).then(|| name.file_stem()?.to_str());
    std::iter::successors(stem.flatten(), shorter)
        .skip(1)
        .take(3)
        .map(OsStr::new)
}

/// What browsers put after the name of a file until all of it is there.
const LOADING: [&str; 4] = ["part", "partial", "crdownload", "download"];

/// The names of `beside` that are a download's which is not finished, each with its file's: that
/// one's own, and the one it is to get, which some browsers hold with an empty file.
pub fn downloads(beside: &Beside) -> HashMap<&OsStr, &OsStr> {
    (beside.files.iter().map(OsString::as_os_str))
        .filter(|f| has_ext(Path::new(f), &LOADING))
        .flat_map(|f| [Some(f), Path::new(f).file_stem()].map(|name| Some((name?, f))))
        .flatten()
        .collect()
}

fn has_ext(name: &Path, any: &[&str]) -> bool {
    name.extension()
        .is_some_and(|e| any.iter().any(|a| e.eq_ignore_ascii_case(a)))
}

/// Whether `name` is a raw file's. The shared MIME types miss some cameras.
pub fn is_raw(name: &Path) -> bool {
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

/// Whether `name` is a file of the edits of a photo, which a raw converter or a phone leaves beside
/// it.
pub(crate) fn is_edits(name: &Path) -> bool {
    has_ext(name, &["aae", "dop", "pp3", "xmp"])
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

/// Which files of a folder go with which other one by the names alone ([`kin`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sides {
    /// By the file they are named after, the files that go with it.
    pub of: HashMap<OsString, Vec<OsString>>,
    /// Those that may belong to several files, so they stay.
    pub unsure: HashSet<OsString>,
}

/// What else the photos' folder holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Beside {
    /// The names in it that are no folder's.
    pub files: Vec<OsString>,
    /// Those of `files` that are links, no plain files or not all there yet ([`downloads`]), which
    /// go along with no photo.
    pub links: HashSet<OsString>,
    /// Those of `files` that are the film of a Live Photo ([`films`]).
    pub live: HashSet<OsString>,
    /// Those of `files` that are neither pictures nor films, nor links or hidden: they have only a
    /// date of change and take none of a photo's files along.
    pub others: HashSet<OsString>,
    /// Which files go with another in a sort by the date of change ([`leaders`]).
    pub sides: Sides,
    /// Files to sort that belong to a photo which is not sorted, so they stay ([`leaders`]).
    pub strays: usize,
    /// Downloads to sort that are not finished, so they stay ([`leaders`]).
    pub loading: usize,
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
    /// The photo, raw file or other file it goes along with, which moves before it, with nothing but
    /// files of the same one between; None for a file that leads.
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
    /// The files that go along with a photo or another file.
    pub along: usize,
    /// Files named after a photo that moves, which stay, and files that stay as theirs does.
    pub companions: usize,
    /// Downloads that are not finished, which stay.
    pub loading: usize,
    /// The names of the photos without a date that can be read, which stay.
    pub undated: Vec<String>,
    /// Photos whose folder has the name they would move to, which stay.
    pub placed: usize,
}

/// The sort of `photos`, taking the files that belong to them `along` or leaving them.
pub fn plan(photos: &[Photo], by: By, along: bool, beside: &Beside) -> Plan {
    let mut out = Plan {
        loading: beside.loading,
        ..Plan::default()
    };
    let picked = |name: &OsStr| !beside.unpicked.contains(name);
    // The sides that move or are counted.
    let mut told: HashSet<&OsStr> = HashSet::new();
    let by_change = |p: &Photo| p.taken.is_some_and(|t| t.said == Said::Changed);
    let name = |p: &Photo| {
        let name = p.path.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    };
    let live = |p: &Photo| (p.path.file_name()).is_some_and(|name| beside.live.contains(name));
    let (films, photos): (Vec<_>, Vec<_>) = photos.iter().partition(|p| live(p));
    let (raw, photos): (Vec<_>, Vec<_>) =
        (photos.into_iter()).partition(|p| is_raw(&p.path) && !by_change(p));
    let named: HashSet<Cow<OsStr>> = (photos.iter().filter(|p| !leaves(&p.path)))
        .flat_map(|p| names(&p.path))
        .collect();
    out.undated = (raw.iter())
        .filter(|p| p.path.file_stem().is_none_or(|s| !named.contains(s)))
        .map(|p| name(p))
        .collect();
    let led: HashSet<&OsStr> = raw.iter().filter_map(|p| p.path.file_stem()).collect();
    let films = (films.iter().filter_map(|p| p.path.file_stem()))
        .filter(|s| !named.contains(*s) && !led.contains(s));
    out.companions = beside.strays + films.count();
    let mut moves = Vec::new();
    for p in &photos {
        let Some(folder) = p.taken.map(|t| by.folder(t.at)) else {
            out.undated.push(name(p));
            continue;
        };
        let held_by = p.path.parent().and_then(Path::file_name);
        if held_by == Some(folder.as_ref()) {
            let unit = p.path.file_name().into_iter().collect();
            let sides = with_sides(unit, &beside.sides)
                .into_iter()
                .map(|(side, _)| side);
            let sides: Vec<_> = sides.filter(|side| picked(side)).collect();
            out.placed += 1 + sides.len();
            told.extend(sides);
            continue;
        }
        if beside.in_way.contains(&folder) {
            *out.blocked.entry(folder).or_default() += 1;
            continue;
        }
        *out.folders.entry(folder.clone()).or_default() += 1;
        if (p.taken).is_some_and(|t| matches!(t.said, Said::InName | Said::DayInName)) {
            let names = out.by_name.entry(folder.clone()).or_default();
            names.push(name(p));
        }
        moves.push((&p.path, folder));
    }
    let sides = || {
        beside
            .sides
            .of
            .values()
            .flatten()
            .chain(&beside.sides.unsure)
    };
    let own: HashSet<&OsStr> = (photos.iter().filter_map(|p| p.path.file_name()))
        .chain(sides().map(OsString::as_os_str))
        .collect();
    let leads = |p: &Path| p.file_name().is_some_and(|n| !beside.others.contains(n));
    let leading = (moves.iter().map(|(p, _)| p.as_path()).enumerate()).filter(|(_, p)| leads(p));
    let mut leading: Vec<(usize, &Path)> = leading.collect();
    leading.sort_by_key(|(_, p)| rank(p));
    let named_after: Vec<&Path> = leading.iter().map(|(_, p)| *p).collect();
    out.companions += left(&named_after, &own, beside).len();
    let mut belong = belonging(leading.into_iter(), &own, &picked, beside);
    // The sides that go along, and those that stay as nothing is to.
    let (mut go, mut stay) = (0, 0);
    for (i, (photo, folder)) in moves.into_iter().enumerate() {
        let files = belong.remove(&i).unwrap_or_default();
        let of = |path: PathBuf, with| Move {
            path,
            folder: folder.clone(),
            with,
        };
        out.moves.push(of(photo.clone(), None));
        let mut unit: Vec<&OsStr> = photo.file_name().into_iter().collect();
        for (name, raw) in files {
            if !along || !beside.goes_along(name) {
                continue;
            }
            out.along += 1;
            unit.push(name);
            *out.folders.entry(folder.clone()).or_default() += 1;
            let with = raw.map_or_else(|| photo.clone(), |raw| photo.with_file_name(raw));
            (out.moves).push(of(photo.with_file_name(name), Some(with)));
        }
        let sides = with_sides(unit, &beside.sides);
        told.extend(sides.iter().map(|(side, _)| *side));
        if !along {
            stay += sides.len();
            continue;
        }
        go += sides.len();
        *out.folders.entry(folder.clone()).or_default() += sides.len();
        let with = |name| Some(photo.with_file_name(name));
        (out.moves).extend(
            (sides.into_iter()).map(|(side, of_)| of(photo.with_file_name(side), with(of_))),
        );
    }
    let left = sides().map(OsString::as_os_str);
    let left = left.filter(|side| picked(side) && !told.contains(side));
    out.companions = out.companions - out.along + stay + left.count();
    out.along += go;
    out
}

/// The files that go along with those of `unit` by `sides`, each with the one it is named after,
/// which comes before it.
pub(crate) fn with_sides<'a>(
    mut unit: Vec<&'a OsStr>,
    sides: &'a Sides,
) -> Vec<(&'a OsStr, &'a OsStr)> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(&file) = unit.get(at) {
        for side in sides.of.get(file).into_iter().flatten() {
            out.push((side.as_os_str(), file));
            unit.push(side);
        }
        at += 1;
    }
    out
}

/// The files of `beside` that go along with each of `photos`, by its place among them, when those
/// `picked` move. A raw file among `photos` leads its edits when no other of them has its name but
/// exports that nobody picked, else it goes along too.
fn along<'a>(
    photos: &[&'a Path],
    picked: &dyn Fn(&OsStr) -> bool,
    beside: &'a Beside,
) -> BTreeMap<usize, Vec<&'a OsStr>> {
    let stays = |p: &Path| is_export(p) && !p.file_name().is_some_and(picked);
    let named: HashSet<Cow<OsStr>> = (photos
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

/// Which files of a folder belong together.
pub(crate) struct Kin<'a> {
    /// The raw files, edits and Live Photo's film of each photo that has any.
    pub along: HashMap<&'a OsStr, Vec<&'a OsStr>>,
    /// The photo each of those goes along with.
    pub photo_of: HashMap<&'a OsStr, &'a OsStr>,
    pub sides: Sides,
}

/// The files of `beside` that belong together when those `picked` move or get another name.
/// `pictures` are all of the folder, those that shall have the files of their name first; the rest
/// go with the file they are named after: `bill.pdf.sig` with `bill.pdf`, and one that is of use with
/// another only ([`is_side`]) with the one file that has its name up to the extension, or up to its
/// language when that is a film's ([`film_names`]). `downloads` ([`downloads`]) go with none.
pub(crate) fn kin<'a>(
    pictures: &[&'a Path],
    picked: &dyn Fn(&OsStr) -> bool,
    beside: &'a Beside,
    downloads: &HashMap<&OsStr, &OsStr>,
) -> Kin<'a> {
    let there: HashSet<&OsStr> = beside.files.iter().map(OsString::as_os_str).collect();
    let whole = |name: &OsStr| {
        let of = Path::new(name).file_stem()?;
        there
            .get(of)
            .copied()
            .filter(|of| Path::new(of).extension().is_some())
    };
    let named = |p: &&Path| p.file_name().is_some_and(|name| whole(name).is_none());
    let photos: Vec<&Path> = pictures.iter().copied().filter(named).collect();
    let along: HashMap<&OsStr, Vec<&OsStr>> = (along(&photos, picked, beside).into_iter())
        .filter_map(|(i, names)| Some((photos[i].file_name()?, names)))
        .collect();
    let photo_of: HashMap<&OsStr, &OsStr> = (along.iter())
        .flat_map(|(photo, names)| names.iter().map(|name| (*name, *photo)))
        .collect();
    // The one file of a name up to the extension, None for several. A photo's files are one with it.
    let mut one: HashMap<&OsStr, Option<&OsStr>> = HashMap::new();
    for &name in &there {
        let path = Path::new(name);
        if is_side(path) || has_ext(path, &LOADING) {
            continue;
        }
        let of = *photo_of.get(name).unwrap_or(&name);
        if let Some(stem) = path.file_stem() {
            let had = one.entry(stem).or_insert(Some(of));
            *had = had.filter(|had| *had == of);
        }
    }
    let films: HashSet<&OsStr> = (photos.iter().filter(|p| leaves(p)))
        .filter_map(|p| p.file_stem())
        .collect();
    let mut sides = Sides::default();
    let mut names: Vec<&OsStr> = (beside.others.iter().map(OsString::as_os_str))
        .chain(pictures.iter().filter_map(|p| p.file_name()))
        .filter(|name| !downloads.contains_key(name) && !photo_of.contains_key(name))
        .collect();
    names.sort_unstable();
    for name in names {
        let path = Path::new(name);
        let by_stem = || {
            let own = path.file_stem().filter(|_| is_side(path))?;
            let mut films_of = [own].into_iter().chain(film_names(path));
            let of = films_of.find(|of| films.contains(of)).unwrap_or(own);
            one.get(of).copied()
        };
        match whole(name).map(Some).or_else(by_stem) {
            Some(Some(of)) => (sides.of.entry(of.into()).or_default()).push(name.into()),
            Some(None) => drop(sides.unsure.insert(name.to_owned())),
            None => {}
        }
    }
    Kin {
        along,
        photo_of,
        sides,
    }
}

/// The names up to the extension of the files `name` may go with when it is of use with another only
/// ([`is_side`]), none for any other.
pub(crate) fn sides_of(name: &str) -> impl Iterator<Item = &str> {
    let path = Path::new(name);
    let own = path.file_stem().filter(|_| is_side(path));
    (own.into_iter().chain(film_names(path))).filter_map(OsStr::to_str)
}

/// Of `files`, those a sort by the date of change moves for themselves; the rest go with one of the
/// folder's `pictures` or another file ([`kin`]). This sets who stays there too.
pub fn leaders(files: Vec<PathBuf>, pictures: &[PathBuf], beside: &mut Beside) -> Vec<PathBuf> {
    let downloads = downloads(beside);
    let (loading, files): (Vec<_>, Vec<_>) = (files.into_iter())
        .partition(|p| (p.file_name()).is_some_and(|name| downloads.contains_key(name)));
    let loading: HashSet<&&OsStr> = (loading.iter())
        .filter_map(|p| downloads.get(p.file_name()?))
        .collect();
    let sorted: HashSet<&OsStr> = files.iter().filter_map(|p| p.file_name()).collect();
    let is_sorted = |name: &OsStr| sorted.contains(name);
    let mut photos: Vec<&Path> = pictures.iter().map(PathBuf::as_path).collect();
    photos.sort_by_key(|p| (!p.file_name().is_some_and(is_sorted), rank(p)));
    let kin = kin(&photos, &is_sorted, beside, &downloads);
    let photo_of = |p: &PathBuf| kin.photo_of.get(p.file_name()?);
    let strays = files
        .iter()
        .filter_map(photo_of)
        .filter(|photo| !is_sorted(photo))
        .count();
    let beside_one: HashSet<&OsStr> = (kin.sides.of.values().flatten())
        .chain(&kin.sides.unsure)
        .map(OsString::as_os_str)
        .collect();
    let leads = (files.iter())
        .filter(|p| photo_of(p).is_none())
        .filter(|p| p.file_name().is_none_or(|name| !beside_one.contains(name)))
        .cloned()
        .collect();
    let (sides, loading) = (kin.sides, loading.len());
    beside.sides = sides;
    (beside.strays, beside.loading) = (strays, loading);
    leads
}

/// Whether `photo` is a film, which leaves a picture or raw file of its name the files that have
/// only that name.
fn leaves(photo: &Path) -> bool {
    !is_raw(photo) && !has_ext(photo, &PICTURE)
}

/// The names files that belong to `photo` have before their own extension.
fn names(photo: &Path) -> impl Iterator<Item = Cow<'_, OsStr>> {
    let stem = || photo.file_stem()?.to_str();
    let is_cover = photo.extension().is_some_and(|e| e == "jpg");
    let raw = is_cover.then(|| raw_stem(stem()?)).flatten();
    ([photo.file_stem(), photo.file_name()].into_iter().flatten())
        .map(Cow::Borrowed)
        .chain(raw.map(|raw| Cow::Owned(raw.into())))
}

/// The files of the folder that are named after one of the `renamed` photos and keep their names,
/// being none of `items`.
pub(crate) fn left<'a>(
    renamed: &[&'a Path],
    items: &HashSet<&'a OsStr>,
    beside: &'a Beside,
) -> Vec<&'a OsStr> {
    let renamed = renamed.iter().copied().enumerate();
    (belonging(renamed, items, &|_| true, beside).into_values())
        .flatten()
        .map(|(name, _)| name)
        .collect()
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
    let mut first: HashMap<Cow<OsStr>, usize> = HashMap::new();
    let mut films: HashMap<&OsStr, usize> = HashMap::new();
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
        for name in names(photo).filter(|n| Some(&**n) != left) {
            first.entry(name).or_insert(i);
        }
        whole.extend(photo.file_name().map(|name| (name, i)));
        if let Some(stem) = photo.file_stem().filter(|_| leaves(photo)) {
            films.entry(stem).or_insert(i);
        }
    }
    let there: HashSet<&OsStr> = beside.files.iter().map(OsString::as_os_str).collect();
    let photo_of = |file: &OsStr| {
        let path = Path::new(file);
        let of_film = || film_names(path).find_map(|film| films.get(film));
        first.get(path.file_stem()?).or_else(of_film).copied()
    };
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

/// When the file `path` was last changed, by the computer's clock. None where the Date Modified
/// column is blank.
pub fn changed(path: &Path) -> Option<Date> {
    let at = std::fs::symlink_metadata(path).ok()?.modified().ok()?;
    let secs = Some(crate::listing::unix_secs(at)).filter(|s| *s != 0)?;
    Some(Date {
        at: Taken::local(secs)?,
        said: Said::Changed,
    })
}

/// The date of each of `paths`, each read by `read` ([`date`] or [`changed`]), which holds it to a
/// deadline. The first that misses it fails them all, as the drive no longer answers. None once
/// `stop` is set.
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
                "a.NEF.pp3",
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
                ("/p/a.NEF.pp3", "2024", Some("/p/a.NEF")),
                ("/p/a.NEF.xmp", "2024", Some("/p/a.NEF")),
                ("/p/a.XMP", "2024", with),
                ("/p/a.jpg.xmp", "2024", with),
            ]
        );
        assert_eq!(sorted.folders, [("2024".to_string(), 8)].into());
        assert_eq!(
            (sorted.along, sorted.companions),
            (7, 3),
            "a link and a long film stay"
        );
        assert_eq!(sorted.undated, ["alone.nef", "b.jpg"]);
        let left = plan(&photos, By::Year, false, &beside);
        assert_eq!(moved(&left), [("/p/a.jpg", "2024", None)]);
        assert_eq!(
            (left.along, left.companions, left.undated.len()),
            (0, 10, 2)
        );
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

    /// `sorted` of a folder of `pictures` and `others` by the date of change, all of one year.
    fn by_change(sorted: &[&str], pictures: &[&str], others: &[&str]) -> Plan {
        let at = |n: &&str| Path::new("/p").join(n);
        let pictures: Vec<PathBuf> = pictures.iter().map(at).collect();
        let others = others.iter().map(OsString::from);
        let mut beside = Beside {
            files: (pictures.iter().map(|p| p.file_name().unwrap().to_owned()))
                .chain(others.clone())
                .collect(),
            others: others.filter(|n| !is_film(Path::new(n))).collect(),
            ..Beside::default()
        };
        beside.live = (films(&pictures, &beside).into_iter())
            .map(Into::into)
            .collect();
        let sorted: Vec<_> = sorted.iter().map(at).collect();
        let leads = leaders(sorted.clone(), &pictures, &mut beside);
        let unpicked = beside
            .files
            .iter()
            .filter(|f| !sorted.contains(&Path::new("/p").join(f)));
        beside.unpicked = unpicked.cloned().collect();
        let changed = moment(2024, 7).map(|at| Date {
            at,
            said: Said::Changed,
        });
        let photos: Vec<_> = (leads.into_iter())
            .map(|path| Photo {
                path,
                taken: changed,
            })
            .collect();
        plan(&photos, By::Year, true, &beside)
    }

    #[test]
    fn by_the_date_of_change_any_file_sorts_and_a_photos_files_still_go_with_it() {
        let pictures = ["a.jpg", "a.nef", "b.nef"];
        let others = [
            "a.jpg.xmp",
            "a.mov",
            "a.nef.xmp",
            "a.pdf",
            "b.xmp",
            "bill.pdf",
            "bill.xmp",
            "c.xmp",
        ];
        let all: Vec<&str> = pictures.iter().chain(&others).copied().collect();
        let sorted = by_change(&all, &pictures, &others);
        assert_eq!(
            moved(&sorted),
            [
                ("/p/a.jpg", "2024", None),
                ("/p/a.jpg.xmp", "2024", Some("/p/a.jpg")),
                ("/p/a.mov", "2024", Some("/p/a.jpg")),
                ("/p/a.nef", "2024", Some("/p/a.jpg")),
                ("/p/a.nef.xmp", "2024", Some("/p/a.nef")),
                ("/p/b.nef", "2024", None),
                ("/p/b.xmp", "2024", Some("/p/b.nef")),
                ("/p/a.pdf", "2024", None),
                ("/p/bill.pdf", "2024", None),
                ("/p/bill.xmp", "2024", Some("/p/bill.pdf")),
                ("/p/c.xmp", "2024", None),
            ],
        );
        assert_eq!((sorted.along, sorted.companions), (6, 0));
        assert_eq!(sorted.folders, [("2024".to_string(), 11)].into());
        assert!(sorted.by_name.is_empty() && sorted.undated.is_empty());
    }

    #[test]
    fn by_the_date_of_change_a_picked_file_takes_its_own_files_and_none_leaves_its_photo() {
        let pictures = ["a.jpg", "a.nef", "a.png"];
        let others = ["a.mov", "bill.pdf", "bill.pdf.xmp", "bill.xmp"];
        let bill = by_change(&["bill.pdf"], &pictures, &others);
        let with = Some("/p/bill.pdf");
        let bills = [
            ("/p/bill.pdf", "2024", None),
            ("/p/bill.pdf.xmp", "2024", with),
            ("/p/bill.xmp", "2024", with),
        ];
        assert_eq!(moved(&bill), bills);
        assert_eq!((bill.along, bill.companions), (2, 0));
        let raw = by_change(&["a.nef", "a.mov", "bill.pdf"], &pictures, &others);
        assert_eq!(moved(&raw), bills);
        assert_eq!(raw.companions, 2, "their photo is not picked");
        let edits = by_change(&["bill.xmp", "a.png"], &pictures, &others);
        assert_eq!(moved(&edits), [("/p/a.png", "2024", None)]);
        assert_eq!(edits.companions, 4, "bill.xmp stays, as bill.pdf does");
        let second = by_change(&["a.nef", "a.png"], &pictures, &others);
        assert_eq!(
            moved(&second),
            [
                ("/p/a.png", "2024", None),
                ("/p/a.nef", "2024", Some("/p/a.png")),
            ]
        );
        assert_eq!(second.companions, 2);
        let alone = by_change(&["a.nef"], &["a.nef", "a.png"], &["a.mov", "a.xmp"]);
        let with = Some("/p/a.nef");
        assert_eq!(
            moved(&alone),
            [
                ("/p/a.nef", "2024", None),
                ("/p/a.mov", "2024", with),
                ("/p/a.xmp", "2024", with),
            ],
            "the png is an export"
        );
    }

    #[test]
    fn by_the_date_of_change_a_file_goes_with_the_one_it_is_named_after_where_that_is_certain() {
        let sort = |files: &[&str]| by_change(files, &[], files);
        let names = |plan: &Plan| {
            let with = moved(plan)
                .into_iter()
                .map(|(p, _, with)| (p[3..].to_string(), with));
            with.filter_map(|(p, with)| Some(format!("{p} with {}", &with?[3..])))
                .collect::<Vec<_>>()
        };
        let raw = by_change(
            &[
                "a.jpg",
                "a.nef",
                "a.nef.pp3",
                "a.nef.pp3.bak",
                "b.nef",
                "b.nef.pp3",
            ],
            &["a.jpg", "a.nef", "b.nef"],
            &["a.nef.pp3", "a.nef.pp3.bak", "b.nef.pp3"],
        );
        assert_eq!(
            names(&raw),
            [
                "a.nef with a.jpg",
                "a.nef.pp3 with a.nef",
                "a.nef.pp3.bak with a.nef.pp3",
                "b.nef.pp3 with b.nef",
            ]
        );
        assert_eq!((raw.along, raw.companions), (4, 0));
        assert_eq!(raw.folders, [("2024".to_string(), 6)].into());
        let film = sort(&["film.idx", "film.mkv", "film.sub", "film.txt.sig"]);
        assert_eq!(
            names(&film),
            ["film.idx with film.mkv", "film.sub with film.mkv"]
        );
        let two = sort(&["film.avi", "film.mkv", "film.mkv.srt", "film.srt"]);
        assert_eq!(names(&two), ["film.mkv.srt with film.mkv"]);
        assert_eq!((two.moves.len(), two.companions), (3, 1), "film.srt stays");
        let plain = sort(&["film", "film.srt", "notes", "notes.txt", "song.txt"]);
        assert_eq!(names(&plain), ["film.srt with film"]);
        assert_eq!((plain.moves.len(), plain.companions), (5, 0));
    }

    #[test]
    fn a_pixels_photo_and_its_raw_file_go_together() {
        let (cover, raw) = (
            "PXL_20250101_120000000.RAW-01.COVER.jpg",
            "PXL_20250101_120000000.RAW-02.ORIGINAL.dng",
        );
        let edits = format!("{raw}.xmp");
        let sort = |cover: &str, raw: &str| {
            let sorted = by_change(&[raw, cover], &[cover, raw], &[]);
            let with: Vec<_> = sorted.moves.into_iter().filter_map(|m| m.with).collect();
            with == [Path::new("/p").join(cover)]
        };
        assert!(sort(cover, raw));
        for (from, to) in [
            ("120000000", "120000001"),
            ("RAW-02", "RAW-03"),
            ("ORIGINAL", "ORIGINAL.MP"),
            ("PXL_", "pxl_"),
        ] {
            assert!(!sort(cover, &raw.replace(from, to)), "{to}");
        }
        for (from, to) in [("PXL_", "IMG_"), ("120000000", "1200"), ("2025", "x025")] {
            assert!(
                !sort(&cover.replace(from, to), &raw.replace(from, to)),
                "{to}"
            );
        }
        assert!(!sort(&cover.replace(".jpg", ".png"), raw));
        let photos = [photo(&format!("/p/{cover}"), at(2025, 1))];
        let beside = Beside {
            files: [cover, raw, &edits].map(OsString::from).into(),
            ..Beside::default()
        };
        let taken = plan(&photos, By::Year, true, &beside);
        let at = |n: &str| format!("/p/{n}");
        assert_eq!(
            moved(&taken),
            [
                (&at(cover)[..], "2025", None),
                (&at(raw), "2025", Some(&at(cover)[..])),
                (&at(&edits), "2025", Some(&at(raw))),
            ]
        );
        let alone = by_change(&[raw], &[cover, raw], &[]);
        assert_eq!(
            (alone.moves.len(), alone.companions),
            (0, 1),
            "the photo stays"
        );
    }

    #[test]
    fn a_subtitle_goes_with_its_film_past_the_language_in_its_name() {
        let sort = |pictures: &[&str], others: &[&str]| {
            let all: Vec<&str> = pictures.iter().chain(others).copied().collect();
            let sorted = by_change(&all, pictures, others);
            assert_eq!(sorted.moves.len() + sorted.companions, all.len());
            let with = moved(&sorted).into_iter();
            let with: Vec<String> = with
                .filter_map(|(p, _, with)| Some(format!("{} with {}", &p[3..], &with?[3..])))
                .collect();
            (with, sorted.companions)
        };
        let theirs = [
            "holiday.EN.vtt",
            "holiday.en.forced.srt",
            "holiday.en.srt",
            "holiday.pt-BR.srt",
            "holiday.zh-Hant-TW.sdh.ass",
        ];
        let not = [
            "holiday.2.srt",
            "holiday.day one.srt",
            "holiday.fr.nfo",
            "holiday.en.txt",
            "holiday.en-.srt",
            "holidays.en.srt",
            "trip.en.srt",
        ];
        let others: Vec<&str> = theirs.iter().chain(&not).copied().collect();
        let with = theirs.map(|n| format!("{n} with holiday.mkv"));
        assert_eq!(sort(&["holiday.mkv"], &others), (with.into(), 0));
        let longest = sort(&["a.en.mkv", "a.mkv"], &["a.en.forced.srt", "a.en.srt"]);
        let to = ["a.en.forced.srt with a.en.mkv", "a.en.srt with a.en.mkv"];
        assert_eq!(longest, (to.map(String::from).into(), 0));
        let two = sort(&["a.avi", "a.mkv"], &["a.en.srt", "a.srt"]);
        assert_eq!(two, (vec![], 2), "both stay, as either film may be theirs");
        assert_eq!(sort(&["a.jpg"], &["a.en.srt"]), (vec![], 0), "no film");
    }

    #[test]
    fn by_the_date_taken_a_films_subtitles_that_stay_are_counted() {
        let films = [photo("/p/a.mkv", at(2024, 7))];
        let beside = Beside {
            files: ["a.en.srt", "a.mkv", "a.srt", "b.en.srt"]
                .map(OsString::from)
                .into(),
            ..Beside::default()
        };
        let sorted = plan(&films, By::Year, true, &beside);
        assert_eq!((sorted.moves.len(), sorted.companions), (1, 2));
    }

    #[test]
    fn a_file_stays_where_the_one_it_goes_with_stays() {
        let photo = |name: &str, year| {
            let taken = at(year, 7).map(|d| Date {
                said: Said::Changed,
                ..d
            });
            photo(&format!("/p/2024/{name}"), taken)
        };
        let beside = Beside {
            files: ["a.mkv", "a.srt", "b.mkv", "b.srt", "c.mkv", "c.srt"]
                .map(OsString::from)
                .into(),
            sides: Sides {
                of: ["a", "b", "c"]
                    .map(|n| (format!("{n}.mkv").into(), vec![format!("{n}.srt").into()]))
                    .into(),
                ..Sides::default()
            },
            in_way: ["2022".to_string()].into(),
            ..Beside::default()
        };
        let files = [
            photo("a.mkv", 2024),
            photo("b.mkv", 2023),
            photo("c.mkv", 2022),
        ];
        let sorted = plan(&files, By::Year, true, &beside);
        let b = "/p/2024/b.mkv";
        assert_eq!(
            moved(&sorted),
            [(b, "2023", None), ("/p/2024/b.srt", "2023", Some(b))]
        );
        assert_eq!((sorted.placed, sorted.companions), (2, 1));
        let alone = plan(&files, By::Year, false, &beside);
        assert_eq!(moved(&alone), [(b, "2023", None)]);
        assert_eq!((alone.along, alone.companions), (0, 2));
    }

    #[test]
    fn a_download_that_is_not_finished_stays_and_counts_once_with_the_file_it_is_to_get() {
        let files = [
            "a.iso",
            "a.iso.part",
            "a.iso.sig",
            "b.partial",
            "c.zip.crdownload",
            "d.download",
            "e.zip",
        ];
        let sorted = by_change(&files, &[], &files);
        assert_eq!(moved(&sorted), [("/p/e.zip", "2024", None)]);
        assert_eq!(
            (sorted.loading, sorted.companions),
            (4, 1),
            "a.iso.sig stays too"
        );
        let picked = by_change(&["a.iso", "e.zip"], &[], &files);
        assert_eq!((picked.moves.len(), picked.loading), (1, 1));
    }

    #[test]
    fn the_date_of_change_is_the_files_own_and_blank_at_zero() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("IMG_20230501_120010.jpg");
        let file = std::fs::File::create(&path).unwrap();
        let at = |secs| {
            let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
            file.set_modified(when).unwrap();
            changed(&path)
        };
        let want = Taken::local(1_600_000_000).map(|at| Date {
            at,
            said: Said::Changed,
        });
        assert_eq!(at(1_600_000_000), want);
        assert_eq!(at(0), None);
        assert_eq!(changed(&dir.path().join("gone")), None);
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
