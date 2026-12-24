//! Reading and writing pictures. Anything `repriseapp::decode` reads opens; PNG, JPEG, JPEG XL
//! and BMP save through `reprisefs::stillfile`.

use crate::bitmap::Bitmap;
use crate::doc::{Doc, Untold};
use crate::files::Encoder;
use repriseapp::decode::{self, Budget, Decoders, Unread};
use repriseapp::stamp::{Seen, Stamp};
use reprisefs::exif;
use reprisefs::icc::Embedded;
use reprisefs::orient;
use reprisefs::phototext::PhotoText;
use reprisefs::stillfile::{self, Coded, Pixels, Still};
use reprisekit::raster::Canvas;
use reprisekit::tr;
use std::path::Path;

/// `bytes` as a picture, turned upright by its Exif orientation.
pub fn decode(bytes: &[u8]) -> Result<Bitmap, String> {
    decode_with(&Decoders::viewer_set(), bytes)
}

/// [`decode`] by `decoders`.
pub fn decode_with(decoders: &Decoders, bytes: &[u8]) -> Result<Bitmap, String> {
    decode_canvas(decoders, bytes).map(|c| Bitmap::from_canvas(&c))
}

/// [`decode_with`]'s picture as the canvas it was decoded to.
pub fn decode_canvas(decoders: &Decoders, bytes: &[u8]) -> Result<Canvas, String> {
    decoders
        .decode(bytes, (u32::MAX, u32::MAX), Budget::viewer())
        .map(|d| d.canvas)
        .map_err(unread)
}

fn unread(why: Unread) -> String {
    match why {
        Unread::TooLarge => tr!("picture-too-large"),
        Unread::Unreadable => tr!("unreadable"),
        Unread::NoDecoder => tr!("no-heic-decoder"),
    }
}

/// The picture in the regular file `path`, to edit: a save of it carries the file's color profile,
/// its Exif but for what can hold the picture as it was ([`orient::without_pictures`]) and its
/// words. With the file's stamp.
pub fn open(path: &Path) -> Result<(Doc, Option<Stamp>), String> {
    open_with(&Decoders::viewer_set(), path)
}

/// [`open`] by `decoders`.
pub fn open_with(decoders: &Decoders, path: &Path) -> Result<(Doc, Option<Stamp>), String> {
    let stamp = Stamp::of(path);
    let bytes = read(path)?;
    let d = decoders
        .decode_to_save(&bytes, Budget::viewer())
        .map_err(unread)?;
    let mut doc = Doc::new(Bitmap::from_canvas(&d.canvas));
    doc.profile = d.profile;
    doc.exif = exif::tiff_of(&bytes).and_then(|tiff| orient::without_pictures(&tiff));
    doc.text = PhotoText::of(&bytes);
    doc.untold = Some(Untold {
        exif: exif::Fate::of(&bytes),
        profile: decode::profile_lost(&bytes, &doc.profile),
    });
    Ok((doc, stamp.map(|s| s.holding(&bytes))))
}

/// The picture in the regular file `path`, without its Exif and color profile.
pub fn load(path: &Path) -> Result<Bitmap, String> {
    decode(&read(path)?)
}

/// The regular file `path`; a FIFO or device is refused, never opened to read.
fn read(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::ErrorKind;
    let cap = Budget::viewer().file;
    reprisefs::ops::read_regular(path, cap).map_err(|e| match e.kind() {
        ErrorKind::FileTooLarge => tr!("picture-too-large"),
        ErrorKind::NotFound => tr!("read-not-found"),
        ErrorKind::PermissionDenied => tr!("read-denied"),
        ErrorKind::InvalidInput | ErrorKind::IsADirectory => tr!("read-not-a-file"),
        _ => e.to_string(),
    })
}

/// `img` in the color `profile` encoded `how`: PNG and JPEG XL keep its transparency, JPEG and BMP
/// draw it on white. Blocking: a JPEG XL takes seconds.
pub fn encode(img: &Bitmap, how: &Still, profile: Option<&[u8]>) -> Result<Coded, String> {
    let (w, h) = (img.w as u32, img.h as u32);
    let encoded = match img.opaque() {
        true => stillfile::encode_in(Pixels::Rgb(&img.to_rgb()), w, h, how, profile),
        false => stillfile::encode_in(Pixels::Rgba(img.to_rgba().as_raw()), w, h, how, profile),
    };
    encoded.map_err(|e| e.to_string())
}

/// What a picture's file says about it, for a save to carry.
#[derive(Clone, Debug, Default)]
pub struct Said {
    exif: Option<Vec<u8>>,
    text: PhotoText,
    profile: Embedded,
}

impl Said {
    pub fn of(doc: &Doc) -> Said {
        Said {
            exif: doc.exif.clone(),
            text: doc.text.clone(),
            profile: doc.profile.clone(),
        }
    }
}

/// `img` encoded `how` by `encode`, carrying what was `said` of it where that type can hold it, the
/// Exif set to say the picture is upright at its size as it is.
pub fn encode_with(
    img: &Bitmap,
    how: &Still,
    said: &Said,
    encode: Encoder,
) -> Result<Coded, String> {
    let size = (img.w as u32, img.h as u32);
    encode(img, how, said.profile.rgb()).map(|coded| Coded {
        bytes: exif::carried(
            said.text.carried(coded.bytes, how),
            how,
            said.exif.as_deref(),
            size,
        ),
        ..coded
    })
}

/// Writes an encoded picture to `path` so a failed save leaves the old file whole
/// ([`reprisefs::ops::write_document`]). The written file's stamp.
pub fn write(path: &Path, bytes: &[u8]) -> Result<Option<Stamp>, String> {
    let written = reprisefs::ops::write_document_stat(path, bytes).map_err(|e| e.to_string())?;
    Ok(written.map(|m| Stamp::from(Seen::of(&m)).holding(bytes)))
}

/// [`encode`], then [`write`].
#[cfg(test)]
pub fn save(img: &Bitmap, path: &Path, how: &Still) -> Result<(), String> {
    write(path, &encode(img, how, None)?.bytes).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bitmap::{BLACK, TRANSPARENT, WHITE, over};
    use image::ImageEncoder;
    use reprisefs::stillfile::PngLevel;

    fn sample() -> Bitmap {
        let mut b = Bitmap::new(5, 3, WHITE);
        b.set(0, 0, BLACK);
        b.set(4, 2, 0xFF12_3456);
        b
    }

    const PNG: Still = Still::Png(PngLevel::Default);

    #[test]
    fn a_missing_file_or_a_folder_is_worded_not_given_as_the_os_error() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(&dir.path().join("g")), Err(tr!("read-not-found")));
        assert_eq!(load(dir.path()), Err(tr!("read-not-a-file")));
    }

    #[test]
    fn png_and_bmp_round_trip_exactly() {
        let dir = tempfile::tempdir().unwrap();
        for how in [PNG, Still::Bmp] {
            let path = dir.path().join(format!("pic.{}", how.extension()));
            save(&sample(), &path, &how).unwrap();
            assert_eq!(repriseapp::saveas::still_of(&path, 90), Some(how));
            assert_eq!(load(&path).unwrap(), sample(), "{how:?}");
        }
    }

    #[test]
    fn png_keeps_transparency_and_bmp_draws_it_on_white() {
        let dir = tempfile::tempdir().unwrap();
        let mut pic = sample();
        pic.set(1, 0, TRANSPARENT);
        pic.set(2, 0, 0x80FF_0000);
        let png = dir.path().join("pic.png");
        save(&pic, &png, &PNG).unwrap();
        assert_eq!(load(&png).unwrap(), pic);
        let bmp = dir.path().join("pic.bmp");
        save(&pic, &bmp, &Still::Bmp).unwrap();
        let flat = load(&bmp).unwrap();
        assert_eq!(flat.get(1, 0), Some(WHITE));
        assert_eq!(flat.get(2, 0), Some(over(0x80FF_0000, WHITE)));
    }

    #[test]
    fn jpeg_keeps_the_size_and_quality_changes_the_bytes() {
        let mut noisy = Bitmap::new(32, 32, 0xFF33_6699);
        for i in 0..noisy.px.len() {
            noisy.px[i] ^= (i as u32).wrapping_mul(2_654_435_761) & 0x003F_3F3F;
        }
        let low = encode(&noisy, &Still::Jpg(10), None).unwrap().bytes;
        let high = encode(&noisy, &Still::Jpg(100), None).unwrap().bytes;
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
}
