//! Photos by the date their camera wrote in them: the read of each photo's date ([`read_all`]),
//! the plan of a move into a folder per year or month ([`plan`]) and the name a rename by date
//! gives ([`stem`]). A date is the camera's own clock, so a folder or name never depends on where
//! the computer stands.
//!
//! A sort takes a photo's raw files and `.xmp` edits along: the files beside it with its name up to
//! the extension (`a.nef`, `a.xmp` for `a.jpg`) or its whole name (`a.jpg.xmp`), and the edits of
//! such a raw file (`a.nef.xmp`). Each goes with one photo, the first of the list that moves, but
//! edits named after a whole file of the folder are that file's alone and stay when it stays. A raw
//! file is never sorted by itself.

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

/// The name of a photo of `t` without its extension, `2024-07-15 20.05.00`: names list by date and
/// every drive takes them.
pub fn stem(t: Taken) -> String {
    format!(
        "{:04}-{:02}-{:02} {:02}.{:02}.{:02}",
        t.year, t.month, t.day, t.hour, t.minute, t.second
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Photo {
    pub path: PathBuf,
    pub taken: Option<Taken>,
}

/// The extensions of cameras' raw files.
const RAW: [&str; 28] = [
    "3fr", "arw", "cr2", "cr3", "crw", "dcr", "dng", "erf", "fff", "gpr", "iiq", "k25", "kdc",
    "mef", "mos", "mrw", "nef", "nrw", "orf", "pef", "raf", "raw", "rw2", "rwl", "sr2", "srf",
    "srw", "x3f",
];

fn has_ext(name: &Path, any: &[&str]) -> bool {
    name.extension()
        .is_some_and(|e| any.iter().any(|a| e.eq_ignore_ascii_case(a)))
}

fn is_raw(name: &Path) -> bool {
    has_ext(name, &RAW)
}

fn is_edits(name: &Path) -> bool {
    has_ext(name, &["xmp"])
}

/// What else the photos' folder holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Beside {
    /// The names in it that are no folder's.
    pub files: Vec<OsString>,
    /// Those of `files` that are links or no plain files, which go along with no photo.
    pub links: HashSet<OsString>,
    /// Those of [`folder_names`] that something other than a folder has.
    pub in_way: BTreeSet<String>,
}

impl Beside {
    /// Whether `name` is a file a photo takes along when it belongs to one.
    fn goes_along(&self, name: &OsStr) -> bool {
        let path = Path::new(name);
        (is_raw(path) || is_edits(path)) && !self.links.contains(name)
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
    /// The folders they go to by name, with how many photos go into each.
    pub folders: BTreeMap<String, usize>,
    /// The folders that cannot be made, as a file has their name, with the photos that stay for it.
    pub blocked: BTreeMap<String, usize>,
    /// The files that go along with a photo.
    pub along: usize,
    /// Files named after a photo that moves, which stay.
    pub companions: usize,
    /// Photos without a date that can be read, which stay.
    pub undated: usize,
    /// Photos whose folder has the name they would move to, which stay.
    pub placed: usize,
}

/// The sort of `photos`, taking the files that belong to them `along` or leaving them.
pub fn plan(photos: &[Photo], by: By, along: bool, beside: &Beside) -> Plan {
    let mut out = Plan::default();
    let (raw, photos): (Vec<_>, Vec<_>) = photos.iter().partition(|p| is_raw(&p.path));
    let named: HashSet<&OsStr> = photos.iter().flat_map(|p| names(&p.path)).collect();
    out.undated = (raw.iter())
        .filter(|p| p.path.file_stem().is_none_or(|s| !named.contains(s)))
        .count();
    let mut moves = Vec::new();
    for p in &photos {
        let Some(folder) = p.taken.map(|t| by.folder(t)) else {
            out.undated += 1;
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
        moves.push((&p.path, folder));
    }
    let own: HashSet<&OsStr> = photos.iter().filter_map(|p| p.path.file_name()).collect();
    let mut belong = belonging(moves.iter().map(|(p, _)| p.as_path()), &own, beside);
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
                out.companions += 1;
                continue;
            }
            out.along += 1;
            let with = raw.map_or_else(|| photo.clone(), |raw| photo.with_file_name(raw));
            (out.moves).push(of(photo.with_file_name(name), Some(with)));
        }
    }
    out
}

/// The names files that belong to `photo` have before their own extension.
fn names(photo: &Path) -> impl Iterator<Item = &OsStr> {
    [photo.file_stem(), photo.file_name()].into_iter().flatten()
}

/// The files of `beside` that belong to each of `photos`, by its place among them, with the raw
/// file one is the edits of, which comes before it. `own` are the photos of the sort, which belong
/// to none.
fn belonging<'a>(
    photos: impl Iterator<Item = &'a Path>,
    own: &HashSet<&'a OsStr>,
    beside: &'a Beside,
) -> BTreeMap<usize, Vec<(&'a OsStr, Option<&'a OsStr>)>> {
    let mut first: HashMap<&OsStr, usize> = HashMap::new();
    let mut whole: HashMap<&OsStr, usize> = HashMap::new();
    for (i, photo) in photos.enumerate() {
        for name in names(photo) {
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
        if let Some((i, raw)) = of(file) {
            out.entry(i).or_default().push((file, raw));
        }
    }
    out
}

/// How many of `files` are named after one of `photos` beside them: `a.xmp` and `a.jpg.xmp` both go
/// with `a.jpg`.
pub fn companions<'a>(
    photos: impl Iterator<Item = &'a Path>,
    files: impl Iterator<Item = &'a Path>,
) -> usize {
    let names: HashSet<(Option<&Path>, &OsStr)> = photos
        .flat_map(|p| [p.file_stem(), p.file_name()].map(|n| (p.parent(), n)))
        .filter_map(|(at, n)| Some((at, n?)))
        .collect();
    files
        .filter(|f| {
            f.file_stem()
                .is_some_and(|s| names.contains(&(f.parent(), s)))
        })
        .count()
}

/// Every folder a sort of `photos` may name, by year and by month.
pub fn folder_names(photos: &[Photo]) -> BTreeSet<String> {
    (photos.iter().filter_map(|p| p.taken))
        .flat_map(|t| [By::Year.folder(t), By::Month.folder(t)])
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

/// The date of each of `paths`, each read by `read` ([`taken`]), which holds it to a deadline. The first that misses it fails them all, as the drive no longer answers. None once
/// `stop` is set.
pub fn read_all(
    paths: Vec<PathBuf>,
    stop: &Arc<AtomicBool>,
    read: impl Fn(&Path) -> std::io::Result<Option<Taken>>,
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

    fn at(year: i32, month: i32) -> Option<Taken> {
        Some(Taken {
            year,
            month,
            day: 15,
            hour: 20,
            minute: 5,
            second: 0,
        })
    }

    fn photo(path: &str, taken: Option<Taken>) -> Photo {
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
        assert_eq!((by_year.undated, by_year.placed), (1, 3));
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
        assert_eq!((by_month.undated, by_month.placed), (1, 0));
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
        assert_eq!(by_year.companions, 3, "a's two .xmp and its .mov");
        let by_month = plan(&photos, By::Month, false, &beside);
        assert_eq!((by_month.moves.len(), by_month.companions), (2, 4));
    }

    #[test]
    fn a_photos_raw_files_and_edits_go_along_after_it_and_no_other_kind_does() {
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
                "a.mov",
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
            ..Beside::default()
        };
        let sorted = plan(&photos, By::Year, true, &beside);
        let with = Some("/p/a.jpg");
        assert_eq!(
            moved(&sorted),
            [
                ("/p/a.jpg", "2024", None),
                ("/p/a.NEF", "2024", with),
                ("/p/a.NEF.xmp", "2024", Some("/p/a.NEF")),
                ("/p/a.XMP", "2024", with),
                ("/p/a.jpg.xmp", "2024", with),
            ]
        );
        assert_eq!(sorted.folders, [("2024".to_string(), 1)].into());
        assert_eq!((sorted.along, sorted.companions), (4, 3), "a link stays");
        assert_eq!(sorted.undated, 2, "b.jpg and the raw file without a photo");
        let left = plan(&photos, By::Year, false, &beside);
        assert_eq!(moved(&left), [("/p/a.jpg", "2024", None)]);
        assert_eq!((left.along, left.companions, left.undated), (0, 7, 2));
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
        let want = at(2024, 7);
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
