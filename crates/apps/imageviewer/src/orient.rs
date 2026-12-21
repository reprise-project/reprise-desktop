//! Turns and flips: the eight ways a picture can face, as pixels moved and as a JPEG's Exif
//! orientation. A JPEG turns by its orientation alone, its coded picture and every other segment
//! left as they were. The first Exif segment, which other programs read, states the facing: its
//! IFD0 Orientation is rewritten, or added in a copy of IFD0 when it has none. A JPEG without
//! Exif gets a new segment after its JFIF header. Later Exif segments and an XMP
//! `tiff:Orientation` are set to match. The file is left as it is when its first Exif segment
//! does not parse or has no room for the entry, or when its last Exif segment, which decoders
//! read, does not parse, states another facing or has no Orientation entry. A JPEG copy coded
//! again upright carries the first Exif segment, set to upright ([`upright_exif`]).

use reprisekit::controls::imageview::source_of;

/// A picture's facing: mirrored left to right when `mirror`, then turned `turns` quarter turns
/// clockwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Orient {
    mirror: bool,
    turns: u8,
}

impl Orient {
    pub const UPRIGHT: Orient = Orient::new(false, 0);
    pub const CW: Orient = Orient::new(false, 1);
    pub const CCW: Orient = Orient::new(false, 3);
    pub const FLIP_H: Orient = Orient::new(true, 0);
    pub const FLIP_V: Orient = Orient::new(true, 2);

    const fn new(mirror: bool, turns: u8) -> Orient {
        Orient { mirror, turns }
    }

    pub fn turns(n: u8) -> Orient {
        Orient::new(false, n % 4)
    }

    /// The facing an Exif Orientation value (1 to 8) shows the stored picture in.
    pub fn from_exif(v: u16) -> Option<Orient> {
        Some(match v {
            1 => Orient::new(false, 0),
            2 => Orient::new(true, 0),
            3 => Orient::new(false, 2),
            4 => Orient::new(true, 2),
            5 => Orient::new(true, 3),
            6 => Orient::new(false, 1),
            7 => Orient::new(true, 1),
            8 => Orient::new(false, 3),
            _ => return None,
        })
    }

    pub fn exif(self) -> u16 {
        match (self.mirror, self.turns % 4) {
            (false, 0) => 1,
            (true, 0) => 2,
            (false, 2) => 3,
            (true, 2) => 4,
            (true, 3) => 5,
            (false, 1) => 6,
            (true, 1) => 7,
            _ => 8,
        }
    }

    /// `self`, then `next`.
    pub fn then(self, next: Orient) -> Orient {
        // A mirror after a turn is the mirror first and the turn the other way.
        let turns = match next.mirror {
            true => (4 - self.turns % 4) % 4,
            false => self.turns,
        };
        Orient::new(self.mirror ^ next.mirror, (turns + next.turns) % 4)
    }

    pub fn size(self, (w, h): (u32, u32)) -> (u32, u32) {
        if self.turns % 2 == 1 { (h, w) } else { (w, h) }
    }

    /// `px`, `w` x `h` row by row, facing this way.
    pub fn apply<T: Copy>(self, px: &[T], (w, h): (u32, u32)) -> Vec<T> {
        let (tw, th) = self.size((w, h));
        let mut out = Vec::with_capacity(px.len());
        for y in 0..th {
            for x in 0..tw {
                let (sx, sy) = source_of(x, y, (w, h), self.turns);
                let sx = if self.mirror { w - 1 - sx } else { sx };
                out.push(px[sy as usize * w as usize + sx as usize]);
            }
        }
        out
    }
}

pub fn is_jpeg(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xff, 0xd8, 0xff])
}

const EXIF: &[u8] = b"Exif\0\0";
const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

/// A segment ahead of a JPEG's first scan: its marker, the offset of its `FF`, and its body.
struct Segment {
    marker: u8,
    start: usize,
    body: std::ops::Range<usize>,
}

/// `jpeg`'s segments up to its first scan, and the offset of that scan's (or the end's) marker.
fn segments(jpeg: &[u8]) -> Option<(Vec<Segment>, usize)> {
    if !is_jpeg(jpeg) {
        return None;
    }
    let mut out = Vec::new();
    let mut at = 2;
    loop {
        if *jpeg.get(at)? != 0xff {
            return None;
        }
        let start = at;
        while *jpeg.get(at)? == 0xff {
            at += 1;
        }
        let marker = jpeg[at];
        at += 1;
        match marker {
            0x01 | 0xd0..=0xd8 => continue,
            0xd9 | 0xda => return Some((out, start)),
            _ => {}
        }
        let len = usize::from(u16::from_be_bytes([*jpeg.get(at)?, *jpeg.get(at + 1)?]));
        let end = at
            .checked_add(len)
            .filter(|&e| len >= 2 && e <= jpeg.len())?;
        out.push(Segment {
            marker,
            start,
            body: at + 2..end,
        });
        at = end;
    }
}

/// An Exif TIFF's byte order and IFD0, read with bounds checked.
struct Tiff<'a> {
    bytes: &'a [u8],
    big: bool,
    /// IFD0's offset and entry count; its entries and next-IFD offset lie inside `bytes`.
    ifd: usize,
    count: usize,
}

impl Tiff<'_> {
    fn of(bytes: &[u8]) -> Option<Tiff<'_>> {
        let big = match bytes.get(..4)? {
            b"II*\0" => false,
            b"MM\0*" => true,
            _ => return None,
        };
        let mut t = Tiff {
            bytes,
            big,
            ifd: 0,
            count: 0,
        };
        t.ifd = usize::try_from(t.u32_at(4)?).ok()?;
        t.count = t.count_at(t.ifd)?;
        Some(t)
    }

    /// The entry count of the IFD at `ifd`, when its entries and next-IFD offset lie inside.
    fn count_at(&self, ifd: usize) -> Option<usize> {
        let count = usize::from(self.u16_at(ifd)?);
        self.bytes.get(ifd..ifd.checked_add(2 + 12 * count + 4)?)?;
        Some(count)
    }

    /// The offset of the entry tagged `tag` in the IFD at `ifd` of `count` entries.
    fn find(&self, ifd: usize, count: usize, tag: u16) -> Option<usize> {
        (0..count)
            .map(|i| ifd + 2 + 12 * i)
            .find(|&at| self.u16_at(at) == Some(tag))
    }

    /// The entry at `at`'s single value of type SHORT (3) or LONG (4): its type and offset.
    fn single(&self, at: usize) -> Option<(u16, usize)> {
        let kind = self.u16_at(at + 2)?;
        (matches!(kind, 3 | 4) && self.u32_at(at + 4)? == 1).then_some((kind, at + 8))
    }

    fn u16_at(&self, at: usize) -> Option<u16> {
        let b = [*self.bytes.get(at)?, *self.bytes.get(at + 1)?];
        Some(if self.big {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        })
    }

    fn u32_at(&self, at: usize) -> Option<u32> {
        let b: [u8; 4] = self.bytes.get(at..at + 4)?.try_into().ok()?;
        Some(if self.big {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        })
    }

    fn entry(&self, i: usize) -> usize {
        self.ifd + 2 + 12 * i
    }

    /// IFD0's Orientation value's offset: Ok(None) when it has no Orientation entry, Err for one
    /// that is not a single SHORT.
    fn orientation(&self) -> Result<Option<usize>, ()> {
        for i in 0..self.count {
            let at = self.entry(i);
            if self.u16_at(at) == Some(0x112) {
                return match (self.u16_at(at + 2), self.u32_at(at + 4)) {
                    (Some(3), Some(1)) => Ok(Some(at + 8)),
                    _ => Err(()),
                };
            }
        }
        Ok(None)
    }

    /// A copy of IFD0 with an Orientation entry of `v` in tag order, for the end of the TIFF.
    fn ifd_with_orientation(&self, v: u16) -> Vec<u8> {
        let short = |n: u16| {
            if self.big {
                n.to_be_bytes()
            } else {
                n.to_le_bytes()
            }
        };
        let mut entry = Vec::with_capacity(12);
        entry.extend_from_slice(&short(0x112));
        entry.extend_from_slice(&short(3));
        entry.extend_from_slice(&if self.big {
            1u32.to_be_bytes()
        } else {
            1u32.to_le_bytes()
        });
        entry.extend_from_slice(&short(v));
        entry.extend_from_slice(&[0, 0]);
        let mut out = short(self.count as u16 + 1).to_vec();
        let mut placed = false;
        for i in 0..self.count {
            let at = self.entry(i);
            if !placed && self.u16_at(at).is_some_and(|t| t > 0x112) {
                out.extend_from_slice(&entry);
                placed = true;
            }
            out.extend_from_slice(&self.bytes[at..at + 12]);
        }
        if !placed {
            out.extend_from_slice(&entry);
        }
        let next = self.entry(self.count);
        out.extend_from_slice(&self.bytes[next..next + 4]);
        out
    }
}

/// How a JPEG's facing is rewritten. Every edit keeps the file's length but `grow`'s.
struct Plan {
    /// The facing the first Exif segment states, which other programs read.
    was: Orient,
    /// Orientation values to set, each a SHORT at this offset, big-endian when true: the first
    /// Exif segment's and any later one's, so readers taking either agree.
    tags: Vec<(usize, bool)>,
    /// The digit of an XMP `tiff:Orientation`.
    xmp: Option<usize>,
    grow: Grow,
}

enum Grow {
    None,
    /// No Exif segment: a new one goes in at this offset, after a JFIF header.
    Segment(usize),
    /// The first Exif segment, its length field at `len_at` and its TIFF at `tiff`, has no
    /// Orientation entry: a copy of IFD0 with one is appended at the segment's end and the header
    /// pointed at it. Every other offset is from the TIFF's start, so nothing else moves.
    Ifd {
        len_at: usize,
        tiff: usize,
        end: usize,
    },
}

/// Why a JPEG's facing cannot be rewritten in its file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stuck {
    /// Its segments, or its first or last Exif segment, do not parse.
    Unreadable,
    /// Its first Exif segment has no room for an Orientation entry.
    Full,
    /// Its last Exif segment, which decoders read, states another facing than its first, or
    /// has no Orientation entry to set.
    Conflict,
}

/// The facing an Exif segment's TIFF states, upright without an Orientation entry.
fn facing(t: &Tiff) -> Result<Orient, Stuck> {
    Ok(match t.orientation().map_err(|()| Stuck::Unreadable)? {
        Some(at) => t
            .u16_at(at)
            .and_then(Orient::from_exif)
            .unwrap_or(Orient::UPRIGHT),
        None => Orient::UPRIGHT,
    })
}

/// How `jpeg` turns without coding its picture again.
fn plan(jpeg: &[u8]) -> Result<Plan, Stuck> {
    let (segs, scan) = segments(jpeg).ok_or(Stuck::Unreadable)?;
    let app1 = |prefix: &'static [u8]| {
        (segs.iter()).filter(move |s| s.marker == 0xe1 && jpeg[s.body.clone()].starts_with(prefix))
    };
    let mut plan = Plan {
        was: Orient::UPRIGHT,
        tags: Vec::new(),
        xmp: None,
        grow: Grow::None,
    };
    let mut exif = app1(EXIF);
    match exif.next() {
        Some(first) => {
            let tiff = first.body.start + EXIF.len();
            let t = Tiff::of(&jpeg[tiff..first.body.end]).ok_or(Stuck::Unreadable)?;
            plan.was = facing(&t)?;
            match t.orientation().map_err(|()| Stuck::Unreadable)? {
                Some(at) => plan.tags.push((tiff + at, t.big)),
                None => {
                    let grown = first.body.len() + 2 + 1 + 2 + 12 * (t.count + 1) + 4;
                    if grown > usize::from(u16::MAX) {
                        return Err(Stuck::Full);
                    }
                    plan.grow = Grow::Ifd {
                        len_at: first.body.start - 2,
                        tiff,
                        end: first.body.end,
                    };
                }
            }
        }
        None => plan.grow = Grow::Segment(after_jfif(&segs, scan)),
    }
    let mut last = None;
    for later in exif {
        let tiff = later.body.start + EXIF.len();
        let t = Tiff::of(&jpeg[tiff..later.body.end]);
        if let Some(t) = &t
            && let Ok(Some(at)) = t.orientation()
        {
            plan.tags.push((tiff + at, t.big));
        }
        last = Some(t);
    }
    if let Some(t) = last {
        let t = t.ok_or(Stuck::Unreadable)?;
        let at = t.orientation().map_err(|()| Stuck::Unreadable)?;
        if at.is_none() || facing(&t)? != plan.was {
            return Err(Stuck::Conflict);
        }
    }
    plan.xmp = app1(XMP)
        .next()
        .and_then(|s| xmp_digit(&jpeg[s.body.clone()]).map(|at| s.body.start + at));
    Ok(plan)
}

/// The offset in an XMP packet of its `tiff:Orientation` digit, as an attribute or an element.
fn xmp_digit(xmp: &[u8]) -> Option<usize> {
    const NAME: &[u8] = b"tiff:Orientation";
    let mut from = 0;
    while let Some(i) = xmp[from..].windows(NAME.len()).position(|w| w == NAME) {
        let at = from + i + NAME.len();
        let digit = match xmp.get(at..at + 2)? {
            [b'=', b'"' | b'\''] => at + 2,
            [b'>', _] => at + 1,
            _ => {
                from = at;
                continue;
            }
        };
        let close = *xmp.get(digit + 1)?;
        return (xmp.get(digit)?.is_ascii_digit() && matches!(close, b'"' | b'\'' | b'<'))
            .then_some(digit);
    }
    None
}

/// Whether `jpeg` turns without coding its picture again ([`turned_jpeg`]).
pub fn jpeg_turn(jpeg: &[u8]) -> Result<(), Stuck> {
    plan(jpeg).map(|_| ())
}

/// `jpeg` shown `by` more than it was, its coded picture and every other segment kept. Err
/// unless the new bytes parse again and state the new facing.
pub fn turned_jpeg(jpeg: &[u8], by: Orient) -> Result<Vec<u8>, Stuck> {
    let plan = plan(jpeg)?;
    let v = plan.was.then(by).exif();
    let mut out = jpeg.to_vec();
    for (at, big) in plan.tags {
        let b = if big {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        };
        out[at..at + 2].copy_from_slice(&b);
    }
    if let Some(at) = plan.xmp {
        out[at] = b'0' + v as u8;
    }
    match plan.grow {
        Grow::None => {}
        Grow::Segment(at) => {
            out.splice(at..at, exif_segment(v));
        }
        Grow::Ifd { len_at, tiff, end } => {
            let t = Tiff::of(&jpeg[tiff..end]).ok_or(Stuck::Unreadable)?;
            let pad = (end - tiff) % 2;
            let ifd = (end - tiff + pad) as u32;
            let mut added = vec![0; pad];
            added.extend(t.ifd_with_orientation(v));
            let len = u16::from_be_bytes([out[len_at], out[len_at + 1]]);
            let len = u16::try_from(added.len())
                .ok()
                .and_then(|n| len.checked_add(n))
                .ok_or(Stuck::Full)?;
            out[len_at..len_at + 2].copy_from_slice(&len.to_be_bytes());
            let b = if t.big {
                ifd.to_be_bytes()
            } else {
                ifd.to_le_bytes()
            };
            out[tiff + 4..tiff + 8].copy_from_slice(&b);
            out.splice(end..end, added);
        }
    }
    match self::plan(&out) {
        Ok(p) if p.was.exif() == v => Ok(out),
        _ => Err(Stuck::Unreadable),
    }
}

/// Where a new segment goes: after a JFIF header.
fn after_jfif(segs: &[Segment], scan: usize) -> usize {
    (segs.iter().find(|s| s.marker != 0xe0)).map_or(scan, |s| s.start)
}

/// `jpeg`'s first Exif segment for a copy of its picture coded again upright at `size`: IFD0's
/// Orientation set to upright, the Exif IFD's pixel size to `size`, and IFD1, whose thumbnail
/// shows the picture as it was, unlinked. None without one, or when IFD0 does not parse or its
/// Orientation is not a single SHORT.
pub fn upright_exif(jpeg: &[u8], (w, h): (u32, u32)) -> Option<Vec<u8>> {
    let (segs, _) = segments(jpeg)?;
    let first =
        (segs.iter()).find(|s| s.marker == 0xe1 && jpeg[s.body.clone()].starts_with(EXIF))?;
    let t = Tiff::of(&jpeg[first.body.start + EXIF.len()..first.body.end])?;
    let mut tiff = t.bytes.to_vec();
    let mut put = |at: usize, kind: u16, v: u32| {
        let b = match (kind, t.big) {
            (3, true) => u16::try_from(v).ok()?.to_be_bytes().to_vec(),
            (3, false) => u16::try_from(v).ok()?.to_le_bytes().to_vec(),
            (_, true) => v.to_be_bytes().to_vec(),
            (_, false) => v.to_le_bytes().to_vec(),
        };
        tiff[at..at + b.len()].copy_from_slice(&b);
        Some(())
    };
    if let Some(at) = t.orientation().ok()? {
        put(at, 3, 1);
    }
    put(t.entry(t.count), 4, 0);
    if let Some(at) = t.find(t.ifd, t.count, 0x8769)
        && matches!(t.u16_at(at + 2), Some(4 | 13))
        && t.u32_at(at + 4) == Some(1)
        && let Some(ifd) = t.u32_at(at + 8).and_then(|o| usize::try_from(o).ok())
        && let Some(count) = t.count_at(ifd)
    {
        for (tag, v) in [(0xa002, w), (0xa003, h)] {
            if let Some((kind, at)) = t.find(ifd, count, tag).and_then(|at| t.single(at)) {
                put(at, kind, v);
            }
        }
    }
    let mut seg = vec![0xff, 0xe1];
    seg.extend_from_slice(&jpeg[first.body.start - 2..first.body.start]);
    seg.extend_from_slice(EXIF);
    seg.extend_from_slice(&tiff);
    Some(seg)
}

/// `jpeg` with the segment `seg` put in after its JFIF header.
pub fn with_segment(jpeg: &[u8], seg: &[u8]) -> Option<Vec<u8>> {
    let (segs, scan) = segments(jpeg)?;
    let at = after_jfif(&segs, scan);
    Some([&jpeg[..at], seg, &jpeg[at..]].concat())
}

/// An APP1 Exif segment whose one IFD0 entry is Orientation `v`, big-endian.
fn exif_segment(v: u16) -> Vec<u8> {
    let mut tiff = b"MM\0*".to_vec();
    tiff.extend_from_slice(&8u32.to_be_bytes());
    tiff.extend_from_slice(&1u16.to_be_bytes());
    tiff.extend_from_slice(&[0x01, 0x12, 0, 3, 0, 0, 0, 1]);
    tiff.extend_from_slice(&v.to_be_bytes());
    tiff.extend_from_slice(&[0, 0]);
    tiff.extend_from_slice(&0u32.to_be_bytes());
    let len = (2 + EXIF.len() + tiff.len()) as u16;
    let mut seg = vec![0xff, 0xe1];
    seg.extend_from_slice(&len.to_be_bytes());
    seg.extend_from_slice(EXIF);
    seg.extend_from_slice(&tiff);
    seg
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageEncoder;
    use repriseapp::decode::{Budget, Decoders};
    use reprisekit::raster::Canvas;

    const ALL: [Orient; 4] = [Orient::CW, Orient::CCW, Orient::FLIP_H, Orient::FLIP_V];

    /// A 5x3 JPEG at quality 100, every pixel its own colour, tagged `exif` (a TIFF from its
    /// byte-order mark) when given.
    fn jpeg(exif: Option<Vec<u8>>) -> Vec<u8> {
        let img =
            image::RgbImage::from_fn(5, 3, |x, y| image::Rgb([x as u8 * 60, y as u8 * 120, 90]));
        let mut bytes = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 100);
        if let Some(exif) = exif {
            enc.set_exif_metadata(exif).unwrap();
        }
        enc.write_image(img.as_raw(), 5, 3, image::ExtendedColorType::Rgb8)
            .unwrap();
        bytes
    }

    /// A TIFF whose IFD0 holds a resolution unit of 2, then Orientation `v` when given, then a
    /// Software entry pointing at `"Reprise\0"` after the IFD.
    fn tiff(big: bool, v: Option<u16>) -> Vec<u8> {
        let short = |n: u16| {
            if big {
                n.to_be_bytes()
            } else {
                n.to_le_bytes()
            }
        };
        let long = |n: u32| {
            if big {
                n.to_be_bytes()
            } else {
                n.to_le_bytes()
            }
        };
        let count = 2 + u16::from(v.is_some());
        let mut t = if big {
            b"MM\0*".to_vec()
        } else {
            b"II*\0".to_vec()
        };
        t.extend_from_slice(&long(8));
        t.extend_from_slice(&short(count));
        let mut entry = |tag: u16, kind: u16, n: u32, value: [u8; 4]| {
            t.extend_from_slice(&short(tag));
            t.extend_from_slice(&short(kind));
            t.extend_from_slice(&long(n));
            t.extend_from_slice(&value);
        };
        let [a, b] = short(2);
        entry(0x128, 3, 1, [a, b, 0, 0]);
        if let Some(v) = v {
            let [a, b] = short(v);
            entry(0x112, 3, 1, [a, b, 0, 0]);
        }
        let software = 8 + 2 + 12 * u32::from(count) + 4;
        entry(0x131, 2, 8, long(software));
        t.extend_from_slice(&long(0));
        t.extend_from_slice(b"Reprise\0");
        t
    }

    /// IFD0's entries in `jpeg`'s first Exif segment: tag and value bytes.
    fn ifd0(jpeg: &[u8]) -> Vec<(u16, Vec<u8>)> {
        let (segs, _) = segments(jpeg).unwrap();
        let s = segs
            .iter()
            .find(|s| jpeg[s.body.clone()].starts_with(EXIF))
            .unwrap();
        let t = Tiff::of(&jpeg[s.body.start + EXIF.len()..s.body.end]).unwrap();
        (0..t.count)
            .map(|i| {
                let at = t.entry(i);
                (t.u16_at(at).unwrap(), t.bytes[at + 8..at + 12].to_vec())
            })
            .collect()
    }

    /// `jpeg` with an APP1 segment of `body` in at `at`.
    fn with_app1(jpeg: &[u8], at: usize, body: &[u8]) -> Vec<u8> {
        let mut out = jpeg[..at].to_vec();
        out.extend_from_slice(&[0xff, 0xe1]);
        out.extend_from_slice(&(body.len() as u16 + 2).to_be_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(&jpeg[at..]);
        out
    }

    fn exif_body(tiff: &[u8]) -> Vec<u8> {
        [EXIF, tiff].concat()
    }

    fn decoded(bytes: &[u8]) -> Canvas {
        Decoders::default_set()
            .decode(bytes, (u32::MAX, u32::MAX), Budget::viewer())
            .unwrap()
            .canvas
    }

    /// The span of the segment starting at `at` (its marker), to its end.
    fn segment_at(bytes: &[u8], at: usize) -> std::ops::Range<usize> {
        let len = usize::from(u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]));
        at..at + 2 + len
    }

    fn app1_at(bytes: &[u8]) -> usize {
        (2..bytes.len())
            .find(|&i| bytes[i] == 0xff && bytes[i + 1] == 0xe1)
            .expect("an APP1")
    }

    #[test]
    fn a_mirror_or_turn_after_any_facing_composes_as_the_pixels_do() {
        let px: Vec<u32> = (0..15).collect();
        for v in 1..=8 {
            let o = Orient::from_exif(v).unwrap();
            assert_eq!(o.exif(), v);
            for by in ALL {
                let twice = by.apply(&o.apply(&px, (5, 3)), o.size((5, 3)));
                assert_eq!(o.then(by).apply(&px, (5, 3)), twice, "{v} then {by:?}");
            }
        }
    }

    #[test]
    fn exif_turns_and_flips_face_the_way_their_names_say() {
        let px = [1, 2, 3, 4, 5, 6];
        assert_eq!(Orient::CW.apply(&px, (3, 2)), [4, 1, 5, 2, 6, 3]);
        assert_eq!(Orient::CCW.apply(&px, (3, 2)), [3, 6, 2, 5, 1, 4]);
        assert_eq!(Orient::FLIP_H.apply(&px, (3, 2)), [3, 2, 1, 6, 5, 4]);
        assert_eq!(Orient::FLIP_V.apply(&px, (3, 2)), [4, 5, 6, 1, 2, 3]);
        let shown = |v| Orient::from_exif(v).unwrap().apply(&px, (3, 2));
        assert_eq!(shown(6), Orient::CW.apply(&px, (3, 2)));
        assert_eq!(shown(5), [1, 4, 2, 5, 3, 6], "5 is the transpose");
        assert_eq!(shown(7), [6, 3, 5, 2, 4, 1], "7 is the transverse");
    }

    #[test]
    fn a_tagged_jpeg_turns_by_its_tag_alone_from_each_of_the_eight_facings_in_either_byte_order() {
        for (big, v) in [false, true]
            .into_iter()
            .flat_map(|b| (1..=8).map(move |v| (b, v)))
        {
            let before = jpeg(Some(tiff(big, Some(v))));
            let shown = decoded(&before);
            let app1 = segment_at(&before, app1_at(&before));
            for by in ALL {
                let after = turned_jpeg(&before, by).expect("a tag to rewrite");
                assert_eq!(after.len(), before.len());
                let changed: Vec<usize> = (0..before.len())
                    .filter(|&i| before[i] != after[i])
                    .collect();
                assert!(
                    changed.iter().all(|i| app1.contains(i)),
                    "{big} {v} {by:?}: only the Exif segment changes, at {changed:?}"
                );
                let want = by.apply(&shown.pixels, (shown.width, shown.height));
                let got = decoded(&after);
                assert_eq!(
                    (got.width, got.height),
                    by.size((shown.width, shown.height)),
                    "{v} {by:?}"
                );
                assert!(
                    got.pixels == want,
                    "{v} {by:?}: the decoder shows the picture turned"
                );
            }
        }
    }

    #[test]
    fn a_jpeg_without_exif_gets_a_segment_after_its_jfif_header_and_nothing_else_moves() {
        let before = jpeg(None);
        assert_eq!(&before[2..4], [0xff, 0xe0], "a JFIF header first");
        let jfif = segment_at(&before, 2);
        let after = turned_jpeg(&before, Orient::CW).unwrap();
        let app1 = segment_at(&after, jfif.end);
        assert_eq!(&after[app1.start..app1.start + 2], [0xff, 0xe1]);
        assert_eq!(after[..jfif.end], before[..jfif.end]);
        assert_eq!(after[app1.end..], before[jfif.end..]);
        let shown = decoded(&before);
        let got = decoded(&after);
        assert!(got.pixels == Orient::CW.apply(&shown.pixels, (5, 3)));
        let again = turned_jpeg(&after, Orient::CW).unwrap();
        assert_eq!(
            again.len(),
            after.len(),
            "the second turn rewrites the new tag"
        );
        assert!(
            decoded(&again).pixels == Orient::from_exif(3).unwrap().apply(&shown.pixels, (5, 3))
        );
    }

    #[test]
    fn an_exif_segment_without_an_orientation_gets_one_and_keeps_its_other_entries() {
        for big in [false, true] {
            let before = jpeg(Some(tiff(big, None)));
            let shown = decoded(&before);
            let app1 = segment_at(&before, app1_at(&before));
            for by in ALL {
                let after = turned_jpeg(&before, by).expect("room for a tag");
                let grown = segment_at(&after, app1.start);
                assert_eq!(
                    after[..app1.start + 2],
                    before[..app1.start + 2],
                    "{big} {by:?}"
                );
                assert_eq!(after[grown.end..], before[app1.end..], "{big} {by:?}");
                let entries = ifd0(&after);
                let tags: Vec<u16> = entries.iter().map(|e| e.0).collect();
                assert_eq!(tags, [0x112, 0x128, 0x131], "{big} {by:?}: in tag order");
                assert_eq!(entries[1..], ifd0(&before), "the Software offset unchanged");
                let tiff_at = app1.start + 4 + EXIF.len();
                let mut kept = before[tiff_at..app1.end].to_vec();
                assert_ne!(kept[4..8], after[tiff_at + 4..tiff_at + 8], "IFD0 moved");
                kept[4..8].copy_from_slice(&after[tiff_at + 4..tiff_at + 8]);
                assert_eq!(
                    after[tiff_at..app1.end],
                    kept[..],
                    "{big} {by:?}: the old TIFF is kept but for the IFD0 offset"
                );
                let got = decoded(&after);
                assert!(
                    got.pixels == by.apply(&shown.pixels, (shown.width, shown.height)),
                    "{big} {by:?}: the decoder shows the picture turned"
                );
                let again = turned_jpeg(&after, by).unwrap();
                assert_eq!(again.len(), after.len(), "the second turn rewrites the tag");
            }
        }
    }

    #[test]
    fn an_exif_segment_after_fill_bytes_gets_an_orientation_and_its_length_grows() {
        for (big, fill) in [false, true]
            .into_iter()
            .flat_map(|b| (1..=2).map(move |n| (b, n)))
        {
            let plain = jpeg(Some(tiff(big, None)));
            let at = app1_at(&plain);
            let mut before = plain[..at].to_vec();
            before.resize(at + fill, 0xff);
            before.extend_from_slice(&plain[at..]);
            let app1 = segment_at(&before, at + fill);
            let shown = decoded(&before);
            for by in ALL {
                let after = turned_jpeg(&before, by).expect("room for a tag");
                assert!(segments(&after).is_some(), "{big} {fill} {by:?}: parses");
                assert_eq!(after[..app1.start + 2], before[..app1.start + 2]);
                let grown = segment_at(&after, app1.start);
                assert_eq!(
                    grown.len() - app1.len(),
                    after.len() - before.len(),
                    "{big} {fill} {by:?}: the length field counts the added IFD"
                );
                assert_eq!(after[grown.end..], before[app1.end..]);
                let tags: Vec<u16> = ifd0(&after).iter().map(|e| e.0).collect();
                assert_eq!(tags, [0x112, 0x128, 0x131], "{big} {fill} {by:?}");
                let got = decoded(&after);
                assert!(
                    got.pixels == by.apply(&shown.pixels, (shown.width, shown.height)),
                    "{big} {fill} {by:?}: the decoder shows the picture turned"
                );
            }
        }
    }

    #[test]
    fn every_exif_segment_and_the_xmp_orientation_say_the_first_segments_facing_turned() {
        let base = jpeg(Some(tiff(false, Some(6))));
        let xmp = [
            XMP,
            b"<x:xmpmeta><rdf:Description tiff:Orientation=\"1\"/></x:xmpmeta>",
        ]
        .concat();
        let first = segment_at(&base, app1_at(&base)).end;
        let second = with_app1(&base, first, &exif_body(&tiff(true, Some(6))));
        let before = with_app1(&second, segment_at(&second, first).end, &xmp);
        let after = turned_jpeg(&before, Orient::CW).unwrap();
        assert_eq!(after.len(), before.len());
        let (segs, _) = segments(&after).unwrap();
        let values: Vec<u16> = (segs.iter())
            .filter(|s| after[s.body.clone()].starts_with(EXIF))
            .map(|s| {
                let t = Tiff::of(&after[s.body.start + EXIF.len()..s.body.end]).unwrap();
                t.u16_at(t.orientation().unwrap().unwrap()).unwrap()
            })
            .collect();
        assert_eq!(values, [3, 3], "6 turned clockwise, in both segments");
        let text = String::from_utf8_lossy(&after);
        assert!(text.contains("tiff:Orientation=\"3\""), "the XMP agrees");
        assert_eq!(
            xmp_digit(b"<tiff:Orientation>8</tiff:Orientation>"),
            Some(18)
        );
        assert_eq!(xmp_digit(b"tiff:Orientation=\"10\""), None);
    }

    #[test]
    fn a_first_exif_segment_that_does_not_parse_leaves_the_jpeg_alone() {
        let bad_ifd = jpeg(Some(b"MM\0*\0\0\x01\0".to_vec()));
        assert_eq!(jpeg_turn(&bad_ifd), Err(Stuck::Unreadable));
        assert_eq!(turned_jpeg(&bad_ifd, Orient::CW), Err(Stuck::Unreadable));
        let mut long = tiff(true, Some(1));
        long[26..30].copy_from_slice(&[0, 0, 0, 2]);
        assert_eq!(
            jpeg_turn(&jpeg(Some(long))),
            Err(Stuck::Unreadable),
            "an Orientation of two"
        );
        let full = vec![0; 65440];
        let mut crowded = tiff(true, None);
        crowded.extend_from_slice(&full);
        assert_eq!(
            jpeg_turn(&jpeg(Some(crowded))),
            Err(Stuck::Full),
            "no room left in the segment"
        );
        assert_eq!(
            jpeg_turn(b"\xff\xd8\xff\xe0\x00"),
            Err(Stuck::Unreadable),
            "cut short"
        );
    }

    /// `jpeg(first)` with a second Exif segment of `last` after the first.
    fn two_exif(first: Vec<u8>, last: &[u8]) -> Vec<u8> {
        let base = jpeg(Some(first));
        with_app1(&base, segment_at(&base, app1_at(&base)).end, last)
    }

    #[test]
    fn a_last_exif_segment_that_states_another_facing_or_does_not_parse_leaves_the_jpeg_alone() {
        let six = exif_body(&tiff(false, Some(6)));
        for (first, last, want) in [
            (Some(1), six.clone(), Err(Stuck::Conflict)),
            (None, six.clone(), Err(Stuck::Conflict)),
            (
                Some(6),
                exif_body(b"MM\0*\0\0\x01\0"),
                Err(Stuck::Unreadable),
            ),
            (Some(6), six.clone(), Ok(())),
            (Some(1), exif_body(&tiff(true, None)), Err(Stuck::Conflict)),
            (None, exif_body(&tiff(true, None)), Err(Stuck::Conflict)),
        ] {
            let bytes = two_exif(tiff(false, first), &last);
            assert_eq!(jpeg_turn(&bytes), want, "{first:?} then {last:?}");
        }
        let agreed = two_exif(tiff(false, Some(1)), &exif_body(&tiff(true, Some(1))));
        let shown = decoded(&agreed);
        let after = turned_jpeg(&agreed, Orient::CW).expect("both upright");
        assert!(
            decoded(&after).pixels == Orient::CW.apply(&shown.pixels, (5, 3)),
            "the decoder, reading the last segment, shows the turn"
        );
    }

    #[test]
    fn an_odd_length_tiff_gets_a_pad_byte_before_the_new_ifd0() {
        let mut odd = tiff(true, None);
        odd.push(0xaa);
        let before = jpeg(Some(odd.clone()));
        let app1 = segment_at(&before, app1_at(&before));
        let after = turned_jpeg(&before, Orient::CW).expect("room for a tag");
        let tiff_at = app1.start + 4 + EXIF.len();
        let ifd = u32::from_be_bytes(after[tiff_at + 4..tiff_at + 8].try_into().unwrap());
        assert_eq!(ifd as usize, odd.len() + 1, "IFD0 after the pad byte");
        assert_eq!(ifd % 2, 0, "IFD0 starts on a word boundary");
        assert_eq!(after[tiff_at + odd.len()], 0, "the pad byte is zero");
        let grown = segment_at(&after, app1.start);
        assert_eq!(grown.len(), app1.len() + 1 + 2 + 12 * 3 + 4);
        assert_eq!(after[grown.end..], before[app1.end..]);
        let tags: Vec<u16> = ifd0(&after).iter().map(|e| e.0).collect();
        assert_eq!(tags, [0x112, 0x128, 0x131]);
    }

    /// A TIFF whose IFD0 holds Orientation `v`, a pointer to an Exif IFD and a link to an IFD1;
    /// the Exif IFD holds a date taken and a pixel size of 5 (a SHORT) by 3 (a LONG).
    fn photo_tiff(big: bool, v: u16) -> Vec<u8> {
        let short = |n: u16| {
            if big {
                n.to_be_bytes()
            } else {
                n.to_le_bytes()
            }
        };
        let long = |n: u32| {
            if big {
                n.to_be_bytes()
            } else {
                n.to_le_bytes()
            }
        };
        let mut t = if big {
            b"MM\0*".to_vec()
        } else {
            b"II*\0".to_vec()
        };
        t.extend_from_slice(&long(8));
        let ifd = |t: &mut Vec<u8>, entries: &[(u16, u16, u32, [u8; 4])], next: u32| {
            t.extend_from_slice(&short(entries.len() as u16));
            for &(tag, kind, n, value) in entries {
                t.extend_from_slice(&short(tag));
                t.extend_from_slice(&short(kind));
                t.extend_from_slice(&long(n));
                t.extend_from_slice(&value);
            }
            t.extend_from_slice(&long(next));
        };
        let [a, b] = short(v);
        ifd(
            &mut t,
            &[(0x112, 3, 1, [a, b, 0, 0]), (0x8769, 4, 1, long(38))],
            100,
        );
        let [a, b] = short(5);
        let size = [
            (0x9003, 2, 20, long(80)),
            (0xa002, 3, 1, [a, b, 0, 0]),
            (0xa003, 4, 1, long(3)),
        ];
        ifd(&mut t, &size, 0);
        t.extend_from_slice(b"2024:07:15 20:05:00\0");
        let [a, b] = short(6);
        ifd(&mut t, &[(0x103, 3, 1, [a, b, 0, 0])], 0);
        t
    }

    #[test]
    fn a_copy_s_exif_is_upright_at_its_new_size_with_its_date_and_no_thumbnail() {
        for big in [false, true] {
            let before = jpeg(Some(photo_tiff(big, 8)));
            let app1 = segment_at(&before, app1_at(&before));
            let seg = upright_exif(&before, (40, 30)).expect("an Exif segment");
            assert_eq!(seg.len(), app1.len(), "{big}: no byte added");
            let t = Tiff::of(&seg[4 + EXIF.len()..]).unwrap();
            let at = t.orientation().unwrap().unwrap();
            assert_eq!(t.u16_at(at), Some(1), "{big}: upright");
            assert_eq!(t.u32_at(t.entry(t.count)), Some(0), "{big}: IFD1 unlinked");
            assert_eq!(t.u16_at(38 + 2 + 12 + 8), Some(40), "{big}: the width");
            assert_eq!(t.u32_at(38 + 2 + 24 + 8), Some(30), "{big}: the height");
            assert_eq!(&t.bytes[80..100], b"2024:07:15 20:05:00\0", "{big}");
            let copy = with_segment(&jpeg(None), &seg).expect("a JPEG");
            let got = decoded(&copy);
            assert_eq!(
                (got.width, got.height),
                (5, 3),
                "{big}: the decoder keeps it as coded"
            );
        }
        assert_eq!(upright_exif(&jpeg(None), (5, 3)), None);
    }
}
