//! An image's width and height from a file's first bytes, without decoding it, and whether those
//! bytes start a JPEG XL, an AVIF or a HEIC.
//!
//! The size is the picture shown upright, as the decoders turn it. A WebP's Exif chunk follows its
//! image data and is not read.

use std::io::{Read, Seek, SeekFrom};

/// How much of a file [`dimensions`] may need: a JPEG's frame header follows APPn segments of up to
/// 64 KiB each.
pub const HEAD_BYTES: usize = 256 << 10;

/// How far [`head_of`] looks for a JPEG's frame header: a phone's photo may hold a depth map or a
/// second picture of some megabytes in its APPn segments.
const JPEG_MOST: usize = 16 << 20;

/// `None` for a format this does not read, a header cut short, or a zero side.
pub fn dimensions(head: &[u8]) -> Option<(u32, u32)> {
    let dims = if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        png(head)
    } else if head.starts_with(&[0xff, 0xd8]) {
        jpeg_frame(&mut &head[2..]).map(|f| f.size)
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        Some((u16_le(head, 6)?.into(), u16_le(head, 8)?.into()))
    } else if head.starts_with(b"BM") {
        bmp(head)
    } else if is_webp(head) {
        webp(head)
    } else if head.starts_with(&[0xff, 0x0a]) {
        jxl_codestream(&head[2..])
    } else if head.starts_with(JXL_CONTAINER) {
        jxl_container(head)
    } else if head.get(4..8) == Some(b"ftyp") {
        heif(head)
    } else if tiff_order(head).is_some() {
        tiff(head)
    } else {
        None
    }?;
    (dims.0 > 0 && dims.1 > 0).then_some(dims)
}

/// IHDR's size, turned by an `eXIf` chunk between it and the first IDAT.
fn png(head: &[u8]) -> Option<(u32, u32)> {
    if head.get(12..16) != Some(b"IHDR") {
        return None;
    }
    let size = (u32_be(head, 16)?, u32_be(head, 20)?);
    let mut at = 8usize;
    let mut turned = false;
    while let (Some(len), Some(kind)) = (u32_be(head, at), head.get(at + 4..at + 8)) {
        let body = at + 8;
        let end = body.checked_add(usize::try_from(len).ok()?)?;
        match kind {
            b"IDAT" => break,
            b"eXIf" => turned = head.get(body..end).is_some_and(exif_turned),
            _ => {}
        }
        // The chunk's data, then its CRC.
        at = end.checked_add(4)?;
    }
    Some(upright(size, turned))
}

struct JpegFrame {
    /// Upright.
    size: (u32, u32),
    /// Of all components, in 8x8 blocks.
    coefficients: u64,
    progressive: bool,
    components: u8,
}

/// A JPEG's next segment, its marker and its body; none at EOI. What lies between two segments is
/// skipped, as the decoders skip it.
fn jpeg_segment(file: &mut impl Read) -> Option<(u8, Vec<u8>)> {
    fn byte(file: &mut impl Read) -> Option<u8> {
        let mut b = [0];
        file.read_exact(&mut b).ok().map(|()| b[0])
    }
    let mut marker = 0;
    while marker == 0 {
        while byte(file)? != 0xff {}
        // Any number of 0xFF fill bytes may precede a marker.
        marker = 0xff;
        while marker == 0xff {
            marker = byte(file)?;
        }
    }
    if marker == 0xd9 {
        return None;
    }
    let len = u16::from_be_bytes([byte(file)?, byte(file)?]);
    let mut body = Vec::new();
    file.take(u64::from(len).checked_sub(2)?).read_to_end(&mut body).ok()?;
    Some((marker, body))
}

/// The first SOFn frame header of a JPEG from past its SOI; none when scan data (SOS) comes first.
fn jpeg_frame(file: &mut impl Read) -> Option<JpegFrame> {
    let mut turned = false;
    loop {
        let (marker, body) = jpeg_segment(file)?;
        match marker {
            0xda => return None,
            // SOF0..SOF15, less DHT (C4), JPG (C8) and DAC (CC).
            0xc4 | 0xc8 | 0xcc => {}
            0xc0..=0xcf => {
                let size = (u16_be(&body, 3)?.into(), u16_be(&body, 1)?.into());
                let components = *body.get(5)?;
                let parts = body.get(6..6 + 3 * usize::from(components))?.as_chunks::<3>().0;
                return Some(JpegFrame {
                    size: upright(size, turned),
                    coefficients: coefficients(size, parts),
                    progressive: marker & 3 == 2,
                    components,
                });
            }
            // The last Exif APP1 is the one that counts.
            0xe1 => {
                if let Some(tiff) = body.strip_prefix(b"Exif\0\0") {
                    turned = exif_turned(tiff);
                }
            }
            _ => {}
        }
    }
}

/// `parts` are a frame header's components, the second byte of each its sampling factors.
fn coefficients((w, h): (u32, u32), parts: &[[u8; 3]]) -> u64 {
    let sampling = || parts.iter().map(|&[_, s, _]| (u32::from(s >> 4), u32::from(s & 15)));
    let units =
        |side: u32, most: Option<u32>| u64::from(side.div_ceil(8 * most.unwrap_or(1).max(1)));
    let across = units(w, sampling().map(|s| s.0).max());
    let down = units(h, sampling().map(|s| s.1).max());
    across * down * sampling().map(|(h, v)| u64::from(h * v)).sum::<u64>() * 64
}

/// Bytes held beside the pixels at any scale: the coefficients of a JPEG whose first scan does not
/// finish it, else 0. None without a frame or scan. zune-jpeg holds 1/16 more of a progressive one.
pub fn jpeg_coefficients(file: &mut impl Read) -> Option<u64> {
    let mut start = [0; 2];
    if file.read_exact(&mut start).is_err() || start != [0xff, 0xd8] {
        return Some(0);
    }
    let frame = jpeg_frame(file)?;
    let scan = loop {
        if let (0xda, scan) = jpeg_segment(file)? {
            break scan;
        }
    };
    Some(match frame.progressive {
        true => 2 * frame.coefficients,
        // zune-jpeg keeps these in four bytes each, and jpeg-decoder none of them.
        false if *scan.first()? < frame.components => 4 * frame.coefficients,
        false => 0,
    })
}

/// Whether Exif `tiff` (from its byte-order mark) has an orientation that swaps the sides.
fn exif_turned(tiff: &[u8]) -> bool {
    matches!(ifd0_value(tiff, 0x112, &[SHORT]), Some(5..=8))
}

const SHORT: u16 = 3;
const LONG: u16 = 4;

/// True for big-endian, None without a TIFF header.
pub(crate) fn tiff_order(tiff: &[u8]) -> Option<bool> {
    match tiff.get(..4)? {
        b"II*\0" => Some(false),
        b"MM\0*" => Some(true),
        _ => None,
    }
}

/// The offset of the first entry of `tiff`'s IFD0 that `is` says true to, given its tag and offset.
fn ifd0_entry(tiff: &[u8], is: impl Fn(u16, usize) -> bool) -> Option<usize> {
    let big = tiff_order(tiff)?;
    let ifd = usize::try_from(u32_in(tiff, 4, big)?).ok()?;
    for i in 0..usize::from(u16_in(tiff, ifd, big)?) {
        let at = ifd.checked_add(2 + 12 * i)?;
        if is(u16_in(tiff, at, big)?, at) {
            return Some(at);
        }
    }
    None
}

pub(crate) fn tiff_states_profile(file: &[u8]) -> bool {
    ifd0_entry(file, |tag, _| tag == 0x8773).is_some()
}

/// The first IFD0 entry of `tiff` tagged `tag` that is one value of a type in `kinds`.
fn ifd0_value(tiff: &[u8], tag: u16, kinds: &[u16]) -> Option<u32> {
    let big = tiff_order(tiff)?;
    let kind = |at| u16_in(tiff, at + 2, big);
    let at = ifd0_entry(tiff, |named, at| {
        named == tag
            && kind(at).is_some_and(|k| kinds.contains(&k))
            && u32_in(tiff, at + 4, big) == Some(1)
    })?;
    match kind(at)? {
        SHORT => u16_in(tiff, at + 8, big).map(u32::from),
        _ => u32_in(tiff, at + 8, big),
    }
}

/// IFD0's size, turned by its orientation. A camera's raw file is a TIFF whose IFD0 may be the
/// preview (NewSubfileType's first bit), which is not the picture's size.
fn tiff(head: &[u8]) -> Option<(u32, u32)> {
    let value = |tag| ifd0_value(head, tag, &[SHORT, LONG]);
    if value(0xfe).is_some_and(|kind| kind & 1 != 0) {
        return None;
    }
    Some(upright((value(0x100)?, value(0x101)?), exif_turned(head)))
}

/// The first [`HEAD_BYTES`] of `file`, for [`dimensions`]; a JPEG's up to its frame header. Of a
/// TIFF whose first IFD is not whole in them, the header pointed at that IFD, then the IFD.
pub(crate) fn head_of(file: &mut (impl Read + Seek)) -> std::io::Result<Vec<u8>> {
    let mut head = Vec::new();
    file.take(HEAD_BYTES as u64).read_to_end(&mut head)?;
    while head.starts_with(&[0xff, 0xd8]) && head.len() < JPEG_MOST && dimensions(&head).is_none() {
        if file.take(head.len() as u64).read_to_end(&mut head)? == 0 {
            break;
        }
    }
    let Some((big, ifd)) = tiff_order(&head).and_then(|b| Some((b, u32_in(&head, 4, b)?))) else {
        return Ok(head);
    };
    let at = ifd as usize;
    let whole =
        u16_in(&head, at, big).is_some_and(|count| at + 2 + 12 * usize::from(count) <= head.len());
    if whole || head.len() < HEAD_BYTES {
        return Ok(head);
    }
    const MOVED: u32 = 8;
    head.truncate(4);
    head.extend(match big {
        true => MOVED.to_be_bytes(),
        false => MOVED.to_le_bytes(),
    });
    file.seek(SeekFrom::Start(ifd.into()))?;
    let room = (HEAD_BYTES - head.len()) as u64;
    file.take(room).read_to_end(&mut head)?;
    Ok(head)
}

fn upright((w, h): (u32, u32), turned: bool) -> (u32, u32) {
    if turned { (h, w) } else { (w, h) }
}

/// The old 12-byte core header has 16-bit sides, every later one signed 32-bit sides, a negative
/// height marking a top-down bitmap.
fn bmp(head: &[u8]) -> Option<(u32, u32)> {
    if u32_le(head, 14)? == 12 {
        return Some((u16_le(head, 18)?.into(), u16_le(head, 20)?.into()));
    }
    let w = i32::try_from(u32_le(head, 18)?).ok()?;
    let h = u32_le(head, 22)? as i32;
    Some((u32::try_from(w).ok()?, h.unsigned_abs()))
}

/// The first chunk after the RIFF header: lossy (`VP8 `), lossless (`VP8L`) or extended (`VP8X`),
/// which states the canvas.
fn webp(head: &[u8]) -> Option<(u32, u32)> {
    let data = head.get(20..)?;
    match head.get(12..16)? {
        b"VP8 " => {
            // A 3-byte frame tag, the 9D 01 2A start code, then 14-bit
            // sides under 2 bits of scaling.
            if data.get(3..6)? != [0x9d, 0x01, 0x2a] {
                return None;
            }
            let w = u16_le(data, 6)? & 0x3fff;
            let h = u16_le(data, 8)? & 0x3fff;
            Some((w.into(), h.into()))
        }
        b"VP8L" => {
            // The 0x2F signature, then width - 1 and height - 1 in 14
            // bits each, least significant first.
            if *data.first()? != 0x2f {
                return None;
            }
            let bits = u32_le(data, 1)?;
            Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        b"VP8X" => {
            // Flags and three reserved bytes, then canvas width - 1 and height - 1 in 24 bits each.
            let u24 = |at: usize| -> Option<u32> {
                let b = data.get(at..at + 3)?;
                Some(u32::from_le_bytes([b[0], b[1], b[2], 0]))
            };
            Some((u24(4)? + 1, u24(7)? + 1))
        }
        _ => None,
    }
}

/// The signature box a JPEG XL container starts with.
pub const JXL_CONTAINER: &[u8] = b"\0\0\0\x0cJXL \r\n\x87\n";

pub fn is_jxl(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xff, 0x0a]) || bytes.starts_with(JXL_CONTAINER)
}

/// Whether `bytes` start as an AVIF: an ISOBMFF `ftyp` naming the AVIF brands, or the HEIF
/// brands with an AV1 configuration among the first boxes.
pub fn is_avif(bytes: &[u8]) -> bool {
    is_heif(bytes, &[b"avif", b"avis"], b"av1C")
}

pub fn is_webp(bytes: &[u8]) -> bool {
    bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP")
}

pub fn is_heic(bytes: &[u8]) -> bool {
    is_heif(bytes, &[b"heic", b"heix", b"heim", b"heis"], b"hvcC") && !is_avif(bytes)
}

fn is_heif(bytes: &[u8], own: &[&[u8; 4]], config: &[u8; 4]) -> bool {
    let size = match bytes.get(..8) {
        Some(&[a, b, c, d, b'f', b't', b'y', b'p']) => u32::from_be_bytes([a, b, c, d]) as usize,
        _ => return false,
    };
    let Some(ftyp) = bytes.get(8..size) else {
        return false;
    };
    // The major brand, the minor version, then the compatible brands.
    let brands: Vec<&[u8; 4]> = (ftyp.as_chunks::<4>().0.iter().enumerate())
        .filter_map(|(i, b)| (i != 1).then_some(b))
        .collect();
    let named = |names: &[&[u8; 4]]| brands.iter().any(|b| names.contains(b));
    let configured = || bytes[..bytes.len().min(HEIF_HEAD)].windows(4).any(|w| w == config);
    named(own) || named(&[b"mif1", b"msf1"]) && configured()
}

/// How far into a HEIF [`is_heif`] looks for a decoder's configuration.
const HEIF_HEAD: usize = 4096;

/// The codestream's SizeHeader, right after its `FF 0A`, then the ImageMetadata's orientation
/// (3 bits after `all_default` and `extra_fields`): a bit stream read least significant bit first.
fn jxl_codestream(code: &[u8]) -> Option<(u32, u32)> {
    let mut at = 0usize;
    let mut bits = |n: u32| -> Option<u32> {
        let mut v = 0u32;
        for i in 0..n {
            let byte = *code.get(at / 8)?;
            v |= u32::from(byte >> (at % 8) & 1) << i;
            at += 1;
        }
        Some(v)
    };
    let small = bits(1)? == 1;
    let side = |bits: &mut dyn FnMut(u32) -> Option<u32>| -> Option<u32> {
        if small {
            return Some((bits(5)? + 1) * 8);
        }
        let n = [9, 13, 18, 30][bits(2)? as usize];
        Some(bits(n)? + 1)
    };
    let h = side(&mut bits)?;
    let w = match bits(3)? {
        0 => side(&mut bits)?,
        r => {
            let (num, den) =
                [(1, 1), (12, 10), (4, 3), (3, 2), (16, 9), (5, 4), (2, 1)][r as usize - 1];
            u32::try_from(u64::from(h) * num / den).ok()?
        }
    };
    let all_default = bits(1)? == 1;
    let turned = !all_default && bits(1)? == 1 && bits(3)? + 1 >= 5;
    Some(upright((w, h), turned))
}

/// The codestream's first bytes from the boxes after the signature: a whole `jxlc`, or the
/// `jxlp` parts (each after its 4-byte index) joined in order, as a part may end mid-header.
fn jxl_container(head: &[u8]) -> Option<(u32, u32)> {
    /// Past the longest SizeHeader (68 bits) and the orientation after its `FF 0A`.
    const ENOUGH: usize = 16;
    let mut code = Vec::new();
    let mut at = JXL_CONTAINER.len();
    while code.len() < ENOUGH && at < head.len() {
        let size = u32_be(head, at)?;
        let kind = head.get(at + 4..at + 8)?;
        let (body, end) = match size {
            0 => (at + 8, head.len()),
            1 => (
                at + 16,
                at.checked_add(usize::try_from(u64::from_be_bytes(bytes(head, at + 8)?)).ok()?)?,
            ),
            n if n < 8 => return None,
            n => (at + 8, at.checked_add(n as usize)?),
        };
        let part = head.get(body.min(head.len())..end.min(head.len()))?;
        match kind {
            b"jxlc" => {
                code.extend_from_slice(part);
                break;
            }
            b"jxlp" => {
                let index = u32_be(head, body)?;
                code.extend_from_slice(part.get(4..)?);
                if index & 0x8000_0000 != 0 {
                    break;
                }
            }
            _ => {}
        }
        at = end;
    }
    code.strip_prefix(&[0xff, 0x0a]).and_then(jxl_codestream)
}

/// The `ispe` of a HEIF still's primary item, from a `meta` box among the first boxes, turned by
/// its `irot`s. Like the decoder, the last `ispe` associated counts and the turns add up.
fn heif(head: &[u8]) -> Option<(u32, u32)> {
    let meta = boxes(head).find(|b| b.0 == *b"meta")?.1;
    let (mut primary, mut iprp) = (None, None);
    for (kind, body) in boxes(meta.get(4..)?) {
        match &kind {
            b"pitm" if body.first() == Some(&0) => primary = u16_be(body, 4).map(u32::from),
            b"pitm" => primary = u32_be(body, 4),
            b"iprp" => iprp = Some(body),
            _ => {}
        }
    }
    let (primary, iprp) = (primary?, iprp?);
    let ipco: Vec<_> = boxes(boxes(iprp).find(|b| b.0 == *b"ipco")?.1).collect();
    let (mut size, mut turns) = (None, 0u32);
    for (_, ipma) in boxes(iprp).filter(|b| b.0 == *b"ipma") {
        let (wide_id, wide_index) = (*ipma.first()? != 0, ipma.get(3)? & 1 != 0);
        let mut at = 8;
        for _ in 0..u32_be(ipma, 4)? {
            let id = if wide_id { u32_be(ipma, at)? } else { u16_be(ipma, at)?.into() };
            at += if wide_id { 4 } else { 2 };
            let count = *ipma.get(at)?;
            at += 1;
            for _ in 0..count {
                let index = if wide_index {
                    usize::from(u16_be(ipma, at)? & 0x7fff)
                } else {
                    usize::from(ipma.get(at)? & 0x7f)
                };
                at += if wide_index { 2 } else { 1 };
                let property = index.checked_sub(1).and_then(|i| ipco.get(i));
                let Some((kind, body)) = property.filter(|_| id == primary) else {
                    continue;
                };
                match kind {
                    b"ispe" => size = Some((u32_be(body, 4)?, u32_be(body, 8)?)),
                    b"irot" => turns += u32::from(*body.first()? & 3),
                    _ => {}
                }
            }
        }
    }
    Some(upright(size?, turns % 2 == 1))
}

/// [`crate::heif::boxes_in`] for boxes that are read already: each one's type and body.
pub(crate) fn boxes(b: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    crate::heif::boxes_in(b, 0..b.len() as u64)
        .map(move |(kind, at)| (kind, &b[at.start as usize..at.end as usize]))
}

fn bytes<const N: usize>(head: &[u8], at: usize) -> Option<[u8; N]> {
    head.get(at..at.checked_add(N)?)?.try_into().ok()
}

fn u16_be(head: &[u8], at: usize) -> Option<u16> {
    bytes(head, at).map(u16::from_be_bytes)
}

fn u16_le(head: &[u8], at: usize) -> Option<u16> {
    bytes(head, at).map(u16::from_le_bytes)
}

fn u32_be(head: &[u8], at: usize) -> Option<u32> {
    bytes(head, at).map(u32::from_be_bytes)
}

pub(crate) fn u16_in(head: &[u8], at: usize, big: bool) -> Option<u16> {
    match big {
        true => u16_be(head, at),
        false => u16_le(head, at),
    }
}

pub(crate) fn u32_in(head: &[u8], at: usize, big: bool) -> Option<u32> {
    match big {
        true => u32_be(head, at),
        false => u32_le(head, at),
    }
}

fn u32_le(head: &[u8], at: usize) -> Option<u32> {
    bytes(head, at).map(u32::from_le_bytes)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn heif_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut b = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        b.extend(kind);
        b.extend(body);
        b
    }

    fn ispe(w: u32, h: u32) -> Vec<u8> {
        heif_box(b"ispe", &[[0; 4], w.to_be_bytes(), h.to_be_bytes()].concat())
    }

    /// An AVIF's first boxes: item 2 is primary with `props` after its `ispe` (the first property
    /// the thumbnail's), item 1 a 64x64 thumbnail with an `irot`, listed first. Without `ipma`
    /// no item has a property.
    fn avif_with(w: u32, h: u32, props: &[Vec<u8>], ipma: bool) -> Vec<u8> {
        let ipco = heif_box(
            b"ipco",
            &[&[ispe(64, 64), heif_box(b"irot", &[1]), ispe(w, h)], props].concat().concat(),
        );
        let mut assoc = vec![0, 0, 0, 0, 0, 0, 0, 2, 0, 1, 2, 0x81, 0x82, 0, 2];
        assoc.push(1 + props.len() as u8);
        assoc.extend((3..=3 + props.len() as u8).map(|i| 0x80 | i));
        let iprp = match ipma {
            true => [ipco, heif_box(b"ipma", &assoc)].concat(),
            false => ipco,
        };
        let meta =
            [&[0, 0, 0, 0][..], &heif_box(b"pitm", &[0, 0, 0, 0, 0, 2]), &heif_box(b"iprp", &iprp)]
                .concat();
        let mut v = heif_box(b"ftyp", b"avif\0\0\0\0avifmif1miaf");
        v.extend(heif_box(b"meta", &meta));
        v.extend(heif_box(b"mdat", &[0; 16]));
        v
    }

    fn avif_head(w: u32, h: u32) -> Vec<u8> {
        avif_with(w, h, &[], true)
    }

    #[test]
    fn an_avif_states_its_size_turned_by_its_irot() {
        let irot = |q: u8| heif_box(b"irot", &[q]);
        let imir = |m: u8| heif_box(b"imir", &[m]);
        let cases = [
            (vec![], (800, 600)),
            (vec![irot(0)], (800, 600)),
            (vec![irot(1)], (600, 800)),
            (vec![irot(2)], (800, 600)),
            (vec![irot(3)], (600, 800)),
            (vec![imir(0)], (800, 600)),
            (vec![imir(1), irot(1)], (600, 800)),
            (vec![irot(1), irot(3)], (800, 600)),
            (vec![irot(0xfd)], (600, 800)),
        ];
        for (props, want) in cases {
            assert_eq!(dimensions(&avif_with(800, 600, &props, true)), Some(want));
        }
        assert_eq!(
            dimensions(&avif_with(800, 600, &[heif_box(b"irot", &[])], true)),
            None,
            "an irot without its angle"
        );
        assert_eq!(dimensions(&avif_head(800, 600)[..40]), None, "cut short before its ispe");
        let no_ipma = avif_with(800, 600, &[], false);
        assert_eq!(dimensions(&no_ipma), None, "no ispe for the primary item");
    }

    /// Every cut and every byte of `head` set to 0, 0xff, halved and flipped at its top bit.
    pub fn mangled(head: &[u8]) -> impl Iterator<Item = Vec<u8>> + '_ {
        let cuts = (0..head.len()).map(|n| head[..n].to_vec());
        let bytes = (0..head.len()).flat_map(move |i| {
            [0, 0xff, head[i] / 2, head[i] ^ 0x80].map(|b| {
                let mut v = head.to_vec();
                v[i] = b;
                v
            })
        });
        cuts.chain(bytes)
    }

    #[test]
    fn a_hostile_head_is_read_without_a_panic() {
        let heads = [
            avif_with(800, 600, &[heif_box(b"irot", &[1])], true),
            jpeg_exif(exif_le(6), 800, 600),
            png_exif(&exif_be(8)),
            jxl_oriented(1921, 1081, 0, 6),
        ];
        for head in &heads {
            for v in mangled(head) {
                let _ = dimensions(&v);
            }
        }
        // An ipma claiming 2^32 - 1 items and a full head of zero bytes after it.
        let mut iprp = heif_box(b"ipco", &ispe(8, 8));
        let mut ipma = vec![1, 0, 0, 1, 0xff, 0xff, 0xff, 0xff];
        ipma.resize(HEAD_BYTES - 200, 0);
        iprp.extend(heif_box(b"ipma", &ipma));
        let meta =
            [&[0, 0, 0, 0][..], &heif_box(b"pitm", &[0, 0, 0, 0, 0, 2]), &heif_box(b"iprp", &iprp)]
                .concat();
        let mut head = heif_box(b"ftyp", b"avif\0\0\0\0avifmif1miaf");
        head.extend(heif_box(b"meta", &meta));
        assert_eq!(dimensions(&head), None);
        // An Exif IFD of 65535 entries running past its segment.
        let mut tiff = b"II*\0\x08\0\0\0\xff\xff".to_vec();
        tiff.resize(60_000, 0);
        assert_eq!(dimensions(&jpeg_exif(tiff, 800, 600)), Some((800, 600)));
    }

    fn png_head(w: u32, h: u32) -> Vec<u8> {
        let mut v = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        v.extend(w.to_be_bytes());
        v.extend(h.to_be_bytes());
        v.extend([8, 6, 0, 0, 0]);
        v
    }

    /// SOI, an APP0, an APP1 of `app1` bytes, then the `sof` frame header.
    fn jpeg_head(sof: u8, app1: usize, w: u16, h: u16) -> Vec<u8> {
        let mut v = vec![0xff, 0xd8];
        v.extend([0xff, 0xe0, 0x00, 0x10]);
        v.extend(b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
        v.extend([0xff, 0xe1]);
        v.extend(((app1 + 2) as u16).to_be_bytes());
        v.extend(std::iter::repeat_n(0xaa, app1));
        // Fill bytes before the marker are allowed.
        v.extend([0xff, 0xff, sof, 0x00, 0x11, 0x08]);
        v.extend(h.to_be_bytes());
        v.extend(w.to_be_bytes());
        v.extend([3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        v
    }

    /// A TIFF header and an IFD0 of a Make entry and an Orientation entry (SHORT, count 1).
    fn exif_le(orientation: u16) -> Vec<u8> {
        let mut v = b"II*\0\x08\0\0\0\x02\0".to_vec();
        v.extend([0x0f, 0x01, 2, 0, 4, 0, 0, 0, b'A', b'B', b'C', 0]);
        v.extend([0x12, 0x01, 3, 0, 1, 0, 0, 0]);
        v.extend(orientation.to_le_bytes());
        v.extend([0, 0, 0, 0, 0, 0]);
        v
    }

    fn exif_be(orientation: u16) -> Vec<u8> {
        let mut v = b"MM\0*\0\0\0\x08\0\x01".to_vec();
        v.extend([0x01, 0x12, 0, 3, 0, 0, 0, 1]);
        v.extend(orientation.to_be_bytes());
        v.extend([0, 0, 0, 0, 0, 0]);
        v
    }

    fn jpeg_exif(tiff: Vec<u8>, w: u16, h: u16) -> Vec<u8> {
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend(tiff);
        let mut v = vec![0xff, 0xd8, 0xff, 0xe1];
        v.extend(((app1.len() + 2) as u16).to_be_bytes());
        v.extend(app1);
        v.extend(&jpeg_head(0xc0, 0, w, h)[2..]);
        v
    }

    fn png_exif(tiff: &[u8]) -> Vec<u8> {
        let mut v = png_head(800, 600);
        v.extend([0; 4]);
        for (kind, body) in [(b"eXIf", tiff), (b"IDAT", &[0; 4][..])] {
            v.extend((body.len() as u32).to_be_bytes());
            v.extend(kind);
            v.extend(body);
            v.extend([0; 4]);
        }
        v
    }

    #[test]
    fn a_jpeg_or_png_states_its_size_turned_by_its_exif_orientation() {
        for (o, want) in [
            (1, (800, 600)),
            (3, (800, 600)),
            (5, (600, 800)),
            (6, (600, 800)),
            (8, (600, 800)),
            (9, (800, 600)),
        ] {
            assert_eq!(dimensions(&jpeg_exif(exif_le(o), 800, 600)), Some(want), "JPEG {o}");
            assert_eq!(dimensions(&jpeg_exif(exif_be(o), 800, 600)), Some(want), "JPEG {o}");
            assert_eq!(dimensions(&png_exif(&exif_le(o))), Some(want), "PNG {o}");
        }
        let mut late = png_head(800, 600);
        late.extend([0; 4]);
        for (kind, body) in [(b"IDAT", &[0; 4][..]), (b"eXIf", &exif_le(6))] {
            late.extend((body.len() as u32).to_be_bytes());
            late.extend(kind);
            late.extend(body);
            late.extend([0; 4]);
        }
        assert_eq!(dimensions(&late), Some((800, 600)), "an eXIf after IDAT is not read");
    }

    fn bmp_head(dib: u32, w: i32, h: i32) -> Vec<u8> {
        let mut v = b"BM".to_vec();
        v.extend([0; 12]);
        v.extend(dib.to_le_bytes());
        if dib == 12 {
            v.extend((w as u16).to_le_bytes());
            v.extend((h as u16).to_le_bytes());
        } else {
            v.extend(w.to_le_bytes());
            v.extend(h.to_le_bytes());
        }
        v.extend([1, 0, 24, 0]);
        v
    }

    fn webp_head(fourcc: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut v = b"RIFF\0\0\0\0WEBP".to_vec();
        v.extend(fourcc);
        v.extend((data.len() as u32).to_le_bytes());
        v.extend(data);
        v
    }

    fn jxl_head(w: u32, h: u32, ratio: u32) -> Vec<u8> {
        jxl_oriented(w, h, ratio, 1)
    }

    /// A codestream up to `orientation`, bits least significant first: the small form (sides in
    /// eighths up to 256) when both sides allow it, else the 9-, 13-, 18- or 30-bit form, with the
    /// width explicit (`ratio` 0) or from `ratio`.
    fn jxl_oriented(w: u32, h: u32, ratio: u32, orientation: u32) -> Vec<u8> {
        let mut bits: Vec<bool> = Vec::new();
        let mut put = |v: u32, n: u32| bits.extend((0..n).map(|i| v >> i & 1 == 1));
        let small =
            w.is_multiple_of(8) && h.is_multiple_of(8) && w <= 256 && h <= 256 && ratio == 0;
        let side = |put: &mut dyn FnMut(u32, u32), v: u32| {
            let (sel, n) = [(0, 9), (1, 13), (2, 18), (3, 30)]
                .into_iter()
                .find(|&(_, n)| v - 1 < 1 << n)
                .unwrap();
            put(sel, 2);
            put(v - 1, n);
        };
        put(small as u32, 1);
        if small {
            put(h / 8 - 1, 5);
        } else {
            side(&mut put, h);
        }
        put(ratio, 3);
        if ratio == 0 {
            if small {
                put(w / 8 - 1, 5);
            } else {
                side(&mut put, w);
            }
        }
        match orientation {
            1 => put(1, 1),
            o => {
                put(0b10, 2);
                put(o - 1, 3);
            }
        }
        let mut v = vec![0xff, 0x0a];
        v.extend(
            bits.chunks(8)
                .map(|c| c.iter().enumerate().fold(0u8, |b, (i, &on)| b | u8::from(on) << i)),
        );
        v
    }

    fn jxl_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend(kind);
        v.extend(body);
        v
    }

    #[test]
    fn a_jxl_codestream_and_container_state_their_size() {
        assert_eq!(dimensions(&jxl_head(64, 48, 0)), Some((64, 48)));
        assert_eq!(dimensions(&jxl_head(256, 8, 0)), Some((256, 8)));
        assert_eq!(dimensions(&jxl_head(1921, 1081, 0)), Some((1921, 1081)));
        assert_eq!(dimensions(&jxl_head(20_000, 300_000, 0)), Some((20_000, 300_000)));
        assert_eq!(dimensions(&jxl_head(0, 1080, 5)), Some((1920, 1080)), "16:9");
        assert_eq!(dimensions(&jxl_head(0, 1000, 2)), Some((1200, 1000)), "12:10");
        let mut file = jxl_box(b"JXL ", &[0x0d, 0x0a, 0x87, 0x0a]);
        file.extend(jxl_box(b"ftyp", b"jxl \0\0\0\0jxl "));
        file.extend(jxl_box(b"jxll", &[5]));
        file.extend(jxl_box(b"jxlc", &jxl_head(800, 600, 0)));
        assert_eq!(dimensions(&file), Some((800, 600)));
        let mut parts = file[..file.len() - jxl_head(800, 600, 0).len() - 8].to_vec();
        let mut first = 0u32.to_be_bytes().to_vec();
        first.extend(jxl_head(640, 480, 0));
        parts.extend(jxl_box(b"jxlp", &first));
        assert_eq!(dimensions(&parts), Some((640, 480)));
        let split = jxl_head(20_000, 20_000, 0);
        let mut joined = file[..file.len() - jxl_head(800, 600, 0).len() - 8].to_vec();
        for (index, part) in [(0u32, &split[..2]), (1, &split[2..5]), (0x8000_0002, &split[5..])] {
            let mut body = index.to_be_bytes().to_vec();
            body.extend(part);
            joined.extend(jxl_box(b"jxlp", &body));
            joined.extend(jxl_box(b"Exif", &[0; 6]));
        }
        assert_eq!(
            dimensions(&joined),
            Some((20_000, 20_000)),
            "jxlp parts join across the header"
        );
        assert_eq!(dimensions(&[0xff, 0x0a, 0x00]), None, "cut short");
    }

    #[test]
    fn a_jxl_states_its_size_turned_by_its_orientation() {
        for (o, want) in [
            (1, (64, 48)),
            (2, (64, 48)),
            (4, (64, 48)),
            (5, (48, 64)),
            (6, (48, 64)),
            (7, (48, 64)),
            (8, (48, 64)),
        ] {
            assert_eq!(dimensions(&jxl_oriented(64, 48, 0, o)), Some(want), "{o}");
        }
        assert_eq!(dimensions(&jxl_oriented(0, 1080, 5, 6)), Some((1080, 1920)));
    }

    #[test]
    fn a_jpeg_is_scanned_past_its_app_segments_to_the_frame() {
        assert_eq!(dimensions(&jpeg_head(0xc0, 40, 800, 600)), Some((800, 600)));
        // A progressive frame, behind a full-size 64 KiB Exif segment.
        let big = jpeg_head(0xc2, 65533, 4032, 3024);
        assert_eq!(dimensions(&big), Some((4032, 3024)));
        // Bytes that belong to no segment.
        let stray = [&big[..2], &[0, 7, 0xff, 0], &big[2..]].concat();
        assert_eq!(dimensions(&stray), Some((4032, 3024)));
        for (segments, want) in [(5, Some((4032, 3024))), (300, None)] {
            let app1 = big[20..20 + 4 + 65533].repeat(segments);
            let far = [&big[..20], &app1, &big[20..]].concat();
            let head = head_of(&mut std::io::Cursor::new(far)).expect("a read");
            assert_eq!(dimensions(&head), want, "{segments} segments ahead of the frame");
            assert!(head.len() <= JPEG_MOST);
        }
    }

    #[test]
    fn a_jpeg_states_the_coefficients_its_decoder_holds() {
        let held = |file: &[u8]| jpeg_coefficients(&mut &file[..]);
        // A Huffman table's segment, then a scan of the first `n` components.
        let scan = |mut head: Vec<u8>, n: u8| {
            head.extend([0xff, 0xc4, 0, 3, 0, 0xff, 0xda, 0, 6 + 2 * n, n]);
            head
        };
        let (whole, small) = ((16_384, 16_384), (17, 16));
        // One part at full size and two at a quarter of it.
        for (sof, (w, h), n, want) in [
            (0xc2, whole, 3, 3 << 28),
            (0xc2, small, 3, 2 * 6 * 64 * 2),
            (0xc0, small, 1, 2 * 6 * 64 * 4),
            (0xc0, whole, 3, 0),
        ] {
            let jpeg = scan(jpeg_head(sof, 40, w, h), n);
            assert_eq!(held(&jpeg), Some(want), "{sof:x} {w}x{h}, {n} in the first scan");
        }
        let mut even = jpeg_head(0xc2, 40, 16, 8);
        let first = even.len() - 8;
        even[first] = 0x11;
        assert_eq!(held(&scan(even, 3)), Some(2 * 3 * 128), "every part at full size");
        assert_eq!(held(&png_head(16_384, 16_384)), Some(0), "no JPEG");
        assert_eq!(held(&[0xff, 0xd8, 0xff, 0xda, 0, 8]), None, "no frame header");
    }

    #[test]
    fn a_gif_states_its_logical_screen() {
        let mut v = b"GIF89a".to_vec();
        v.extend(320u16.to_le_bytes());
        v.extend(200u16.to_le_bytes());
        v.extend([0xf7, 0, 0]);
        assert_eq!(dimensions(&v), Some((320, 200)));
    }

    #[test]
    fn a_bmp_reads_either_header_and_a_top_down_height() {
        assert_eq!(dimensions(&bmp_head(40, 640, 480)), Some((640, 480)));
        assert_eq!(dimensions(&bmp_head(124, 640, -480)), Some((640, 480)));
        assert_eq!(dimensions(&bmp_head(12, 32, 16)), Some((32, 16)));
        assert_eq!(dimensions(&bmp_head(40, -640, 480)), None);
    }

    #[test]
    fn a_webp_reads_each_first_chunk() {
        let mut lossy = vec![0x30, 0x01, 0x00, 0x9d, 0x01, 0x2a];
        // A scaling code in the top 2 bits is not part of the width.
        lossy.extend((0x4000u16 | 550).to_le_bytes());
        lossy.extend(368u16.to_le_bytes());
        assert_eq!(dimensions(&webp_head(b"VP8 ", &lossy)), Some((550, 368)));

        let bits: u32 = (400 - 1) | ((301 - 1) << 14);
        let mut lossless = vec![0x2f];
        lossless.extend(bits.to_le_bytes());
        assert_eq!(dimensions(&webp_head(b"VP8L", &lossless)), Some((400, 301)));

        let mut ext = vec![0x10, 0, 0, 0];
        ext.extend(&(70_000u32 - 1).to_le_bytes()[..3]);
        ext.extend(&(2_000u32 - 1).to_le_bytes()[..3]);
        assert_eq!(dimensions(&webp_head(b"VP8X", &ext)), Some((70_000, 2_000)));
    }

    /// A TIFF of `pixels` bytes between its header and its IFD of `entries` (tag, type, value).
    fn tiff_file(big: bool, pixels: usize, entries: &[(u16, u16, u32)]) -> Vec<u8> {
        let short = |v: u16| {
            if big { v.to_be_bytes() } else { v.to_le_bytes() }
        };
        let long = |v: u32| {
            if big { v.to_be_bytes() } else { v.to_le_bytes() }
        };
        let mut v = if big { b"MM\0*" } else { b"II*\0" }.to_vec();
        v.extend(long(8 + pixels as u32));
        v.resize(8 + pixels, 0x55);
        v.extend(short(entries.len() as u16));
        for &(tag, kind, value) in entries {
            v.extend(short(tag));
            v.extend(short(kind));
            v.extend(long(1));
            match kind {
                SHORT => v.extend([short(value as u16), [0, 0]].concat()),
                _ => v.extend(long(value)),
            }
        }
        v.extend([0; 4]);
        v
    }

    #[test]
    fn a_tiff_states_its_upright_size_before_or_after_its_pixels() {
        let size = [(0x100, SHORT, 1000), (0x101, LONG, 700)];
        let turned = [&size[..], &[(0x112, SHORT, 6)]].concat();
        let preview = [&[(0xfe, LONG, 1)], &size[..]].concat();
        for big in [false, true] {
            for pixels in [0, HEAD_BYTES - 20, 3 * HEAD_BYTES] {
                let read = |entries: &[(u16, u16, u32)]| {
                    let file = tiff_file(big, pixels, entries);
                    let head = head_of(&mut std::io::Cursor::new(file)).expect("a read");
                    assert!(head.len() <= HEAD_BYTES);
                    dimensions(&head)
                };
                let at = format!("big {big}, {pixels} bytes of pixels");
                assert_eq!(read(&size), Some((1000, 700)), "{at}");
                assert_eq!(read(&turned), Some((700, 1000)), "{at}");
                assert_eq!(read(&preview), None, "{at}: IFD0 is a preview");
                assert_eq!(read(&size[..1]), None, "{at}: no height");
            }
        }
        let mut lost = tiff_file(false, 3 * HEAD_BYTES, &size);
        lost.truncate(2 * HEAD_BYTES);
        let head = head_of(&mut std::io::Cursor::new(lost)).expect("a read");
        assert_eq!(dimensions(&head), None, "an IFD past the file's end");
    }

    #[test]
    fn a_cut_short_or_foreign_head_has_no_size() {
        let cases: [Vec<u8>; 8] = [
            Vec::new(),
            png_head(800, 600)[..20].to_vec(),
            // The frame header lies past the end of what was read.
            jpeg_head(0xc0, 1000, 800, 600)[..500].to_vec(),
            bmp_head(40, 640, 480)[..20].to_vec(),
            b"GIF89a\x40".to_vec(),
            b"not an image at all, only some text".to_vec(),
            png_head(0, 600),
            // The scan comes before any frame.
            [&[0xff, 0xd8, 0xff, 0xc4, 0, 4, 0, 0][..], &[0xff, 0xda, 0, 8]].concat(),
        ];
        for head in cases {
            assert_eq!(dimensions(&head), None, "{head:?}");
        }
    }

    #[test]
    fn an_avif_is_known_by_its_brands() {
        const AVIF: &[u8] = b"\0\0\0\x1cftypavif\0\0\0\0avifmif1miaf\0\0\x01\x0ameta";
        assert!(is_avif(AVIF));
        let seq = b"\0\0\0\x18ftypavis\0\0\0\0msf1miaf";
        assert!(is_avif(seq));
        let heif_av1 = b"\0\0\0\x14ftypmif1\0\0\0\0miaf\0\0\0\x0cav1C\x81\0\0\0";
        assert!(is_avif(heif_av1), "HEIF brands with an AV1 configuration");
        let heic = b"\0\0\0\x18ftypheic\0\0\0\0mif1heic\0\0\0\x0chvcC\0\0\0\0";
        assert!(!is_avif(heic) && is_heic(heic) && !is_heic(AVIF));
        assert!(!is_avif(b"\0\0\0\x18ftypisom\0\0\0\0isomavc1"), "an MP4");
        assert!(!is_avif(&AVIF[..10]));
    }
}
