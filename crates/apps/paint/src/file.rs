//! Reading and writing pictures, through `repriseapp::decode` and `reprisefs::stillfile`.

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
use std::fs::Metadata;
use std::io;
use std::path::Path;

/// Upright by its Exif orientation.
pub fn decode(bytes: &[u8]) -> Result<Bitmap, String> {
    decode_with(&Decoders::viewer_set(), bytes)
}

pub fn decode_with(decoders: &Decoders, bytes: &[u8]) -> Result<Bitmap, String> {
    decode_canvas(decoders, bytes).map(|c| Bitmap::from_canvas(&c))
}

pub fn decode_canvas(decoders: &Decoders, bytes: &[u8]) -> Result<Canvas, String> {
    decoders.decode(bytes, (u32::MAX, u32::MAX), Budget::viewer()).map(|d| d.canvas).map_err(unread)
}

fn unread(why: Unread) -> String {
    match why {
        Unread::TooLarge => tr!("picture-too-large"),
        Unread::Unreadable => tr!("unreadable"),
        Unread::NoDecoder => tr!("no-heic-decoder"),
    }
}

/// The picture in the regular file `path`, to edit, and the file's stamp. A save carries what the
/// file says about it, but for what can hold the picture as it was ([`orient::without_pictures`]).
pub fn open(path: &Path) -> Result<(Doc, Option<Stamp>), String> {
    open_with(&Decoders::viewer_set(), path)
}

pub fn open_with(decoders: &Decoders, path: &Path) -> Result<(Doc, Option<Stamp>), String> {
    let stamp = Stamp::of(path);
    let bytes = read(path)?;
    Ok((doc_of(decoders, &bytes)?, stamp.map(|s| s.holding(&bytes))))
}

/// The picture of recovery file `path`. Others may write in its folder, so it follows no link there.
pub fn recovered(path: &Path) -> Result<Doc, String> {
    let at = reprisefs::recovery::at(path);
    let bytes = reprisefs::ops::read_regular_nofollow(&at, Budget::viewer().file).map_err(why)?;
    doc_of(&Decoders::viewer_set(), &bytes)
}

fn doc_of(decoders: &Decoders, bytes: &[u8]) -> Result<Doc, String> {
    let d = decoders.decode_to_save(bytes, Budget::viewer()).map_err(unread)?;
    let mut doc = Doc::new(Bitmap::from_canvas(&d.canvas));
    doc.profile = d.profile;
    doc.exif = exif::tiff_of(bytes).and_then(|tiff| orient::without_pictures(&tiff));
    doc.text = PhotoText::of(bytes);
    doc.dpi = decode::dpi(bytes);
    doc.untold = Some(Untold {
        exif: exif::Fate::of(bytes),
        profile: decode::profile_lost(bytes),
        animated: decode::animated(bytes),
        deep: deep(bytes),
    });
    Ok(doc)
}

/// Whether `bytes` are a PNG of 16 bits a channel, by its IHDR's bit depth.
fn deep(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.get(24) == Some(&16)
}

/// Without its Exif and color profile.
pub fn load(path: &Path) -> Result<Bitmap, String> {
    decode(&read(path)?)
}

/// A FIFO or device is refused, never opened to read.
fn read(path: &Path) -> Result<Vec<u8>, String> {
    reprisefs::ops::read_regular(path, Budget::viewer().file).map_err(why)
}

fn why(e: io::Error) -> String {
    use io::ErrorKind;
    match e.kind() {
        ErrorKind::FileTooLarge => tr!("picture-too-large"),
        ErrorKind::NotFound => tr!("read-not-found"),
        ErrorKind::PermissionDenied => tr!("read-denied"),
        ErrorKind::InvalidInput | ErrorKind::IsADirectory => tr!("read-not-a-file"),
        _ => reprisekit::ioerr::why(&e),
    }
}

/// PNG and JPEG XL keep the transparency, JPEG and BMP draw it on white. Blocking: a JPEG XL takes
/// seconds.
pub fn encode(img: &Bitmap, how: &Still, profile: Option<&[u8]>) -> Result<Coded, String> {
    let (w, h) = (img.w as u32, img.h as u32);
    let encoded = match img.opaque() {
        true => stillfile::encode_in(Pixels::Rgb(&img.to_rgb()), w, h, how, profile),
        false => stillfile::encode_in(Pixels::Rgba(img.to_rgba().as_raw()), w, h, how, profile),
    };
    encoded.map_err(|e| e.text())
}

/// What a picture's file says about it.
#[derive(Clone, Debug, Default)]
pub struct Said {
    exif: Option<Vec<u8>>,
    text: PhotoText,
    profile: Embedded,
    dpi: Option<u32>,
}

impl Said {
    pub fn of(doc: &Doc) -> Said {
        let Doc { exif, text, profile, dpi, .. } = doc;
        Said { exif: exif.clone(), text: text.clone(), profile: profile.clone(), dpi: *dpi }
    }

    /// For a file of a part of the picture, which tells nothing else about the whole.
    pub fn color_of(doc: &Doc) -> Said {
        Said { profile: doc.profile.clone(), ..Said::default() }
    }
}

/// Carries what was `said` where the type can hold it, the Exif set to upright at `img`'s size.
pub fn encode_with(
    img: &Bitmap,
    how: &Still,
    said: &Said,
    encode: Encoder,
) -> Result<Coded, String> {
    let size = (img.w as u32, img.h as u32);
    encode(img, how, said.profile.rgb()).map(|coded| {
        let bytes = decode::with_dpi(said.profile.carried(coded.bytes), said.dpi);
        let bytes = said.text.carried(bytes, how);
        Coded { bytes: exif::carried(bytes, how, said.exif.as_deref(), size), ..coded }
    })
}

/// Writes an encoded picture over `there` at `path` so a failed save leaves the old file whole
/// ([`reprisefs::ops::write_document`]). The written file's stamp.
pub fn write(path: &Path, there: Option<&Metadata>, bytes: &[u8]) -> io::Result<Option<Stamp>> {
    let written = reprisefs::ops::write_document(path, there, bytes)?;
    Ok(written.map(|m| Stamp::from(Seen::of(&m)).holding(bytes)))
}

#[cfg(test)]
pub fn save(img: &Bitmap, path: &Path, how: &Still) -> Result<(), String> {
    let why = |e| reprisefs::ops::save_why(path, &e);
    let there = reprisefs::ops::stat_there(path).map_err(why)?;
    write(path, there.as_ref(), &encode(img, how, None)?.bytes).map(drop).map_err(why)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bitmap::{BLACK, TRANSPARENT, WHITE, over};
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
    fn a_jpeg_tagged_to_turn_opens_upright() {
        let b = decode(reprisebus::testbus::TURNED).unwrap();
        assert_eq!((b.w, b.h), (4, 8));
        let [_, r, _, bl] = b.get(1, 1).unwrap().to_be_bytes();
        assert!(r > 200 && bl < 60, "top is red");
        let [_, r, _, bl] = b.get(1, 6).unwrap().to_be_bytes();
        assert!(r < 60 && bl > 200, "bottom is blue");
    }
}
