//! A picture file's Exif: found in a JPEG, PNG, JPEG XL, HEIC, AVIF or TIFF and put into a copy
//! coded again. The TIFF it holds is read and changed by [`crate::orient`].

use crate::heif;
use crate::icc::{Source, bytes_at};
use crate::imagesize::{JXL_CONTAINER, is_jxl};
use crate::orient;
use crate::phototext::Loss;
use crate::pngturn::{chunk, is_png, png_exif, with_chunks};
use crate::stillfile::Still;
use crate::tifftext;
use std::borrow::Cow;

/// The most bytes of Exif read or carried; a PNG or JPEG XL may state any size.
pub const MOST: usize = 16 << 20;

/// What a copy of a file does with its Exif.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fate {
    /// The file holds none.
    #[default]
    None,
    /// A JPEG, PNG or JPEG XL copy keeps it.
    Kept,
    /// It cannot be read (a compressed JPEG XL box, a wrong CRC, an IFD0 that does not parse, more
    /// than [`MOST`]), so every copy loses it.
    Lost,
}

impl Fate {
    pub fn of(file: &[u8]) -> Fate {
        match find(file) {
            None => Fate::None,
            Some(Ok(tiff)) if orient::upright_exif(&tiff, (1, 1)).is_some() => Fate::Kept,
            Some(_) => Fate::Lost,
        }
    }

    /// Whether a copy coded `how` lacks Exif the file holds.
    pub fn lost_in(self, how: &Still) -> bool {
        match self {
            Fate::None => false,
            Fate::Kept => *how == Still::Bmp,
            Fate::Lost => true,
        }
    }
}

/// What a copy of a picture file lacks of what the file says about the picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lost {
    pub profile: bool,
    pub exif: bool,
    pub text: Loss,
}

impl Lost {
    /// The `$lost` (color profile and Exif) and `$text` selectors of the message that words it.
    pub fn selectors(self) -> (&'static str, &'static str) {
        let lost = match (self.profile, self.exif) {
            (true, true) => "both",
            (true, false) => "profile",
            (false, true) => "exif",
            (false, false) => "none",
        };
        let text = match self.text {
            Loss::None => "none",
            Loss::Part => "part",
            Loss::All => "all",
        };
        (lost, text)
    }
}

/// The Exif TIFF `file` holds: a JPEG's first Exif segment, a PNG's first eXIf chunk, what
/// [`apart`] finds. Err for an eXIf with a wrong CRC and one that cannot be read or is of more than
/// [`MOST`] bytes.
fn find(file: &[u8]) -> Option<Result<Cow<'_, [u8]>, ()>> {
    if orient::is_jpeg(file) {
        return orient::jpeg_exif(file).map(|tiff| Ok(tiff.into()));
    }
    if is_png(file) {
        return png_exif(file).map(|tiff| tiff.map(Cow::from));
    }
    apart(file, MOST).map(|tiff| tiff.map(Cow::from))
}

/// The Exif TIFF, of up to `most` bytes, of a file that may keep it anywhere: a JPEG XL's Exif box,
/// a HEIC's or AVIF's Exif item, or the tags of a TIFF picture that say something about it.
fn apart(file: &(impl Source + ?Sized), most: usize) -> Option<Result<Vec<u8>, ()>> {
    let start = bytes_at(file, 0, 12)?;
    let body = if start == JXL_CONTAINER {
        jxl_box(file, *b"Exif", most)?
    } else if start[4..8] == *b"ftyp" {
        heif::item(file, heif::Item::Exif, most)?
    } else {
        return tifftext::exif(file, most);
    };
    // The offset of the TIFF after these 4 bytes.
    let tiff = body.and_then(|mut body| {
        let skip = body.first_chunk().map(|b| u32::from_be_bytes(*b) as usize);
        let at = skip
            .and_then(|s| s.checked_add(4))
            .filter(|&at| at < body.len());
        Ok(body.split_off(at.ok_or(())?))
    });
    Some(tiff)
}

/// What the first box `kind` of a JPEG XL container `file` holds; Err for a compressed one and one
/// of more than `most` bytes.
pub(crate) fn jxl_box(
    file: &(impl Source + ?Sized),
    kind: [u8; 4],
    most: usize,
) -> Option<Result<Vec<u8>, ()>> {
    bytes_at(file, 0, JXL_CONTAINER.len()).filter(|b| b == JXL_CONTAINER)?;
    heif::top_boxes(file).find_map(|(k, at)| {
        let packed = k == *b"brob" && bytes_at(file, at.start, 4)? == kind;
        if k != kind && !packed {
            return None;
        }
        let len = usize::try_from(at.end - at.start).ok();
        let len = len.filter(|&n| n <= most && !packed);
        Some(len.and_then(|n| bytes_at(file, at.start, n)).ok_or(()))
    })
}

/// The boxes a JPEG XL container put around a codestream here starts with.
const JXL_START: &[u8] = b"\0\0\0\x0cJXL \r\n\x87\n\0\0\0\x14ftypjxl \0\0\0\0jxl ";

/// The JPEG XL `bytes`, a codestream or a container this made, with a box `kind` of `body` ahead
/// of its codestream.
pub(crate) fn with_jxl_box(bytes: &[u8], kind: [u8; 4], body: &[u8]) -> Option<Vec<u8>> {
    let len = u32::try_from(8 + body.len()).ok()?.to_be_bytes();
    if let Some(rest) = bytes.strip_prefix(JXL_START) {
        return Some([JXL_START, &len, &kind, body, rest].concat());
    }
    let code = u32::try_from(8 + bytes.len()).unwrap_or(0).to_be_bytes();
    let bare = bytes.starts_with(&[0xff, 0x0a]);
    bare.then(|| [JXL_START, &len, &kind, body, &code, b"jxlc", bytes].concat())
}

/// [`tiff_of`] for the first bytes of a file, in a JPEG, PNG or JPEG XL: a TIFF's values and a
/// HEIC's Exif may lie past them.
pub fn tiff_in_head(head: &[u8]) -> Option<Cow<'_, [u8]>> {
    let ahead = orient::is_jpeg(head) || is_png(head) || is_jxl(head);
    ahead.then(|| tiff_of(head)).flatten()
}

/// The Exif TIFF `file` holds, when it can be read ([`find`]).
pub fn tiff_of(file: &[u8]) -> Option<Cow<'_, [u8]>> {
    find(file)?.ok()
}

/// `bytes`, coded `how`, holding Exif `tiff`: in a JPEG's APP1 segment, a PNG's eXIf chunk after
/// IHDR, or an Exif box ahead of a JPEG XL codestream put in a container. None for a BMP, which
/// has no place for it, or a JPEG whose segment would pass 64 KiB.
pub fn with_exif(bytes: &[u8], how: &Still, tiff: &[u8]) -> Option<Vec<u8>> {
    match how {
        Still::Jpg(_) => orient::with_segment(bytes, &orient::exif_app1(tiff)?),
        Still::Png(_) => with_chunks(bytes, &[chunk(*b"eXIf", tiff)?]),
        Still::Jxl(_) => with_jxl_box(bytes, *b"Exif", &[&[0; 4], tiff].concat()),
        Still::Bmp => None,
    }
}

/// `bytes`, a picture coded `how` upright at `size`, holding its source's Exif `tiff` set to say
/// so; as they are when `how` has no place for it or it cannot be read.
pub fn carried(bytes: Vec<u8>, how: &Still, tiff: Option<&[u8]>, size: (u32, u32)) -> Vec<u8> {
    tiff.and_then(|tiff| orient::upright_exif(tiff, size))
        .and_then(|tiff| with_exif(&bytes, how, &tiff))
        .unwrap_or(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stillfile::{Jxl, Pixels, PngLevel, encode};

    const JXL: Still = Still::Jxl(Jxl {
        lossless: false,
        quality: 90,
        effort: 7,
    });

    #[test]
    fn a_copy_of_a_heic_or_tiff_has_its_date_and_words_and_one_of_broken_exif_says_so() {
        use crate::phototext::{Loss, PhotoText};
        let xmp = b"<rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>\
            <rdf:Description xmlns:dc='http://purl.org/dc/elements/1.1/' dc:creator='Eva'/>\
            </rdf:RDF>";
        let tags = vec![(0x2bc, 1, xmp.len() as u32, xmp.to_vec())];
        let tiff = tifftext::tests::photo(true, 0, tags);
        let small = tifftext::exif(&tiff[..], MOST).unwrap().unwrap();
        let item = [&[0, 0, 0, 6][..], b"Exif\0\0", &small].concat();
        let heic = heif::tests::heic(&item, xmp, 9);
        for (file, name) in [(&tiff, "tiff"), (&heic, "heic")] {
            assert_eq!(Fate::of(file), Fate::Kept, "{name}");
            let words = PhotoText::of(file);
            assert_eq!(words.lost_in(&Still::Jpg(90)), Loss::None, "{name}");
            for how in [Still::Jpg(90), Still::Png(PngLevel::Fast)] {
                let copy = encode(Pixels::Rgb(&[0; 12]), 2, 2, &how).unwrap();
                let copy = words.carried(copy, &how);
                let copy = carried(copy, &how, tiff_of(file).as_deref(), (2, 2));
                let back = tiff_in_head(&copy).unwrap();
                assert_eq!(
                    orient::exif_taken(&back),
                    orient::exif_taken(&small),
                    "{name}"
                );
                assert!(orient::exif_taken(&back).is_some());
                assert_eq!(PhotoText::of(&copy), words, "{name}");
            }
            assert_eq!(tiff_in_head(file), None, "{name}: not from a head");
        }
        let broken = heif::tests::heic(b"\0\0\0\x09MM", xmp, 0);
        assert_eq!(Fate::of(&broken), Fate::Lost);
        assert_eq!(Fate::of(&heif::tests::heic(b"", xmp, 0)), Fate::Lost);
    }

    #[test]
    fn exif_goes_into_a_jpeg_png_or_jpeg_xl_copy_and_reads_back_but_not_into_a_bmp() {
        use image::ImageDecoder as _;
        use std::io::Cursor;
        let tiff = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x01\0\0\0\0\0\0";
        let px = Pixels::Rgb(&[0; 12]);
        let coded = |how: &Still| with_exif(&encode(px, 2, 2, how).unwrap(), how, tiff).unwrap();
        let jpeg = coded(&Still::Jpg(90));
        let png = coded(&Still::Png(PngLevel::Fast));
        let mut decoder = image::codecs::jpeg::JpegDecoder::new(Cursor::new(&jpeg)).unwrap();
        assert_eq!(decoder.exif_metadata().unwrap().as_deref(), Some(&tiff[..]));
        let mut decoder = image::codecs::png::PngDecoder::new(Cursor::new(&png)).unwrap();
        assert_eq!(decoder.exif_metadata().unwrap().as_deref(), Some(&tiff[..]));
        let codestream = [0xff, 0x0a, 0x08, 0x10, 0xb0, 0x12];
        let jxl = with_exif(&codestream, &JXL, tiff).unwrap();
        assert!(jxl.starts_with(JXL_CONTAINER));
        assert!(jxl.ends_with(&[&[0, 0, 0, 14][..], b"jxlc", &codestream].concat()));
        for (file, name) in [(&jpeg, "jpeg"), (&png, "png"), (&jxl, "jxl")] {
            assert_eq!(tiff_of(file).as_deref(), Some(&tiff[..]), "{name}");
        }
        let bmp = encode(px, 2, 2, &Still::Bmp).unwrap();
        assert_eq!(with_exif(&bmp, &Still::Bmp, tiff), None);
        let wide = [
            JXL_CONTAINER,
            b"\0\0\0\x01xml \0\0\0\0\0\0\0\x11<",
            b"\0\0\0\x10Exif\0\0\0\x02..MM",
        ]
        .concat();
        assert_eq!(
            tiff_of(&wide).as_deref(),
            Some(&b"MM"[..]),
            "after a 64-bit box"
        );
        let mut bad = png.clone();
        bad[33 + 8] ^= 1;
        assert_eq!(tiff_of(&bad), None, "an eXIf with a wrong CRC");
        let how = Still::Png(PngLevel::Fast);
        let long = [&tiff[..], &vec![0; MOST - tiff.len()]].concat();
        let full = with_exif(&encode(px, 2, 2, &how).unwrap(), &how, &long).unwrap();
        assert_eq!(tiff_of(&full).map(|t| t.len()), Some(MOST));
        let past = with_exif(&png, &how, &[long, vec![0]].concat()).unwrap();
        assert_eq!(tiff_of(&past), None, "past the most");
        assert_eq!(Fate::of(&past), Fate::Lost);
    }
}
