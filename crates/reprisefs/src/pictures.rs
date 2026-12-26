//! Wallpaper pictures: which files count and a folder's order, so the compositor's slideshow,
//! Settings' monitor and the Photos saver ([`photos_under`]) agree.

use crate::imagesize::jpeg_coefficients;
use image::metadata::Orientation;
use reprisekit::names::natural_key;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};

/// The extensions of the formats the compositor decodes a wallpaper from.
pub const EXTS: [&str; 7] = ["bmp", "dib", "jpg", "jpeg", "png", "jxl", "avif"];

/// The extensions of the formats the Photos saver shows beside [`EXTS`].
pub const PHOTO_EXTS: [&str; 6] = ["heic", "heif", "tif", "tiff", "webp", "gif"];

/// Told by content. The image crate decodes BMP, JPEG and PNG, reprise-decode the others.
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

pub fn is_picture(p: &Path) -> bool {
    has_ext(p, &EXTS)
}

fn is_photo(p: &Path) -> bool {
    is_picture(p) || has_ext(p, &PHOTO_EXTS)
}

/// Whether `p` is named as a HEIC, which only an optional library decodes.
pub fn is_heic(p: &Path) -> bool {
    has_ext(p, &["heic", "heif"])
}

fn has_ext(p: &Path, exts: &[&str]) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| exts.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// Hidden files left out, in [`natural_key`] order; none when the folder cannot be read.
pub fn in_folder(folder: &Path) -> Vec<PathBuf> {
    read(folder, is_picture, |_| {})
}

/// [`in_folder`] by `shows`, giving `folders` each folder inside but hidden ones and links.
fn read(folder: &Path, shows: fn(&Path) -> bool, mut folders: impl FnMut(PathBuf)) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in entries.flatten() {
        if e.file_name().as_encoded_bytes().starts_with(b".") {
            continue;
        }
        let Ok(kind) = e.file_type() else {
            continue;
        };
        let path = e.path();
        if kind.is_dir() {
            folders(path);
        } else if shows(&path) && (kind.is_file() || kind.is_symlink() && path.is_file()) {
            out.push(path);
        }
    }
    sort(&mut out);
    out
}

fn sort(paths: &mut [PathBuf]) {
    paths.sort_by_cached_key(|p| (natural_key(&crate::names::of(p)), p.clone()));
}

/// The most photos [`photos_under`] lists and the most folders it reads.
const MOST_UNDER: usize = 10_000;

/// The photos in `folder` and every folder under it: its own first, then each level's, as
/// [`in_folder`] orders them. Hidden folders and links to folders are left out. Ends early, with
/// what it has, once `go_on` says no.
pub fn photos_under(folder: &Path, go_on: impl Fn() -> bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    let mut at = 0;
    while at < folders.len() && out.len() < MOST_UNDER && go_on() {
        let mut inside = Vec::new();
        out.extend(read(&folders[at], is_photo, |f| inside.push(f)));
        sort(&mut inside);
        inside.truncate(MOST_UNDER.saturating_sub(folders.len()));
        folders.extend(inside);
        at += 1;
    }
    out.truncate(MOST_UNDER);
    out
}

/// The picture after `current`, wrapping round; the first when `current` is not in `list`.
pub fn next(list: &[PathBuf], current: Option<&Path>) -> Option<PathBuf> {
    let at = current.and_then(|c| list.iter().position(|p| p == c));
    let i = at.map_or(0, |at| (at + 1) % list.len());
    list.get(i).cloned()
}

/// Shows every picture once before one comes again; the list may change between picks.
#[derive(Clone, Debug, Default)]
pub struct Shuffle {
    /// A hash of each path this round picked.
    picked: HashSet<u64>,
}

impl Shuffle {
    /// One this round has not picked, by `roll`, never `current` while there is another.
    pub fn next(&mut self, list: &[PathBuf], current: Option<&Path>, roll: u32) -> Option<PathBuf> {
        // A folder that is away for a moment leaves the round as it is.
        if list.is_empty() {
            return None;
        }
        if let Some(c) = current
            && self.picked.is_empty()
        {
            self.picked.insert(key(c));
        }
        let path = (self.pick(list, current, roll))
            .or_else(|| {
                self.picked.clear();
                self.pick(list, current, roll)
            })
            .or(list.first())?;
        self.picked.insert(key(path));
        Some(path.clone())
    }

    fn pick<'a>(
        &self,
        list: &'a [PathBuf],
        current: Option<&Path>,
        roll: u32,
    ) -> Option<&'a PathBuf> {
        let left: Vec<&PathBuf> = (list.iter())
            .filter(|p| Some(p.as_path()) != current && !self.picked.contains(&key(p)))
            .collect();
        left.get(roll as usize % left.len().max(1)).copied()
    }
}

fn key(p: &Path) -> u64 {
    let mut h = DefaultHasher::new();
    p.hash(&mut h);
    h.finish()
}

/// A roll for [`Shuffle::next`] that differs from call to call.
pub fn roll() -> u32 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let t = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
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
pub fn quarter_turned(o: Orientation) -> bool {
    use Orientation as O;
    matches!(o, O::Rotate90 | O::Rotate270 | O::Rotate90FlipH | O::Rotate270FlipH)
}

/// `c` turned and flipped by `o`, as `image::DynamicImage::apply_orientation` does.
pub fn oriented(c: reprisekit::raster::Canvas, o: Orientation) -> reprisekit::raster::Canvas {
    if o == Orientation::NoTransforms {
        return c;
    }
    let turn = crate::orient::Orient::from_exif(o.to_exif().into()).expect("one of the eight");
    let size = (c.width, c.height);
    let (w, h) = turn.size(size);
    reprisekit::raster::Canvas::from_pixels(w, h, turn.apply(&c.pixels, size))
}

/// A JPEG's file, which ends in an error past as many scans as the image crate's decoder takes: each
/// goes over the whole picture, and an empty one is ten bytes.
struct Scans<R> {
    file: R,
    left: u8,
    after_ff: bool,
}

impl<R: Read> Read for Scans<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.file.read(buf)?;
        for &b in &buf[..n] {
            if self.after_ff && b == 0xda {
                self.left = self.left.checked_sub(1).ok_or(std::io::ErrorKind::InvalidData)?;
            }
            self.after_ff = b == 0xff;
        }
        Ok(n)
    }
}

/// A JPEG that no decoder may read, as it takes more memory than allowed.
#[derive(Debug)]
pub struct TooLarge;

/// A JPEG decoded at a part of its `full` size, both upright.
pub struct Reduced {
    pub img: image::DynamicImage,
    pub full: (u32, u32),
}

/// At the least of 1/8, 1/4, 1/2 and 1 that reaches `cover` of its upright size, in `pixels` bytes,
/// `all` with its [`jpeg_coefficients`]. None for a JPEG to decode whole.
pub fn jpeg_reduced(
    mut file: impl Read + Seek,
    cover: impl FnOnce(u32, u32) -> Option<(u32, u32)>,
    pixels: u64,
    all: u64,
) -> Option<Result<Reduced, TooLarge>> {
    use jpeg_decoder::{CodingProcess, PixelFormat};
    let held = jpeg_coefficients(&mut file)?;
    file.rewind().ok()?;
    let mut dec = jpeg_decoder::Decoder::new(Scans { file, left: 100, after_ff: false });
    dec.read_info().ok()?;
    let info = dec.info()?;
    let n = match (info.coding_process, info.pixel_format) {
        // Several times the picture is held for it here, and the whole decode holds none of that.
        (CodingProcess::Lossless, _) => return None,
        (_, PixelFormat::L8) => 1,
        (_, PixelFormat::RGB24) => 3,
        _ => return None,
    };
    let turn = (dec.exif_data())
        .and_then(Orientation::from_exif_chunk)
        .unwrap_or(Orientation::NoTransforms);
    let turned = |(w, h)| if quarter_turned(turn) { (h, w) } else { (w, h) };
    let (w, h) = (u32::from(info.width), u32::from(info.height));
    let full = turned((w, h));
    let (cw, ch) = turned(cover(full.0, full.1)?);
    let at = |k: u32| ((w * k).div_ceil(8), (h * k).div_ceil(8));
    let k = [1, 2, 4].into_iter().find(|&k| at(k).0 >= cw && at(k).1 >= ch).unwrap_or(8);
    let (w, h) = at(k);
    let bytes = u64::from(w) * u64::from(h) * n;
    if bytes > pixels || bytes + held > all {
        return Some(Err(TooLarge));
    }
    // The decoder takes a scale when either side reaches the request, so ask for both sides at `k`.
    let (w, h) = dec.scale(w as u16, h as u16).ok()?;
    let (w, h, bytes) = (w.into(), h.into(), dec.decode().ok()?);
    let mut img = match n {
        1 => image::GrayImage::from_raw(w, h, bytes)?.into(),
        _ => image::DynamicImage::from(image::RgbImage::from_raw(w, h, bytes)?),
    };
    img.apply_orientation(turn);
    Some(Ok(Reduced { img, full }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 64x48, red left and blue right, written by cjpeg of libjpeg-turbo 3.2.1 with `-progressive`.
    const PROGRESSIVE: &[u8] = include_bytes!("progressive.jpg");

    fn reduced(jpeg: &[u8], w: u32, h: u32) -> Option<Result<Reduced, TooLarge>> {
        let cover = |fw, fh| (w < fw).then_some((w, h.min(fh)));
        jpeg_reduced(std::io::Cursor::new(jpeg), cover, 64 * 48 * 3, 64 * 48 * 6)
    }

    /// 64x48, white left and black right.
    fn grey() -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::GrayImage::from_fn(64, 48, |x, _| image::Luma([if x < 32 { 255 } else { 0 }]))
            .write_to(&mut out, image::ImageFormat::Jpeg)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn a_jpeg_is_reduced_to_the_smallest_part_that_covers_and_turned_upright() {
        // A big-endian TIFF header and one IFD0 entry: Orientation (0x0112), SHORT, 1, turn right.
        let exif = b"\xff\xe1\0\x22Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        let turned = [&PROGRESSIVE[..2], exif, &PROGRESSIVE[2..]].concat();
        for (name, jpeg, (w, h), size, full) in [
            ("an eighth", PROGRESSIVE, (8, 6), (8, 6), (64, 48)),
            ("a quarter is too low", PROGRESSIVE, (16, 13), (32, 24), (64, 48)),
            ("past half", PROGRESSIVE, (40, 30), (64, 48), (64, 48)),
            ("turned", &turned, (6, 8), (6, 8), (48, 64)),
            ("turned, a quarter is too narrow", &turned, (13, 8), (24, 32), (48, 64)),
            ("grey", &grey(), (16, 12), (16, 12), (64, 48)),
        ] {
            let r = reduced(jpeg, w, h).expect(name).expect(name);
            assert_eq!(((r.img.width(), r.img.height()), r.full), (size, full), "{name}");
            let img = r.img.to_rgb8();
            let (first, last) = (img.get_pixel(0, 0).0, img.get_pixel(size.0 - 1, size.1 - 1).0);
            assert!(first[0] > 0xe0 && last[0] < 0x20, "{name}: {first:?} {last:?}");
        }
    }

    #[test]
    fn a_jpeg_past_its_limits_is_refused_and_one_of_another_kind_is_left_to_the_whole_decode() {
        let patched = |mut jpeg: Vec<u8>, kind: u8, h: u16, w: u16| {
            let sof = jpeg.windows(2).position(|m| m == [0xff, 0xc0] || m == [0xff, 0xc2]).unwrap();
            jpeg[sof + 1] = kind;
            jpeg[sof + 5..sof + 7].copy_from_slice(&h.to_be_bytes());
            jpeg[sof + 7..sof + 9].copy_from_slice(&w.to_be_bytes());
            jpeg
        };
        let progressive = PROGRESSIVE.to_vec();
        let refused = |jpeg: &[u8]| matches!(reduced(jpeg, 8, 6), Some(Err(TooLarge)));
        assert!(refused(&patched(progressive.clone(), 0xc2, 96, 64)), "its coefficients");
        // `n` in all, the last of its ten said again before the EOI.
        let scans = |n: usize| {
            let last = progressive.windows(2).rposition(|m| m == [0xff, 0xda]).unwrap();
            let (jpeg, end) = progressive.split_at(progressive.len() - 2);
            [jpeg, &jpeg[last..].repeat(n - 10), end].concat()
        };
        assert!(reduced(&scans(100), 8, 6).is_some_and(|r| r.is_ok()), "a hundred scans");
        let sequential = patched(progressive.clone(), 0xc0, 2048, 2048);
        assert!(refused(&sequential), "a sequential one's pixels at an eighth");
        for (name, jpeg) in [
            ("lossless", patched(grey(), 0xc3, 2048, 2048)),
            ("cut short", progressive[..progressive.len() * 2 / 3].to_vec()),
            ("a scan too many", scans(101)),
            ("no JPEG", b"BM".to_vec()),
        ] {
            assert!(reduced(&jpeg, 8, 6).is_none(), "{name}");
        }
        assert!(reduced(PROGRESSIVE, 64, 48).is_none(), "as large as the picture");
    }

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
            assert_eq!((got.width, got.height), want.dimensions(), "orientation {v}");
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
        for f in ["b10.JPG", "B2.png", "a.gif", "notes.txt", ".hidden.png", "c.dib"] {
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
        for f in ["2024/sea 10.jpg", "2024/sea 2.jpg", "2024/may/a.HEIC"] {
            std::fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
            std::fs::write(dir.join(f), b"").unwrap();
        }
        for f in ["2025", ".thumbs"] {
            std::fs::create_dir(dir.join(f)).unwrap();
            std::fs::write(dir.join(f).join("b.png"), b"").unwrap();
        }
        std::os::unix::fs::symlink(dir, dir.join("loop")).unwrap();
        let in_order = ["2024/sea 2.jpg", "2024/sea 10.jpg", "2025/b.png", "2024/may/a.HEIC"];
        assert_eq!(photos_under(dir, || true), in_order.map(|f| dir.join(f)));
        std::fs::write(dir.join("z.png"), b"").unwrap();
        assert_eq!(photos_under(dir, || true)[0], dir.join("z.png"));
        assert!(photos_under(&dir.join("gone"), || true).is_empty());
        let read = std::cell::Cell::new(0);
        let twice = || read.replace(read.get() + 1) < 2;
        let first_two = ["z.png", "2024/sea 2.jpg", "2024/sea 10.jpg"];
        assert_eq!(photos_under(dir, twice), first_two.map(|f| dir.join(f)));
    }

    #[test]
    fn a_listing_asks_the_drive_about_no_picture_but_a_link() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("shut");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("a.png"), b"").unwrap();
        std::os::unix::fs::symlink(dir.join("a.png"), dir.join("link.png")).unwrap();
        assert_eq!(in_folder(&dir), ["a.png", "link.png"].map(|f| dir.join(f)));
        let mode = |m| std::fs::set_permissions(&dir, PermissionsExt::from_mode(m)).unwrap();
        // No entry can be looked up, so only the type in the listing tells a picture.
        mode(0o644);
        let (found, looks) = (in_folder(&dir), dir.join("a.png").metadata().is_ok());
        mode(0o755);
        if looks {
            return; // root looks up everything
        }
        assert_eq!(found, [dir.join("a.png")]);
    }

    fn list() -> Vec<PathBuf> {
        ["a.jpg", "b.png", "c.bmp"].map(PathBuf::from).to_vec()
    }

    #[test]
    fn in_order_the_next_by_name_wraps_around() {
        let l = list();
        assert_eq!(next(&l, None), Some("a.jpg".into()));
        assert_eq!(next(&l, Some(Path::new("a.jpg"))), Some("b.png".into()));
        assert_eq!(next(&l, Some(Path::new("c.bmp"))), Some("a.jpg".into()));
        assert_eq!(next(&l, Some(Path::new("gone.jpg"))), Some("a.jpg".into()));
        assert_eq!(next(&[], None), None);
    }

    /// `n` picks of `s` from `l` after `current`, each from its own roll.
    fn picks(
        s: &mut Shuffle,
        l: &[PathBuf],
        current: &mut Option<PathBuf>,
        rolls: &mut u32,
        n: usize,
    ) -> Vec<PathBuf> {
        (0..n)
            .map(|_| {
                *rolls = rolls.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let p = s.next(l, current.as_deref(), *rolls >> 16).unwrap();
                assert_ne!(Some(&p), current.as_ref(), "never twice in a row");
                *current = Some(p.clone());
                p
            })
            .collect()
    }

    #[test]
    fn shuffled_shows_every_picture_once_a_round_each_in_a_new_order() {
        let l: Vec<PathBuf> = (0..34).map(|i| format!("{i:02}.jpg").into()).collect();
        let (mut s, mut current, mut rolls) = (Shuffle::default(), None, 1);
        let mut rounds = Vec::new();
        for round in 0..20 {
            let order = picks(&mut s, &l, &mut current, &mut rolls, l.len());
            let mut sorted = order.clone();
            sorted.sort();
            assert_eq!(sorted, l, "round {round} holds each once");
            assert!(!rounds.contains(&order), "round {round} is a new order");
            rounds.push(order);
        }
    }

    #[test]
    fn a_shuffle_begun_on_a_picture_leaves_it_for_the_next_round() {
        let l = list();
        for roll in 0..20 {
            let mut s = Shuffle::default();
            let b = PathBuf::from("b.png");
            let first = s.next(&l, Some(&b), roll).unwrap();
            let second = s.next(&l, Some(&first), roll).unwrap();
            assert!(![&first, &second].contains(&&b), "roll {roll}");
        }
    }

    #[test]
    fn a_shuffled_folder_may_gain_and_lose_pictures_within_a_round() {
        let mut l: Vec<PathBuf> = ["a", "b", "c", "d"].map(PathBuf::from).to_vec();
        let (mut s, mut current, mut rolls) = (Shuffle::default(), None, 7);
        let mut seen = picks(&mut s, &l, &mut current, &mut rolls, 2);
        let gone = l.iter().find(|p| !seen.contains(p)).cloned().unwrap();
        l.retain(|p| *p != gone);
        l.push("e".into());
        seen.extend(picks(&mut s, &l, &mut current, &mut rolls, 2));
        seen.sort();
        l.sort();
        assert_eq!(seen, l, "the rest of the round, the new picture in it");
    }

    #[test]
    fn a_shuffle_of_one_or_no_picture() {
        let mut s = Shuffle::default();
        let one = [PathBuf::from("a.jpg")];
        assert_eq!(s.next(&one, None, 5), Some("a.jpg".into()));
        assert_eq!(s.next(&one, Some(&one[0]), 5), Some("a.jpg".into()));
        assert_eq!(s.next(&[], Some(&one[0]), 5), None);
    }

    #[test]
    fn an_empty_list_leaves_the_round_as_it_is() {
        let list: Vec<PathBuf> = ["a", "b", "c"].map(PathBuf::from).to_vec();
        let mut s = Shuffle::default();
        let first = s.next(&list, None, 1).unwrap();
        let second = s.next(&list, Some(&first), 1).unwrap();
        assert_eq!(s.next(&[], Some(&second), 1), None);
        let third = s.next(&list, Some(&second), 1).unwrap();
        assert!(third != first && third != second, "the round goes on");
    }
}
