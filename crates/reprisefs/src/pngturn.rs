//! A PNG turned in its pixels, coded again with nothing lost: its pixels, the chunks that say how to
//! show them and its Exif go along, and a PNG that holds anything else is refused.

use crate::exif;
use crate::icc::Embedded;
use crate::orient::{self, Orient};
use crate::stillfile::{Coded, Pixels, PngLevel, Still};
use image::RgbaImage;
use image::codecs::png::PngDecoder;
use std::io::Cursor;

/// [`crate::stillfile::encode_in`], or a stand-in under test.
pub type Encoder = fn(Pixels<'_>, u32, u32, &Still, Option<&[u8]>) -> Result<Coded, String>;

/// Why a PNG was not turned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stuck {
    /// Its chunks cannot be read, or bytes follow its end ([`Over::Never`]).
    Never,
    Loses(Losses),
    Unreadable,
    /// The new coding does not read back as the same picture.
    NotWhole,
    Coding(String),
}

/// Whether a picture turned on screen only is saved over its own file on leaving it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    /// An 8-bit PNG of nothing but pixels, [`CARRIED`] chunks and an eXIf: Image Viewer's Yes
    /// writes it over its file.
    Whole,
    /// A PNG that coding again would lose these from: Yes opens Save As.
    Loses(Losses),
    /// Not a PNG, a PNG whose chunks cannot be read or with bytes past its end, a read-only file,
    /// or one a write over failed for: Yes opens Save As.
    Never,
}

/// What a PNG written again as 8-bit RGBA with its [`CARRIED`] chunks and its Exif drops.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Losses {
    pub deep: bool,
    /// Its color is stated in a chunk decoders ignore, or by an iCCP the turned RGB cannot be in
    /// ([`Embedded`]).
    pub profile: bool,
    /// An eXIf chunk the copy cannot carry as the screen shows it: the first comes after IDAT
    /// ([`exif_shown`]), or cannot be read.
    pub exif: bool,
    pub details: bool,
    pub animated: bool,
}

impl Losses {
    /// The key of each part lost, for a message's selector.
    pub fn keys(self) -> impl Iterator<Item = &'static str> {
        let Losses { deep, profile, exif, details, animated } = self;
        let parts = [
            (deep, "deep"),
            (profile, "profile"),
            (exif, "exif"),
            (details, "details"),
            (animated, "animated"),
        ];
        parts.into_iter().filter_map(|(lost, key)| lost.then_some(key))
    }
}

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
/// The offset of IHDR's color type in a PNG.
const COLOR_TYPE: usize = 25;

/// The chunks a turn copies into the new file as they are, but for pHYs's axes. Each says the
/// same of the turned pixels and may stand right after IHDR.
const CARRIED: [[u8; 4]; 8] =
    [*b"sRGB", *b"gAMA", *b"cHRM", *b"pHYs", *b"iCCP", CODED[0].0, CODED[1].0, CODED[2].0];

/// The chunks that state a PNG's color by code, the first ahead of its iCCP, and their lengths.
pub(crate) const CODED: [([u8; 4], usize); 3] = [(*b"cICP", 4), (*b"mDCV", 24), (*b"cLLI", 8)];

/// One chunk of a PNG: its type, its data, and its bytes from length to CRC.
struct Chunk<'a> {
    kind: [u8; 4],
    data: &'a [u8],
    whole: &'a [u8],
}

impl Chunk<'_> {
    fn carried(&self) -> bool {
        CARRIED.contains(&self.kind)
    }

    /// Of [`CODED`] and as long as it has to be.
    fn codes_color(&self) -> bool {
        CODED.contains(&(self.kind, self.data.len()))
    }

    /// Whether its CRC is right. Decoders skip an ancillary chunk whose CRC is wrong.
    fn sound(&self) -> bool {
        let (body, crc) = self.whole[4..].split_at(self.whole.len() - 8);
        crc32(body).to_be_bytes() == crc
    }
}

/// The chunks of a PNG after its signature, up to IEND or the first that runs past the end.
struct Chunks<'a> {
    rest: &'a [u8],
    /// Set at IEND, with `rest` then the bytes after it.
    ended: bool,
    broken: bool,
}

impl<'a> Chunks<'a> {
    fn of(bytes: &'a [u8]) -> Option<Chunks<'a>> {
        Some(Chunks { rest: bytes.strip_prefix(PNG_SIGNATURE)?, ended: false, broken: false })
    }

    /// Whether the walk reached IEND with nothing after it.
    fn whole(&self) -> bool {
        self.ended && self.rest.is_empty()
    }
}

impl<'a> Iterator for Chunks<'a> {
    type Item = Chunk<'a>;

    fn next(&mut self) -> Option<Chunk<'a>> {
        if self.ended || self.broken {
            return None;
        }
        let parsed = (|| {
            let len = u32::from_be_bytes(*self.rest.first_chunk::<4>()?) as usize;
            let (whole, tail) = self.rest.split_at_checked(len.checked_add(12)?)?;
            let chunk = Chunk {
                kind: whole[4..8].try_into().expect("4 bytes"),
                data: &whole[8..8 + len],
                whole,
            };
            Some((chunk, tail))
        })();
        let Some((chunk, tail)) = parsed else {
            self.broken = true;
            return None;
        };
        self.rest = tail;
        self.ended = chunk.kind == *b"IEND";
        Some(chunk)
    }
}

pub fn crc32(bytes: &[u8]) -> u32 {
    crc32fast::hash(bytes)
}

/// `kind`'s chunk holding `data`, from length to CRC.
pub fn chunk(kind: [u8; 4], data: &[u8]) -> Option<Vec<u8>> {
    let len = u32::try_from(data.len()).ok()?;
    let mut b = [&len.to_be_bytes()[..], &kind, data].concat();
    b.extend(crc32(&b[4..]).to_be_bytes());
    Some(b)
}

pub fn is_png(file: &[u8]) -> bool {
    file.starts_with(PNG_SIGNATURE)
}

/// The TIFF of the first eXIf chunk; Err when longer than [`exif::MOST`] or with a wrong CRC.
pub fn png_exif(file: &[u8]) -> Option<Result<&[u8], ()>> {
    let c = Chunks::of(file)?.find(|c| c.kind == *b"eXIf")?;
    let read = c.data.len() <= exif::MOST && c.sound();
    Some(if read { Ok(c.data) } else { Err(()) })
}

/// The words in a PNG's text chunks.
pub(crate) struct Texts<'a> {
    /// Its XMP; Err for one that is compressed or has a wrong CRC.
    pub xmp: Option<Result<&'a [u8], ()>>,
    pub others: Vec<Text<'a>>,
}

pub(crate) struct Text<'a> {
    pub keyword: &'a [u8],
    /// Empty for none.
    pub lang: &'a [u8],
    /// None for one that is compressed or has a wrong CRC.
    pub words: Option<&'a [u8]>,
}

const XMP_KEYWORD: &str = "XML:com.adobe.xmp";

/// Keywords whose text is no word of the picture's: the program that wrote the file, and the times
/// ImageMagick writes of the file it read and of the writing.
const TECHNICAL: [&[u8]; 4] = [b"Software", b"date:create", b"date:modify", b"date:timestamp"];

pub(crate) fn texts(file: &[u8]) -> Texts<'_> {
    let mut out = Texts { xmp: None, others: Vec::new() };
    let kinds = [*b"tEXt", *b"zTXt", *b"iTXt"];
    for c in (Chunks::of(file).into_iter().flatten()).filter(|c| kinds.contains(&c.kind)) {
        let mut parts = c.data.splitn(2, |&b| b == 0);
        let (keyword, rest) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
        let read = match (&c.kind, rest) {
            (b"tEXt", words) => Some((&[][..], words)),
            // Not compressed, then a language and a translated keyword, each up to a NUL.
            (b"iTXt", [0, _, rest @ ..]) => {
                let mut parts = rest.splitn(3, |&b| b == 0);
                parts.next().zip(parts.nth(1))
            }
            _ => None,
        };
        let (lang, words) = read.filter(|_| c.sound()).unzip();
        if keyword == XMP_KEYWORD.as_bytes() && out.xmp.is_none() {
            out.xmp = Some(words.ok_or(()));
        } else if !TECHNICAL.contains(&keyword) {
            out.others.push(Text { keyword, lang: lang.unwrap_or_default(), words });
        }
    }
    out
}

/// `words` in `lang`, empty for none, as a text chunk.
pub(crate) fn text(keyword: &str, lang: &str, words: &str) -> Option<Vec<u8>> {
    chunk(*b"iTXt", format!("{keyword}\0\0\0{lang}\0\0{words}").as_bytes())
}

pub(crate) fn xmp(packet: &str) -> Option<Vec<u8>> {
    text(XMP_KEYWORD, "", packet)
}

/// Decoders read the facing the screen shows only from an eXIf before the first IDAT.
fn exif_shown(file: &[u8]) -> bool {
    (Chunks::of(file).into_iter().flatten()).map(|c| c.kind).find(|k| k == b"eXIf" || k == b"IDAT")
        == Some(*b"eXIf")
}

/// The [`CARRIED`] chunks of a turned copy: pHYs's axes swapped when `crosswise`.
fn carried(file: &[u8], crosswise: bool) -> Vec<Vec<u8>> {
    (Chunks::of(file).into_iter().flatten())
        .filter(Chunk::carried)
        .map(|c| match c.data {
            [x @ .., unit] if crosswise && c.kind == *b"pHYs" && x.len() == 8 => {
                let mut b = c.whole[..8].to_vec();
                b.extend_from_slice(&x[4..]);
                b.extend_from_slice(&x[..4]);
                b.push(*unit);
                let crc = crc32(&b[4..]);
                b.extend(crc.to_be_bytes());
                b
            }
            _ => c.whole.to_vec(),
        })
        .collect()
}

/// `png` with `chunks` put right after its IHDR; `None` when it does not start with one.
pub fn with_chunks(png: &[u8], chunks: &[Vec<u8>]) -> Option<Vec<u8>> {
    const IHDR_END: usize = PNG_SIGNATURE.len() + 25;
    if png.get(8..16)? != b"\0\0\0\x0dIHDR" || png.len() < IHDR_END {
        return None;
    }
    Some([&png[..IHDR_END], &chunks.concat(), &png[IHDR_END..]].concat())
}

/// An iCCP can inflate to a thousand times its size.
const CHUNKS_MAX: u64 = 64 << 20;

/// A decoder that has read PNG `file`'s header, under [`CHUNKS_MAX`].
pub fn decoder(file: &[u8]) -> image::ImageResult<PngDecoder<Cursor<&[u8]>>> {
    let mut limits = image::Limits::no_limits();
    limits.max_alloc = Some(CHUNKS_MAX);
    PngDecoder::with_limits(Cursor::new(file), limits)
}

/// A grey PNG's is [`Embedded::Unfit`]: an RGB profile is not valid there and readers skip it.
pub fn profile(file: &[u8]) -> Embedded {
    let mut coded: Vec<Chunk> = Vec::new();
    let ahead = |c: &Chunk| c.kind != *b"PLTE" && c.kind != *b"IDAT";
    for c in (Chunks::of(file).into_iter().flatten()).take_while(ahead) {
        if c.codes_color() && c.sound() && coded.iter().all(|k| k.kind != c.kind) {
            coded.push(c);
        }
    }
    let icc = icc_profile(file);
    match coded.is_empty() {
        true => icc,
        false => Embedded::Coded {
            chunks: coded.iter().flat_map(|c| c.whole).copied().collect(),
            icc: icc.rgb().map(Into::into),
        },
    }
}

fn icc_profile(file: &[u8]) -> Embedded {
    use image::ImageDecoder as _;
    if !(Chunks::of(file).into_iter().flatten()).any(|c| c.kind == *b"iCCP") {
        return Embedded::None;
    }
    let grey = matches!(file.get(COLOR_TYPE), Some(0 | 4));
    let icc = (!grey).then(|| decoder(file).and_then(|mut d| d.icc_profile()).ok()).flatten();
    icc.flatten().map_or(Embedded::Unfit, |icc| Embedded::of(Some(icc)))
}

impl Over {
    /// Coding again keeps the pixels' chunks, [`CARRIED`] ones and the first eXIf
    /// ([`Losses::exif`]). Every other chunk is lost, as is a carried one that decoders ignore and
    /// the copy would make whole: out of its place, seen twice or with a wrong CRC. An unreadable
    /// or unknown critical chunk, or bytes after the end, mean the file is never written over.
    pub fn of(bytes: &[u8]) -> Over {
        let Some(mut all) = Chunks::of(bytes) else {
            return Over::Never;
        };
        let mut lost = Losses::default();
        let (mut plte, mut idat, mut seen) = (false, false, [false; CARRIED.len()]);
        for (i, c) in all.by_ref().enumerate() {
            if (i == 0) != (c.kind == *b"IHDR") {
                return Over::Never;
            }
            if let Some(k) = CARRIED.iter().position(|k| *k == c.kind) {
                let early = !idat && (c.kind == *b"pHYs" || !plte);
                let odd = !early || !c.sound() || std::mem::replace(&mut seen[k], true);
                match &c.kind {
                    b"iCCP" => lost.profile |= odd || icc_profile(bytes).rgb().is_none(),
                    b"cICP" | b"mDCV" | b"cLLI" => lost.profile |= odd || !c.codes_color(),
                    _ => lost.details |= odd,
                }
                continue;
            }
            match &c.kind {
                b"IHDR" if c.data.len() == 13 => lost.deep = c.data[8] == 16,
                b"PLTE" => plte = true,
                b"IDAT" => idat = true,
                b"tRNS" | b"IEND" | b"eXIf" => {}
                b"acTL" | b"fcTL" | b"fdAT" => lost.animated = true,
                k if k[0].is_ascii_lowercase() => lost.details = true,
                _ => return Over::Never,
            }
        }
        if !all.whole() {
            return Over::Never;
        }
        lost.exif = match png_exif(bytes) {
            None => false,
            Some(Ok(tiff)) if orient::upright_exif(tiff, (1, 1)).is_some() => !exif_shown(bytes),
            Some(_) => true,
        };
        match lost == Losses::default() {
            true => Over::Whole,
            false => Over::Loses(lost),
        }
    }
}

/// `img` in the color `profile` encoded `how`: as RGBA, or RGB when every pixel is opaque.
pub fn encode_rgba(
    img: &RgbaImage,
    how: &Still,
    profile: Option<&[u8]>,
    encode: Encoder,
) -> Result<Coded, String> {
    let (w, h) = img.dimensions();
    if img.pixels().any(|p| p[3] != 0xff) {
        return encode(Pixels::Rgba(img.as_raw()), w, h, how, profile);
    }
    let rgb: Vec<u8> =
        (img.as_raw().as_chunks::<4>().0.iter()).flat_map(|&[r, g, b, _]| [r, g, b]).collect();
    encode(Pixels::Rgb(&rgb), w, h, how, profile)
}

/// PNG `file` turned `by` once its new coding reads back as the same pixels and [`CARRIED`] chunks.
/// The pixels are turned by its Exif's facing too, and the Exif goes along set upright.
pub fn turned_png(file: &[u8], by: Orient, encode: Encoder) -> Result<Vec<u8>, Stuck> {
    match Over::of(file) {
        Over::Whole => {}
        Over::Loses(lost) => return Err(Stuck::Loses(lost)),
        Over::Never => return Err(Stuck::Never),
    }
    let decode = |b: &[u8]| {
        image::load_from_memory_with_format(b, image::ImageFormat::Png).map(|i| i.into_rgba8())
    };
    let img = decode(file).map_err(|_| Stuck::Unreadable)?;
    let exif = png_exif(file).and_then(Result::ok);
    let by = (exif.filter(|_| exif_shown(file)))
        .and_then(orient::exif_facing)
        .unwrap_or(Orient::UPRIGHT)
        .then(by);
    let mut carry = carried(file, by.size((0, 1)) == (1, 0));
    let (w, h) = img.dimensions();
    let px = by.apply(img.as_raw().as_chunks::<4>().0, (w, h));
    drop(img);
    let (w, h) = by.size((w, h));
    if let Some(tiff) = exif {
        let upright = orient::upright_exif(tiff, (w, h)).ok_or(Stuck::NotWhole)?;
        carry.push(chunk(*b"eXIf", &upright).ok_or(Stuck::NotWhole)?);
    }
    let turned = RgbaImage::from_raw(w, h, px.into_flattened()).expect("4 bytes a pixel");
    let coded = encode_rgba(&turned, &Still::Png(PngLevel::Default), None, encode)
        .map_err(Stuck::Coding)?;
    let bytes = with_chunks(&coded.bytes, &carry).ok_or(Stuck::NotWhole)?;
    drop(coded);
    let kept = (Chunks::of(&bytes).into_iter().flatten())
        .filter(|c| c.carried() || c.kind == *b"eXIf")
        .map(|c| c.whole);
    if !kept.eq(carry.iter().map(Vec::as_slice)) || decode(&bytes).ok().as_ref() != Some(&turned) {
        return Err(Stuck::NotWhole);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icc::test_profile;
    use image::{ExtendedColorType, ImageEncoder as _};

    fn png(ty: ExtendedColorType, px: &[u8], icc: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = image::codecs::png::PngEncoder::new(&mut out);
        enc.set_icc_profile(icc.to_vec()).unwrap();
        enc.write_image(px, 1, 1, ty).unwrap();
        out
    }

    fn loses_its_profile() -> Over {
        Over::Loses(Losses { profile: true, ..Default::default() })
    }

    #[test]
    fn a_grey_png_loses_a_profile_of_either_kind() {
        use ExtendedColorType::{L8, La8, Rgb8, Rgba8};
        for (ty, len) in [(L8, 1), (La8, 2), (Rgb8, 3), (Rgba8, 4)] {
            for space in [b"RGB ", b"GRAY"] {
                let want = match (ty, space) {
                    (Rgb8 | Rgba8, b"RGB ") => Over::Whole,
                    _ => loses_its_profile(),
                };
                let file = png(ty, &vec![9; len], &test_profile(space, 600));
                assert_eq!(Over::of(&file), want, "{ty:?} in {space:?}");
            }
        }
    }

    #[test]
    fn a_color_stated_by_code_goes_into_a_png_and_the_profile_beside_it_into_any_copy() {
        let icc = test_profile(b"RGB ", 600);
        let code = chunk(*b"cICP", &[12, 13, 0, 1]).unwrap();
        let file = png(ExtendedColorType::Rgb8, &[9; 3], &icc);
        let file = with_chunks(&file, std::slice::from_ref(&code)).unwrap();
        let color = profile(&file);
        assert_eq!(color.rgb(), Some(&icc[..]));
        let plain = png(ExtendedColorType::Rgb8, &[9; 3], &icc);
        assert_eq!(profile(&color.carried(plain)), color);
        assert_eq!(color.carried(b"jpeg".to_vec()), b"jpeg");
        assert!(!color.lost_in(&Still::Png(PngLevel::Fast)) && color.lost_in(&Still::Jpg(90)));
        let mut broken = code;
        *broken.last_mut().unwrap() ^= 1;
        let bad = png(ExtendedColorType::Rgb8, &[9; 3], &icc);
        assert!(matches!(profile(&with_chunks(&bad, &[broken]).unwrap()), Embedded::Rgb(_)));
    }

    /// Names the PNG the test reads in a process of its own, whose peak memory is then the read's.
    const BOMB: &str = "REPRISE_TEST_PNG_BOMB";

    #[test]
    fn a_profile_that_inflates_past_the_cap_is_lost_and_stays_small_in_memory() {
        let dir = tempfile::tempdir().unwrap();
        let bomb = |c: &mut std::process::Command| {
            let file = png(ExtendedColorType::Rgb8, &[9; 3], &vec![0; 256 << 20]);
            assert!(file.len() < 2 << 20, "{} bytes", file.len());
            let path = dir.path().join("bomb.png");
            std::fs::write(&path, file).unwrap();
            c.env(BOMB, path);
        };
        if !reprisebus::testsession::alone(bomb) {
            return;
        }
        let file = std::fs::read(std::env::var_os(BOMB).unwrap()).unwrap();
        assert_eq!(Over::of(&file), loses_its_profile());
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let peak = status.lines().find_map(|l| l.strip_prefix("VmHWM:"));
        let peak = peak.unwrap().trim().trim_end_matches(" kB");
        assert!(peak.parse::<u64>().unwrap() < 160 << 10, "{peak} kB");
    }
}
