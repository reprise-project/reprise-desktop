//! A picture file's Exif: found in a JPEG, PNG, JPEG XL, HEIC, AVIF or TIFF and put into a copy
//! coded again. The TIFF it holds is read and changed by [`crate::orient`].

use crate::heif;
use crate::icc::{FileAt, Source, bytes_at};
use crate::imagesize::{HEAD_BYTES, JXL_CONTAINER, head_of, is_jxl};
use crate::orient;
use crate::phototext::Loss;
use crate::pngturn::{chunk, is_png, png_exif, with_chunks};
use crate::stillfile::Still;
use crate::tifftext;
use brotli_decompressor::{BrotliDecompressStream, BrotliResult, BrotliState, StandardAlloc};
use std::borrow::Cow;
use std::path::Path;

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
    /// It cannot be read (a wrong CRC, an IFD0 that does not parse, more than [`MOST`]), so every
    /// copy loses it.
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

    /// The `$why` selector of the message that a finished copy, of a type that holds Exif, lacks
    /// the file's. `copy` is the fate of its own bytes.
    pub fn missing_in(self, copy: Fate) -> Option<&'static str> {
        match self {
            Fate::Lost => Some("unreadable"),
            Fate::Kept if copy == Fate::None => Some("large"),
            _ => None,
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
        (lost, self.text.key())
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
        let at = skip.and_then(|s| s.checked_add(4)).filter(|&at| at < body.len());
        Ok(body.split_off(at.ok_or(())?))
    });
    Some(tiff)
}

/// Plain or in a compressed `brob` box. Err past `most` bytes, packed or not, or when broken.
pub(crate) fn jxl_box(
    file: &(impl Source + ?Sized),
    kind: [u8; 4],
    most: usize,
) -> Option<Result<Vec<u8>, ()>> {
    bytes_at(file, 0, JXL_CONTAINER.len()).filter(|b| b == JXL_CONTAINER)?;
    heif::top_boxes(file).find_map(|(k, at)| {
        let packed =
            k == *b"brob" && at.end - at.start >= 4 && bytes_at(file, at.start, 4)? == kind;
        if k != kind && !packed {
            return None;
        }
        let start = at.start + if packed { 4 } else { 0 };
        let len = usize::try_from(at.end - start).ok().filter(|&n| n <= most);
        let body = len.and_then(|n| bytes_at(file, start, n)).ok_or(());
        Some(match packed {
            true => body.and_then(|body| unbrotli(&body, most)),
            false => body,
        })
    })
}

/// What Brotli stream `packed` holds; Err for a broken one and one of more than `most` bytes.
fn unbrotli(packed: &[u8], most: usize) -> Result<Vec<u8>, ()> {
    let alloc = StandardAlloc::default();
    // `new` takes a stream that asks for a window of 1 GB, this one up to 16 MB.
    let mut state = BrotliState::new_strict(alloc, alloc, alloc);
    let (mut left, mut at, mut total) = (packed.len(), 0, 0);
    let mut out = Vec::new();
    let mut part = [0; 4096];
    loop {
        let (mut room, mut end) = (part.len(), 0);
        let went = BrotliDecompressStream(
            &mut left, &mut at, packed, &mut room, &mut end, &mut part, &mut total, &mut state,
        );
        if end > most - out.len() {
            return Err(());
        }
        out.extend(&part[..end]);
        match went {
            BrotliResult::ResultSuccess => return Ok(out),
            BrotliResult::NeedsMoreOutput => {}
            BrotliResult::NeedsMoreInput | BrotliResult::ResultFailure => return Err(()),
        }
    }
}

/// The boxes a JPEG XL container put around a codestream here starts with.
const JXL_START: &[u8] = b"\0\0\0\x0cJXL \r\n\x87\n\0\0\0\x14ftypjxl \0\0\0\0jxl ";

/// `bytes` is a codestream or a container this made; the box goes ahead of the codestream.
pub(crate) fn with_jxl_box(bytes: &[u8], kind: [u8; 4], body: &[u8]) -> Option<Vec<u8>> {
    let len = u32::try_from(8 + body.len()).ok()?.to_be_bytes();
    if let Some(rest) = bytes.strip_prefix(JXL_START) {
        return Some([JXL_START, &len, &kind, body, rest].concat());
    }
    let code = u32::try_from(8 + bytes.len()).unwrap_or(0).to_be_bytes();
    let bare = bytes.starts_with(&[0xff, 0x0a]);
    bare.then(|| [JXL_START, &len, &kind, body, &code, b"jxlc", bytes].concat())
}

/// The extensions of TIFF, HEIF and AVIF, whose Exif may lie past a file's first bytes. A camera's
/// raw file is a TIFF inside, but its name says another type and its date is not read.
const APART: [&str; 7] = ["tif", "tiff", "heic", "heif", "hif", "avif", "avifs"];

/// The first bytes of the picture file `path`, for [`crate::imagesize::dimensions`], and its Exif
/// TIFF: of a JPEG, PNG or JPEG XL what is in those bytes, of a file named as [`APART`] up to
/// [`HEAD_BYTES`] from where it lies.
pub(crate) fn opening(path: &Path) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
    let mut file = crate::ops::open_regular(path).ok()?;
    let head = head_of(&mut file).ok()?;
    if let Some(tiff) = tiff_in_head(&head) {
        let tiff = tiff.into_owned();
        return Some((head, Some(tiff)));
    }
    let ext = path.extension().and_then(|e| e.to_str());
    let named = ext.is_some_and(|e| APART.iter().any(|a| a.eq_ignore_ascii_case(e)));
    let size = file.metadata().ok().filter(|_| named).map(|m| m.len());
    let tiff = size.and_then(|size| apart(&FileAt(&file, size), HEAD_BYTES)?.ok());
    Some((head, tiff))
}

/// Only a JPEG's, PNG's or JPEG XL's: a TIFF's values and a HEIC's or AVIF's Exif may lie past `head`.
fn tiff_in_head(head: &[u8]) -> Option<Cow<'_, [u8]>> {
    let ahead = orient::is_jpeg(head) || is_png(head) || is_jxl(head);
    ahead.then(|| tiff_of(head)).flatten()
}

pub fn tiff_of(file: &[u8]) -> Option<Cow<'_, [u8]>> {
    find(file)?.ok()
}

/// Into a JPEG's APP1 segment, a PNG's eXIf chunk after IHDR, or an Exif box ahead of a JPEG XL's
/// codestream. None for a BMP, which has no place for it, or a JPEG segment past 64 KiB.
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
    use crate::phototext::PhotoText;
    use crate::stillfile::{Jxl, Pixels, PngLevel, encode};

    const JXL: Still = Still::Jxl(Jxl { lossless: false, quality: 90, effort: 7 });

    #[test]
    fn a_copy_of_a_heic_or_tiff_has_its_date_and_words_and_one_of_broken_exif_says_so() {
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
                assert_eq!(orient::exif_taken(&back), orient::exif_taken(&small), "{name}");
                assert!(orient::exif_taken(&back).is_some());
                assert_eq!(PhotoText::of(&copy), words, "{name}");
            }
            assert_eq!(tiff_in_head(file), None, "{name}: not from a head");
        }
        let broken = heif::tests::heic(b"\0\0\0\x09MM", xmp, 0);
        assert_eq!(Fate::of(&broken), Fate::Lost);
        assert_eq!(Fate::of(&heif::tests::heic(b"", xmp, 0)), Fate::Lost);
    }

    /// A JPEG XL container with a `brob` box of `kind` ahead of its codestream.
    fn packed_box(kind: &[u8; 4], stream: &[u8]) -> Vec<u8> {
        let codestream = [0xff, 0x0a, 0x08, 0x10, 0xb0, 0x12];
        with_jxl_box(&codestream, *b"brob", &[kind, stream].concat()).unwrap()
    }

    #[test]
    fn a_compressed_box_of_a_jpeg_xl_gives_its_exif_and_xmp_and_unpacks_no_further_than_the_most() {
        // `brotli -q 11 -w 22` of 4 zeros and TIFF.
        const PACKED: &[u8] = b"\x1b\x1d\x00\xf8\x8f\xd4\x56\x73\x14\xe9\xaf\x06\x08\x40\x68\xda\
            \x00\x03\x12\x2a\x62\xa2\x40\xe0\xf0\x1b\xa6\x22\x12";
        const TIFF: &[u8] = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x01\0\0\0\0\0\0";
        let file = packed_box(b"Exif", PACKED);
        assert_eq!(tiff_of(&file).as_deref(), Some(TIFF));
        assert_eq!(tiff_in_head(&file).as_deref(), Some(TIFF));
        assert_eq!(Fate::of(&file), Fate::Kept);

        let xmp = b"<rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>\
            <rdf:Description xmlns:dc='http://purl.org/dc/elements/1.1/' dc:creator='Eva'/>\
            </rdf:RDF>";
        // One stored part of `xmp`, then an empty last one.
        let head = ((xmp.len() as u32 - 1) << 4 | 1 << 20).to_le_bytes();
        let stored = [&head[..3], xmp, b"\x03"].concat();
        let words = PhotoText::of(&packed_box(b"xml ", &stored));
        assert_eq!(words.lost_in(&Still::Jpg(90)), Loss::None);
        assert_ne!(words, PhotoText::default());

        // 16 MiB + 1 of zeros.
        const ZEROS: &[u8] = b"\xcb\xff\xff\x3f\xf8\x27\x00\xe2\xb1\x40\x20\xf7\xfe\x8f\xff\xff\
            \x7f\xf0\x4f\x00\xc4\x61\x11\x80\xee\xfd\x1f\x00\x00\x02\x00\x03";
        assert_eq!(unbrotli(ZEROS, MOST), Err(()));
        assert_eq!(unbrotli(ZEROS, MOST + 1), Ok(vec![0; MOST + 1]));
        // TIFF with a window of 1 GB.
        const WIDE: &[u8] = b"\x11\x5e\x74\x00\xe0\x3f\x52\x5b\xcd\x51\xa4\xbf\x1a\x20\x00\xa1\
            \x69\x03\x0c\x48\xa8\x88\x89\x02\x01\x87\xdf\x30\x15\x91\x00";
        let empty = [JXL_CONTAINER, b"\0\0\0\x08brob", b"Exif"].concat();
        assert_eq!(Fate::of(&empty), Fate::None, "a box of no kind");
        for bad in [ZEROS, WIDE, &PACKED[..PACKED.len() - 1], b""] {
            assert_eq!(Fate::of(&packed_box(b"Exif", bad)), Fate::Lost);
        }
        let words = PhotoText::of(&packed_box(b"xml ", ZEROS));
        assert_eq!(words.lost_in(&Still::Jpg(90)), Loss::All);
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
        // A lossless 2x2 picture.
        let codestream = [
            0xff, 0x0a, 0x08, 0x10, 0xb0, 0x12, 0x08, 0x00, 0x10, 0x00, 0x30, 0x00, 0x4b, 0x18,
            0x8b, 0x15, 0xc2, 0x49, 0x41, 0x4e, 0x7f, 0x00, 0xf4, 0x07,
        ];
        let jxl = with_exif(&codestream, &JXL, tiff).unwrap();
        assert!(jxl.starts_with(JXL_CONTAINER));
        assert!(jxl.ends_with(&[&[0, 0, 0, 32][..], b"jxlc", &codestream].concat()));
        let libjxl = jpegxl_rs::decoder_builder().build().unwrap();
        let (decoded, _) = libjxl.decode(&jxl).expect("another program's decoder opens it");
        assert_eq!((decoded.width, decoded.height), (2, 2));
        for (file, name) in [(&jpeg, "jpeg"), (&png, "png"), (&jxl, "jxl")] {
            assert_eq!(tiff_of(file).as_deref(), Some(&tiff[..]), "{name}");
        }
        let bmp = encode(px, 2, 2, &Still::Bmp).unwrap();
        assert_eq!(with_exif(&bmp, &Still::Bmp, tiff), None);
        let wide =
            [JXL_CONTAINER, b"\0\0\0\x01xml \0\0\0\0\0\0\0\x11<", b"\0\0\0\x10Exif\0\0\0\x02..MM"]
                .concat();
        assert_eq!(tiff_of(&wide).as_deref(), Some(&b"MM"[..]), "after a 64-bit box");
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
