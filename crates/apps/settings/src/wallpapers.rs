//! The pictures the Background page offers, scanned on a thread at startup, and the file a
//! configured `[wallpaper] image` names.

use reprisefs::places::UserDirs;
use std::path::{Path, PathBuf};

use reprisekit::names::natural_key;

use crate::backgroundpage::label;
use reprisekit::tr;

pub use reprisefs::pictures::is_picture;

pub fn filter() -> String {
    tr!("wallpapers-background-files-bmp-jpg-jpeg-dib")
}
const DEPTH: usize = 3;
/// The most pictures [`scan`] lists from a folder other than [`SYSTEM`]; Browse... reaches the
/// rest.
const MOST: usize = 1000;
/// The system's wallpaper folders, which [`scan`] lists whole.
const SYSTEM: [&str; 2] = ["/usr/share/backgrounds", "/usr/share/wallpapers"];

/// Whether `path` lies in one of the system's wallpaper folders, not the person's own.
pub fn is_supplied(path: &Path) -> bool {
    SYSTEM.iter().any(|d| path.starts_with(d))
}

pub fn refusal(path: &Path) -> Option<String> {
    (!is_picture(path)).then(|| {
        let name = path.file_name().unwrap_or(path.as_os_str());
        tr!(
            "wallpapers-not-a-picture",
            name = name.to_string_lossy().to_string()
        )
    })
}

/// `user-dirs.dirs` as the start's picture scan read it, off the loop, as it lies under home.
static USER_DIRS: std::sync::OnceLock<UserDirs> = std::sync::OnceLock::new();

/// The folders the start's scan looks through; reads `user-dirs.dirs` for [`pictures`]. Off the
/// loop.
pub fn dirs() -> Vec<PathBuf> {
    let read = USER_DIRS.get_or_init(UserDirs::read);
    dirs_for(
        read.dir("PICTURES", &tr!("wallpapers-pictures")),
        std::env::var_os("HOME").map(PathBuf::from),
    )
}

/// The Pictures folder, `fallback` under home when `user-dirs.dirs` names none or its read has
/// not landed; never reads on the loop.
pub fn pictures(fallback: &str) -> Option<PathBuf> {
    static UNREAD: std::sync::LazyLock<UserDirs> = std::sync::LazyLock::new(UserDirs::default);
    USER_DIRS.get().unwrap_or(&UNREAD).dir("PICTURES", fallback)
}

/// [`dirs`] for a Pictures folder `pictures` and a home `home`. Pictures
/// set to home itself (`XDG_PICTURES_DIR="$HOME/"`, how the user turns
/// the folder off) is left out.
fn dirs_for(pictures: Option<PathBuf>, home: Option<PathBuf>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = SYSTEM.iter().map(PathBuf::from).collect();
    dirs.extend(pictures.filter(|p| home.as_ref() != Some(p)));
    dirs
}

/// The folders [`scan`] leaves out: where screenshots are saved.
pub fn skipped() -> Vec<PathBuf> {
    reprisefs::places::screenshots_dir().into_iter().collect()
}

/// The pictures under `dirs` and up to `DEPTH` folders below each, the
/// folders in `skip` left out, sorted by their row's name in
/// `reprisekit::names::natural_key` order, then by path. A
/// folder that cannot be read is skipped, and so is every hidden file
/// and folder (a thumbnail cache). A file reached twice, through a
/// symlink, is listed once, by the path that sorts first. A folder other than `SYSTEM` gives
/// its first `MOST` pictures.
pub fn scan(dirs: &[PathBuf], skip: &[PathBuf]) -> Vec<PathBuf> {
    let whole: Vec<PathBuf> = SYSTEM.iter().map(PathBuf::from).collect();
    scan_up_to(dirs, skip, MOST, &whole)
}

/// [`scan`] listing `whole` folders whole and the first `most` pictures of each other one.
fn scan_up_to(dirs: &[PathBuf], skip: &[PathBuf], most: usize, whole: &[PathBuf]) -> Vec<PathBuf> {
    fn walk(dir: &Path, skip: &[PathBuf], out: &mut Vec<PathBuf>, depth: usize) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            if e.file_name().as_encoded_bytes().starts_with(b".") {
                continue;
            }
            let p = e.path();
            if p.is_dir() {
                if depth < DEPTH && !skip.contains(&p) {
                    walk(&p, skip, out, depth + 1);
                }
            } else if is_picture(&p) {
                out.push(p);
            }
        }
    }
    fn sorted(found: Vec<PathBuf>) -> Vec<PathBuf> {
        let mut keyed: Vec<(String, PathBuf)> = found.into_iter().map(|p| (label(&p), p)).collect();
        keyed.sort_by_cached_key(|(l, a)| (natural_key(l), a.clone()));
        let mut seen = std::collections::HashSet::new();
        (keyed.into_iter().map(|(_, p)| p))
            .filter(|p| seen.insert(std::fs::canonicalize(p).unwrap_or_else(|_| p.clone())))
            .collect()
    }
    let mut out = Vec::new();
    for d in dirs {
        let mut found = Vec::new();
        walk(d, skip, &mut found, 0);
        if !whole.contains(d) {
            found = sorted(found);
            found.truncate(most);
        }
        out.extend(found);
    }
    sorted(out)
}

pub fn merge(mut found: Vec<PathBuf>, had: &[PathBuf]) -> Vec<PathBuf> {
    for p in had {
        place(&mut found, p);
    }
    found
}

pub fn add_missing(mut merged: Vec<PathBuf>, rows: &[PathBuf]) -> Vec<PathBuf> {
    for p in rows {
        if !merged.contains(p) {
            merged.push(p.clone());
        }
    }
    merged
}

pub fn place(list: &mut Vec<PathBuf>, p: &Path) {
    if list.iter().any(|q| q == p) {
        return;
    }
    let same = std::fs::canonicalize(p).ok().and_then(|c| {
        list.iter().position(|q| {
            q.file_name() == c.file_name() && std::fs::canonicalize(q).is_ok_and(|d| d == c)
        })
    });
    match same {
        Some(i) => list[i] = p.to_path_buf(),
        None => list.push(p.to_path_buf()),
    }
}

pub fn start_dir() -> PathBuf {
    pictures(&tr!("wallpapers-pictures"))
        .filter(|p| is_folder(p.clone()) == Some(true))
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// The file `[wallpaper] image = s` names, as the desktop reads it: a
/// leading `~/` opens at `$HOME` (none when it is unset), empty is none,
/// anything else is taken as written. The config keeps `s` as written.
pub fn expand(s: &str) -> Option<PathBuf> {
    if s.is_empty() {
        return None;
    }
    match s.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME").map(|h| Path::new(&h).join(rest)),
        None => Some(PathBuf::from(s)),
    }
}

/// Whether `path` is a folder, asked on a listing thread; None when it does not answer within
/// [`repriseapp::listjob::WAIT`] (a dead mount). The thread stays blocked on such a mount.
pub fn is_folder(path: PathBuf) -> Option<bool> {
    use repriseapp::listjob::{Job, WAIT};
    Job::spawn(None, move || path.is_dir()).wait(WAIT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backgroundpage;

    struct Tmp(PathBuf);

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn tmp(tag: &str) -> Tmp {
        let p = std::env::temp_dir().join(format!(
            "reprise-settings-wallpapers-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).expect("temp dir");
        Tmp(p)
    }

    fn touch(root: &Path, rel: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).expect("mkdir");
        std::fs::write(&p, b"").expect("write");
    }

    #[test]
    fn the_scan_finds_pictures_three_folders_down_sorted_by_name() {
        let dir = tmp("scan");
        let root = &dir.0;
        for f in [
            "b.PNG",
            "notes.txt",
            "sub/a.jpg",
            "1/2/3/deep.bmp",
            "1/2/3/4/too-deep.png",
            "anim.gif",
            "x/C.dib",
        ] {
            touch(root, f);
        }
        let found = scan(std::slice::from_ref(root), &[]);
        let names: Vec<String> = found
            .iter()
            .map(|p| p.strip_prefix(root).unwrap().display().to_string())
            .collect();
        assert_eq!(names, ["sub/a.jpg", "b.PNG", "x/C.dib", "1/2/3/deep.bmp"]);
        assert!(
            scan(&[root.join("missing")], &[]).is_empty(),
            "a folder that is not there is skipped"
        );
    }

    #[test]
    fn the_scan_lists_the_first_pictures_by_name_up_to_its_most() {
        let dir = tmp("most");
        let root = &dir.0;
        for f in ["c.png", "a.png", "b.png", "d.png"] {
            touch(root, f);
        }
        let found = scan_up_to(std::slice::from_ref(root), &[], 2, &[]);
        assert_eq!(found, [root.join("a.png"), root.join("b.png")]);
    }

    #[test]
    fn a_full_pictures_folder_leaves_the_system_wallpapers_listed() {
        let dir = tmp("system");
        let (system, pictures) = (dir.0.join("system"), dir.0.join("Pictures"));
        for f in ["zebra.png", "zinnia.jpg"] {
            touch(&system, f);
        }
        for f in ["2023-01.jpg", "2023-02.jpg", "2023-03.jpg"] {
            touch(&pictures, f);
        }
        let found = scan_up_to(
            &[system.clone(), pictures.clone()],
            &[],
            2,
            std::slice::from_ref(&system),
        );
        assert_eq!(
            found,
            [
                pictures.join("2023-01.jpg"),
                pictures.join("2023-02.jpg"),
                system.join("zebra.png"),
                system.join("zinnia.jpg"),
            ]
        );
    }

    #[test]
    fn the_scan_leaves_out_the_screenshots_folder() {
        let dir = tmp("shots");
        let root = &dir.0;
        for f in [
            "a.png",
            "Screenshots/Screenshot 2026-11-25 10-00-00.png",
            "Screenshots/old/b.png",
            "trip/c.jpg",
        ] {
            touch(root, f);
        }
        let found = scan(std::slice::from_ref(root), &[root.join("Screenshots")]);
        assert_eq!(found, [root.join("a.png"), root.join("trip/c.jpg")]);
    }

    #[test]
    fn the_scan_skips_hidden_files_and_folders() {
        let dir = tmp("hidden");
        let root = &dir.0;
        for f in [
            "a.png",
            ".b.png",
            ".cache/thumbnails/normal/c.png",
            "sub/.thumbnails/d.png",
        ] {
            touch(root, f);
        }
        let found = scan(std::slice::from_ref(root), &[]);
        assert_eq!(found, [root.join("a.png")]);
    }

    #[test]
    fn a_pictures_folder_that_is_home_is_not_scanned() {
        let home = PathBuf::from("/home/u");
        assert_eq!(
            dirs_for(Some(PathBuf::from("/home/u/")), Some(home.clone())),
            [
                PathBuf::from("/usr/share/backgrounds"),
                PathBuf::from("/usr/share/wallpapers")
            ],
            "XDG_PICTURES_DIR=\"$HOME/\" turns Pictures off"
        );
        assert_eq!(
            dirs_for(Some(PathBuf::from("/home/u/Pictures")), Some(home)),
            [
                PathBuf::from("/usr/share/backgrounds"),
                PathBuf::from("/usr/share/wallpapers"),
                PathBuf::from("/home/u/Pictures"),
            ]
        );
    }

    #[test]
    fn a_picture_reached_through_a_symlink_is_one_row() {
        let dir = tmp("symlink");
        let root = &dir.0;
        touch(root, "real/a.png");
        touch(root, "real/b.png");
        std::os::unix::fs::symlink(root.join("real"), root.join("link")).expect("symlink");
        let found = scan(std::slice::from_ref(root), &[]);
        assert_eq!(found, [root.join("link/a.png"), root.join("link/b.png")]);
        let had = [root.join("real/b.png"), root.join("real/../real/a.png")];
        assert_eq!(
            merge(found, &had),
            [root.join("real/../real/a.png"), root.join("real/b.png")],
            "a row the config names another way takes the config's spelling"
        );
    }

    #[test]
    fn browse_refuses_a_file_that_is_not_a_picture() {
        assert_eq!(
            refusal(Path::new("/home/u/notes.txt")),
            Some("'notes.txt' is not a picture.".to_string())
        );
        assert_eq!(refusal(Path::new("/home/u/a.PNG")), None);
    }

    #[test]
    fn a_pick_made_while_the_scan_ran_stays_listed() {
        let merged = vec![PathBuf::from("~/w/a.png"), PathBuf::from("/s/b.jpg")];
        let rows = [PathBuf::from("~/w/a.png"), PathBuf::from("/d/picked.png")];
        assert_eq!(
            add_missing(merged, &rows),
            [
                PathBuf::from("~/w/a.png"),
                PathBuf::from("/s/b.jpg"),
                PathBuf::from("/d/picked.png"),
            ]
        );
    }

    #[test]
    fn a_picture_the_scan_missed_stays_listed() {
        let found = vec![PathBuf::from("/s/a.jpg"), PathBuf::from("/s/b.jpg")];
        let had = [
            PathBuf::from("/home/u/Downloads/mine.png"),
            PathBuf::from("/s/a.jpg"),
        ];
        assert_eq!(
            merge(found, &had),
            [
                PathBuf::from("/s/a.jpg"),
                PathBuf::from("/s/b.jpg"),
                PathBuf::from("/home/u/Downloads/mine.png"),
            ]
        );
    }

    #[test]
    fn pictures_are_known_by_their_extension_in_any_case() {
        for ok in [
            "a.bmp", "a.jpg", "a.JPEG", "a.dib", "a.png", "a.jxl", "a.AVIF",
        ] {
            assert!(is_picture(Path::new(ok)), "{ok}");
        }
        for no in ["a.gif", "a.webp", "a.txt", "png"] {
            assert!(!is_picture(Path::new(no)), "{no}");
        }
    }

    #[test]
    fn the_browse_filter_lists_every_picture_extension() {
        for e in reprisefs::pictures::EXTS {
            assert!(
                filter().contains(&format!("*.{e};")) || filter().contains(&format!("*.{e})")),
                "{e}"
            );
        }
    }

    #[test]
    fn a_leading_tilde_opens_at_home() {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        assert_eq!(expand(""), None, "empty is no wallpaper");
        assert_eq!(expand("/w/a.png"), Some(PathBuf::from("/w/a.png")));
        assert_eq!(expand("w/~/a.png"), Some(PathBuf::from("w/~/a.png")));
        assert_eq!(
            expand("~/Pictures/a.png"),
            home.as_ref().map(|h| h.join("Pictures/a.png"))
        );
        let Some(home) = home else { return };
        let mut f = backgroundpage::page(crate::pages::Area::MIN);
        let paths = [PathBuf::from("/w/b.png"), home.join("Pictures/a.png")];
        let built = backgroundpage::fill(
            &mut f,
            &backgroundpage::Target::All,
            &paths,
            "~/Pictures/a.png",
            None,
            &[],
        );
        let row = backgroundpage::selected(&f).and_then(|i| built.row(i));
        assert_eq!(row, Some(backgroundpage::Row::Picture(1)));
    }
}
