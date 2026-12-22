//! A picture file's Exif: found in a JPEG, PNG or JPEG XL and put into a copy coded again. The
//! TIFF it holds is read and changed by [`crate::orient`].

use crate::imagesize::{JXL_CONTAINER, boxes};
use crate::orient;
use crate::phototext::Loss;
use crate::pngturn::{chunk, is_png, png_exif, with_chunks};
use crate::stillfile::Still;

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
            Some(Ok(tiff)) if orient::upright_exif(tiff, (1, 1)).is_some() => Fate::Kept,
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

/// The Exif TIFF `file` holds: a JPEG's first Exif segment, a PNG's first eXIf chunk or a JPEG
/// XL's uncompressed Exif box. Err for an eXIf with a wrong CRC, a compressed Exif box or one
/// whose TIFF offset runs past it, and one of more than [`MOST`] bytes.
fn find(file: &[u8]) -> Option<Result<&[u8], ()>> {
    if orient::is_jpeg(file) {
        return orient::jpeg_exif(file).map(Ok);
    }
    if is_png(file) {
        return png_exif(file);
    }
    let body = match jxl_box(file, *b"Exif")? {
        Ok(body) => body,
        Err(()) => return Some(Err(())),
    };
    let skip = body.first_chunk().map(|b| u32::from_be_bytes(*b) as usize);
    let tiff = skip.and_then(|s| body.get(s.checked_add(4)?..));
    Some(tiff.filter(|t| t.len() <= MOST).ok_or(()))
}

/// What the first box `kind` of a JPEG XL container `file` holds; Err for a compressed one.
pub(crate) fn jxl_box(file: &[u8], kind: [u8; 4]) -> Option<Result<&[u8], ()>> {
    boxes(file.strip_prefix(JXL_CONTAINER)?).find_map(|(k, body)| match &k {
        _ if k == kind => Some(Ok(body)),
        b"brob" if body.starts_with(&kind) => Some(Err(())),
        _ => None,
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

/// The Exif TIFF `file` holds, when it can be read ([`find`]).
pub fn tiff_of(file: &[u8]) -> Option<&[u8]> {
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
            assert_eq!(tiff_of(file), Some(&tiff[..]), "{name}");
        }
        let bmp = encode(px, 2, 2, &Still::Bmp).unwrap();
        assert_eq!(with_exif(&bmp, &Still::Bmp, tiff), None);
        let wide = [
            JXL_CONTAINER,
            b"\0\0\0\x01xml \0\0\0\0\0\0\0\x11<",
            b"\0\0\0\x10Exif\0\0\0\x02..MM",
        ]
        .concat();
        assert_eq!(tiff_of(&wide), Some(&b"MM"[..]), "after a 64-bit box");
        let mut bad = png.clone();
        bad[33 + 8] ^= 1;
        assert_eq!(tiff_of(&bad), None, "an eXIf with a wrong CRC");
        let how = Still::Png(PngLevel::Fast);
        let long = [&tiff[..], &vec![0; MOST - tiff.len()]].concat();
        let full = with_exif(&encode(px, 2, 2, &how).unwrap(), &how, &long).unwrap();
        assert_eq!(tiff_of(&full).map(<[u8]>::len), Some(MOST));
        let past = with_exif(&png, &how, &[long, vec![0]].concat()).unwrap();
        assert_eq!(tiff_of(&past), None, "past the most");
        assert_eq!(Fate::of(&past), Fate::Lost);
    }
}
