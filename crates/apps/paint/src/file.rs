//! Reading and writing pictures. Anything `repriseapp::decode` reads opens; PNG, JPEG, JPEG XL
//! and BMP save through `reprisefs::stillfile`, the type following the name's extension.

use crate::bitmap::Bitmap;
use repriseapp::decode::{Budget, Decoders, Unread};
use repriseconf::config::{ScreenshotConfig, ShotFormat};
use reprisefs::stillfile::{self, Pixels, PngLevel, Still};
use reprisekit::tr;
use std::path::Path;

pub const DEFAULT_QUALITY: u8 = 90;

/// Save As's types in its list's order, JPEG at `quality`. PNG saves at the default level and
/// JPEG XL at `[screenshot]`'s default JPEG XL settings.
pub fn save_types(quality: u8) -> [Still; 4] {
    let jxl = ScreenshotConfig {
        format: ShotFormat::Jxl,
        ..Default::default()
    };
    [
        Still::Png(PngLevel::Default),
        Still::Jpg(quality),
        jxl.still(),
        Still::Bmp,
    ]
}

/// The type a file named `path` saves as, JPEG at `quality`; None for a type Paint does not save.
pub fn still_of(path: &Path, quality: u8) -> Option<Still> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let at = match ext.as_str() {
        "png" => 0,
        "jpg" | "jpeg" | "jpe" => 1,
        "jxl" => 2,
        "bmp" | "dib" => 3,
        _ => return None,
    };
    Some(save_types(quality)[at])
}

/// `bytes` as a picture, turned upright by its Exif orientation, transparent pixels on white.
pub fn decode(bytes: &[u8]) -> Result<Bitmap, String> {
    decode_with(&Decoders::default_set(), bytes)
}

/// [`decode`] by `decoders`.
pub fn decode_with(decoders: &Decoders, bytes: &[u8]) -> Result<Bitmap, String> {
    let d = decoders
        .decode(bytes, (u32::MAX, u32::MAX), Budget::viewer())
        .map_err(|e| match e {
            Unread::TooLarge => tr!("picture-too-large"),
            Unread::Unreadable => tr!("unreadable"),
        })?;
    Ok(Bitmap::from_canvas(&d.canvas))
}

/// The picture in the regular file `path`; a FIFO or device is refused, never opened to read.
pub fn load(path: &Path) -> Result<Bitmap, String> {
    let cap = Budget::viewer().file;
    let bytes = reprisefs::ops::read_regular(path, cap).map_err(|e| match e.kind() {
        std::io::ErrorKind::FileTooLarge => tr!("picture-too-large"),
        _ => e.to_string(),
    })?;
    decode(&bytes)
}

/// `img` encoded `how`. Blocking: a JPEG XL takes seconds.
pub fn encode(img: &Bitmap, how: &Still) -> Result<Vec<u8>, String> {
    let (w, h) = (img.w as u32, img.h as u32);
    stillfile::encode(Pixels::Rgb(&img.to_rgb()), w, h, how).map_err(|e| e.to_string())
}

/// Writes an encoded picture to `path` so a failed save leaves the old file whole
/// ([`reprisefs::ops::write_document`]).
pub fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    reprisefs::ops::write_document(path, bytes).map_err(|e| e.to_string())
}

/// [`encode`], then [`write`].
#[cfg(test)]
pub fn save(img: &Bitmap, path: &Path, how: &Still) -> Result<(), String> {
    write(path, &encode(img, how)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bitmap::{BLACK, WHITE};
    use image::ImageEncoder;

    fn sample() -> Bitmap {
        let mut b = Bitmap::new(5, 3, WHITE);
        b.set(0, 0, BLACK);
        b.set(4, 2, 0xFF12_3456);
        b
    }

    const PNG: Still = Still::Png(PngLevel::Default);

    #[test]
    fn png_and_bmp_round_trip_exactly() {
        let dir = tempfile::tempdir().unwrap();
        for how in [PNG, Still::Bmp] {
            let path = dir.path().join(format!("pic.{}", how.extension()));
            save(&sample(), &path, &how).unwrap();
            assert_eq!(still_of(&path, DEFAULT_QUALITY), Some(how));
            assert_eq!(load(&path).unwrap(), sample(), "{how:?}");
        }
    }

    #[test]
    fn jpeg_keeps_the_size_and_quality_changes_the_bytes() {
        let mut noisy = Bitmap::new(32, 32, 0xFF33_6699);
        for i in 0..noisy.px.len() {
            noisy.px[i] ^= (i as u32).wrapping_mul(2_654_435_761) & 0x003F_3F3F;
        }
        let low = encode(&noisy, &Still::Jpg(10)).unwrap();
        let high = encode(&noisy, &Still::Jpg(100)).unwrap();
        assert!(low.len() < high.len());
        let back = decode(&high).unwrap();
        assert_eq!((back.w, back.h), (32, 32));
    }

    #[test]
    fn a_save_replaces_the_file_and_keeps_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pic.png");
        std::fs::write(&path, b"old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        save(&sample(), &path, &PNG).unwrap();
        assert_eq!(load(&path).unwrap(), sample());
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o640);
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            1,
            "no temporary file left"
        );
    }

    #[test]
    fn a_save_through_a_symlink_writes_its_target() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("shared")).unwrap();
        let real = dir.path().join("shared/logo.png");
        let link = dir.path().join("logo.png");
        std::fs::write(&real, b"old").unwrap();
        std::os::unix::fs::symlink("shared/logo.png", &link).unwrap();
        save(&sample(), &link, &PNG).unwrap();
        let lstat = std::fs::symlink_metadata(&link).unwrap();
        assert!(lstat.file_type().is_symlink(), "the link stays a link");
        assert_eq!(load(&real).unwrap(), sample());
    }

    #[test]
    fn a_new_file_gets_the_mode_any_new_file_gets() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let probe = dir.path().join("probe");
        std::fs::File::create(&probe).unwrap();
        let path = dir.path().join("pic.png");
        save(&sample(), &path, &PNG).unwrap();
        assert_eq!(mode(&path), mode(&probe));
    }

    /// An 8x4 JPEG, left half red and right half blue, tagged Exif orientation 6: shown turned a
    /// quarter clockwise, 4x8 with red on top.
    #[test]
    fn a_jpeg_tagged_to_turn_opens_upright() {
        let img = image::RgbImage::from_fn(8, 4, |x, _| {
            image::Rgb(if x < 4 { [255, 0, 0] } else { [0, 0, 255] })
        });
        // A big-endian TIFF header and one IFD entry: Orientation (0x0112), SHORT, count 1, value 6.
        let exif = [
            b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0,
            0,
        ];
        let mut bytes = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 100);
        enc.set_exif_metadata(exif.to_vec()).unwrap();
        enc.write_image(img.as_raw(), 8, 4, image::ExtendedColorType::Rgb8)
            .unwrap();
        let b = decode(&bytes).unwrap();
        assert_eq!((b.w, b.h), (4, 8));
        let [_, r, _, bl] = b.get(1, 1).unwrap().to_be_bytes();
        assert!(r > 200 && bl < 60, "top is red");
        let [_, r, _, bl] = b.get(1, 6).unwrap().to_be_bytes();
        assert!(r < 60 && bl > 200, "bottom is blue");
    }

    #[test]
    fn extensions_pick_the_type() {
        let of = |p: &str| still_of(Path::new(p), 75);
        assert_eq!(of("/home/u/a.JPEG"), Some(Still::Jpg(75)));
        assert_eq!(of("/home/u/a.dib"), Some(Still::Bmp));
        assert!(matches!(of("/home/u/a.jxl"), Some(Still::Jxl(_))));
        assert_eq!(of("/home/u/a.gif"), None);
        assert_eq!(of("/home/u/a"), None);
    }
}
