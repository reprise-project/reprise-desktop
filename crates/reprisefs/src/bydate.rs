//! Photos by the date their camera wrote in them: the read of each photo's date ([`read_all`]),
//! the plan of a move into a folder per year or month ([`plan`]) and the name a rename by date
//! gives ([`stem`]). A date is the camera's own clock, so a folder or name never depends on where
//! the computer stands.

use crate::orient::{self, Taken};
use std::collections::{BTreeMap, BTreeSet, HashSet};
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

/// What else the photos' folder holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Beside {
    /// The names in it that are no folder's.
    pub files: Vec<OsString>,
    /// Those of [`folder_names`] that something other than a folder has.
    pub in_way: BTreeSet<String>,
}

/// What a sort does with its photos.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Each photo that moves and the folder it moves to, beside it.
    pub moves: Vec<(PathBuf, String)>,
    /// Those folders by name, with how many photos go into each.
    pub folders: BTreeMap<String, usize>,
    /// The folders that cannot be made, as a file has their name, with the photos that stay for it.
    pub blocked: BTreeMap<String, usize>,
    /// Files named after a photo that moves (its edits, its film, its raw), which stay.
    pub companions: usize,
    /// Photos without a date that can be read, which stay.
    pub undated: usize,
    /// Photos whose folder has the name they would move to, which stay.
    pub placed: usize,
}

pub fn plan(photos: &[Photo], by: By, beside: &Beside) -> Plan {
    let mut out = Plan::default();
    for p in photos {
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
        out.moves.push((p.path.clone(), folder));
    }
    let own: HashSet<&OsStr> = photos.iter().filter_map(|p| p.path.file_name()).collect();
    out.companions = companions(
        (out.moves.iter()).filter_map(|(p, _)| p.file_name().map(Path::new)),
        (beside.files.iter())
            .filter(|f| !own.contains(f.as_os_str()))
            .map(Path::new),
    );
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
        let by_year = plan(&photos, By::Year, &Beside::default());
        assert_eq!(
            by_year.moves,
            [("/p/2024/b.jpg".into(), "0987".to_string())]
        );
        assert_eq!((by_year.undated, by_year.placed), (1, 3));
        let by_month = plan(&photos, By::Month, &Beside::default());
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
        };
        let by_year = plan(&photos, By::Year, &beside);
        assert_eq!(by_year.moves, [("/p/a.jpg".into(), "2024".to_string())]);
        assert_eq!(by_year.blocked, [("2023".to_string(), 1)].into());
        assert_eq!(by_year.companions, 3, "a's two .xmp and its .mov");
        let by_month = plan(&photos, By::Month, &beside);
        assert_eq!((by_month.moves.len(), by_month.companions), (2, 4));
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
