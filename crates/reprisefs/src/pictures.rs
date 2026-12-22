//! Wallpaper pictures: which files count and the order a slideshow folder
//! takes them in. The compositor's slideshow and the Settings monitor both
//! list a folder through [`in_folder`], so they agree on its first picture; the
//! Photos saver takes its subfolders' pictures too ([`under`]).
//! The wallpaper slideshow and the Photos saver, full screen and in
//! Settings' preview, pick the next one with [`next`].

use reprisekit::names::natural_key;
use std::path::{Path, PathBuf};

/// The extensions of the formats the compositor decodes a wallpaper from.
pub const EXTS: [&str; 7] = ["bmp", "dib", "jpg", "jpeg", "png", "jxl", "avif"];

/// A format the compositor decodes a wallpaper from, told by content: BMP, JPEG and PNG in the
/// image crate, JPEG XL and AVIF in reprise-decode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Bmp,
    Jpeg,
    Png,
    Jxl,
    Avif,
}

impl Format {
    /// The format `head`, a file's first bytes, starts; None for one the compositor cannot show.
    pub fn of(head: &[u8]) -> Option<Format> {
        use crate::imagesize::{is_avif, is_jxl};
        if is_jxl(head) {
            Some(Format::Jxl)
        } else if is_avif(head) {
            Some(Format::Avif)
        } else if head.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(Format::Png)
        } else if head.starts_with(&[0xff, 0xd8, 0xff]) {
            Some(Format::Jpeg)
        } else if head.starts_with(b"BM") {
            Some(Format::Bmp)
        } else {
            None
        }
    }
}

/// Whether `p` has one of [`EXTS`], in any case.
pub fn is_picture(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// The pictures straight inside `folder`, hidden files left out, in
/// [`natural_key`] order of their names; none when it cannot be read.
pub fn in_folder(folder: &Path) -> Vec<PathBuf> {
    read(folder, |_| {})
}

/// [`in_folder`], handing `folders` each folder inside too, in no order, hidden ones and links left
/// out.
fn read(folder: &Path, mut folders: impl FnMut(PathBuf)) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in entries.flatten() {
        if e.file_name().as_encoded_bytes().starts_with(b".") {
            continue;
        }
        let path = e.path();
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            folders(path);
        } else if is_picture(&path) && path.is_file() {
            out.push(path);
        }
    }
    sort(&mut out);
    out
}

fn sort(paths: &mut [PathBuf]) {
    paths.sort_by_cached_key(|p| (natural_key(&name(p)), p.clone()));
}

/// The most pictures [`under`] lists and the most folders it reads.
const MOST_UNDER: usize = 10_000;

/// The pictures in `folder` and in every folder under it: `folder`'s own first, then each
/// level's, as [`in_folder`] orders them. Hidden folders and links to folders are left out. Ends
/// early, with what it has, once `go_on` says no before a folder.
pub fn under(folder: &Path, go_on: impl Fn() -> bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    let mut at = 0;
    while at < folders.len() && out.len() < MOST_UNDER && go_on() {
        let mut inside = Vec::new();
        out.extend(read(&folders[at], |f| inside.push(f)));
        sort(&mut inside);
        inside.truncate(MOST_UNDER.saturating_sub(folders.len()));
        folders.extend(inside);
        at += 1;
    }
    out.truncate(MOST_UNDER);
    out
}

fn name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The picture after `current` in `list`: the next in list order (back to the
/// first after the last, or the first when `current` is not there), or
/// with `shuffle` any other one, picked by `roll`. None for an empty list.
pub fn next(list: &[PathBuf], current: Option<&Path>, shuffle: bool, roll: u32) -> Option<PathBuf> {
    if list.is_empty() {
        return None;
    }
    let at = current.and_then(|c| list.iter().position(|p| p == c));
    let i = match (shuffle, at) {
        (true, Some(at)) if list.len() > 1 => {
            // Any index but `at`, evenly.
            let i = roll as usize % (list.len() - 1);
            if i >= at { i + 1 } else { i }
        }
        (true, _) => roll as usize % list.len(),
        (false, Some(at)) => (at + 1) % list.len(),
        (false, None) => 0,
    };
    Some(list[i].clone())
}

/// A roll for [`next`] that differs from call to call.
pub fn roll() -> u32 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    // A few rounds of xorshift over the clock's nanoseconds.
    let mut x = (t.subsec_nanos() ^ t.as_secs() as u32) | 1;
    for _ in 0..4 {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
    }
    x
}

/// Whether `o` turns a picture a quarter, swapping its sides.
pub fn quarter_turned(o: image::metadata::Orientation) -> bool {
    use image::metadata::Orientation as O;
    matches!(
        o,
        O::Rotate90 | O::Rotate270 | O::Rotate90FlipH | O::Rotate270FlipH
    )
}

/// `c` turned and flipped as `o` says, as `image::DynamicImage::apply_orientation` turns a
/// picture.
pub fn oriented(
    c: reprisekit::raster::Canvas,
    o: image::metadata::Orientation,
) -> reprisekit::raster::Canvas {
    use image::metadata::Orientation as O;
    let ccw =
        |c: reprisekit::raster::Canvas, quarters| (0..quarters).fold(c, |c, _| c.rotate_ccw());
    match o {
        O::NoTransforms => c,
        O::Rotate90 => ccw(c, 3),
        O::Rotate180 => ccw(c, 2),
        O::Rotate270 => ccw(c, 1),
        O::FlipHorizontal => c.mirrored(),
        O::FlipVertical => ccw(c.mirrored(), 2),
        O::Rotate90FlipH => ccw(c, 3).mirrored(),
        O::Rotate270FlipH => ccw(c, 1).mirrored(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_canvas_turns_as_the_image_crate_turns_a_picture() {
        use image::metadata::Orientation as O;
        let (w, h) = (3, 2);
        let px = |x: u32, y: u32| 0xFF00_0000 | (y * w + x + 1);
        let canvas = reprisekit::raster::Canvas::from_pixels(
            w,
            h,
            (0..h).flat_map(|y| (0..w).map(move |x| px(x, y))).collect(),
        );
        let img = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba(px(x, y).to_le_bytes()));
        for v in 1..=8 {
            let o = O::from_exif(v).unwrap();
            let mut want = image::DynamicImage::ImageRgba8(img.clone());
            want.apply_orientation(o);
            let want = want.to_rgba8();
            let got = oriented(canvas.clone(), o);
            assert_eq!(
                (got.width, got.height),
                want.dimensions(),
                "orientation {v}"
            );
            assert_eq!(quarter_turned(o), got.width != w, "orientation {v}");
            for (x, y, p) in want.enumerate_pixels() {
                assert_eq!(
                    got.get(x as i32, y as i32),
                    u32::from_le_bytes(p.0),
                    "orientation {v} at {x},{y}"
                );
            }
        }
    }

    #[test]
    fn a_wallpaper_format_is_told_by_content() {
        let avif = b"\0\0\0\x1cftypavif\0\0\0\0avifmif1miaf";
        for (head, want) in [
            (&b"\x89PNG\r\n\x1a\n\0"[..], Some(Format::Png)),
            (&[0xff, 0xd8, 0xff, 0xe0][..], Some(Format::Jpeg)),
            (b"BM\0\0", Some(Format::Bmp)),
            (&[0xff, 0x0a, 0, 0][..], Some(Format::Jxl)),
            (crate::imagesize::JXL_CONTAINER, Some(Format::Jxl)),
            (avif, Some(Format::Avif)),
            (b"GIF89a\0\0", None),
            (b"RIFF\0\0\0\0WEBPVP8 ", None),
            (b"II*\0", None),
            (b"", None),
        ] {
            assert_eq!(Format::of(head), want, "{head:?}");
        }
    }

    #[test]
    fn a_folder_lists_the_decodable_pictures_in_name_order() {
        let dir = std::env::temp_dir().join(format!("reprisefs-pictures-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub.jpg")).unwrap();
        for f in [
            "b10.JPG",
            "B2.png",
            "a.gif",
            "notes.txt",
            ".hidden.png",
            "c.dib",
        ] {
            std::fs::write(dir.join(f), b"").unwrap();
        }
        let found = in_folder(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            found,
            ["B2.png", "b10.JPG", "c.dib"].map(|f| dir.join(f)),
            "no .gif, folder or hidden file; B2 before b10"
        );
    }

    #[test]
    fn the_folders_under_a_folder_give_their_pictures_after_its_own() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path();
        for f in ["2024/sea 10.jpg", "2024/sea 2.jpg", "2024/may/a.png"] {
            std::fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
            std::fs::write(dir.join(f), b"").unwrap();
        }
        for f in ["2025", ".thumbs"] {
            std::fs::create_dir(dir.join(f)).unwrap();
            std::fs::write(dir.join(f).join("b.png"), b"").unwrap();
        }
        std::os::unix::fs::symlink(dir, dir.join("loop")).unwrap();
        let in_order = [
            "2024/sea 2.jpg",
            "2024/sea 10.jpg",
            "2025/b.png",
            "2024/may/a.png",
        ];
        assert_eq!(under(dir, || true), in_order.map(|f| dir.join(f)));
        std::fs::write(dir.join("z.png"), b"").unwrap();
        assert_eq!(under(dir, || true)[0], dir.join("z.png"));
        assert!(under(&dir.join("gone"), || true).is_empty());
        let read = std::cell::Cell::new(0);
        let twice = || read.replace(read.get() + 1) < 2;
        let first_two = ["z.png", "2024/sea 2.jpg", "2024/sea 10.jpg"];
        assert_eq!(under(dir, twice), first_two.map(|f| dir.join(f)));
    }

    fn list() -> Vec<PathBuf> {
        ["a.jpg", "b.png", "c.bmp"].map(PathBuf::from).to_vec()
    }

    #[test]
    fn in_order_the_next_by_name_wraps_around() {
        let l = list();
        assert_eq!(next(&l, None, false, 0), Some("a.jpg".into()));
        assert_eq!(
            next(&l, Some(Path::new("a.jpg")), false, 0),
            Some("b.png".into())
        );
        assert_eq!(
            next(&l, Some(Path::new("c.bmp")), false, 0),
            Some("a.jpg".into())
        );
        assert_eq!(
            next(&l, Some(Path::new("gone.jpg")), false, 0),
            Some("a.jpg".into())
        );
        assert_eq!(next(&[], None, false, 0), None);
    }

    #[test]
    fn shuffled_never_repeats_the_current_picture() {
        let l = list();
        for roll in 0..20 {
            let n = next(&l, Some(Path::new("b.png")), true, roll).unwrap();
            assert_ne!(n, PathBuf::from("b.png"), "roll {roll}");
        }
        let one = vec![PathBuf::from("a.jpg")];
        assert_eq!(
            next(&one, Some(Path::new("a.jpg")), true, 5),
            Some("a.jpg".into())
        );
    }
}
