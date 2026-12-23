//! Turns and flips: the eight ways a picture can face, as pixels moved and as a JPEG's Exif
//! orientation. A JPEG turns by its orientation alone, its coded picture and every other segment
//! left as they were. The first Exif segment, which other programs read, states the facing: its
//! IFD0 Orientation is rewritten, or added in a copy of IFD0 when it has none. A JPEG without
//! Exif gets a new segment after its JFIF header. Later Exif segments and an XMP
//! `tiff:Orientation` are set to match. The file is left as it is when its first Exif segment
//! does not parse or has no room for the entry, or when its last Exif segment, which decoders
//! read, does not parse, states another facing or has no Orientation entry. A copy coded again
//! upright carries its source's Exif, set to upright ([`upright_exif`]).

use reprisekit::controls::imageview::source_of;
use std::collections::HashSet;
use std::ops::Range;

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
pub(crate) const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

/// A segment ahead of a JPEG's first scan: its marker, the offset of its `FF`, and its body.
struct Segment {
    marker: u8,
    start: usize,
    body: Range<usize>,
}

/// `jpeg`'s segments up to its first scan, and the offset of that scan's (or the end's) marker.
fn segments(jpeg: &[u8]) -> Option<(Vec<Segment>, usize)> {
    let mut out = Vec::new();
    let scan = walk_segments(jpeg, |s| {
        out.push(s);
        false
    })?;
    Some((out, scan))
}

/// Gives `take` each of `jpeg`'s segments, up to the one it says true to or the first scan, and
/// returns the offset of that one's marker. None when `jpeg` ends or breaks off before either.
fn walk_segments(jpeg: &[u8], mut take: impl FnMut(Segment) -> bool) -> Option<usize> {
    if !is_jpeg(jpeg) {
        return None;
    }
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
            0xd9 | 0xda => return Some(start),
            _ => {}
        }
        let len = usize::from(u16::from_be_bytes([*jpeg.get(at)?, *jpeg.get(at + 1)?]));
        let end = at
            .checked_add(len)
            .filter(|&e| len >= 2 && e <= jpeg.len())?;
        if take(Segment {
            marker,
            start,
            body: at + 2..end,
        }) {
            return Some(start);
        }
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

    /// The bytes of the ASCII (2) value of `tag` in the IFD at `ifd`, stored in its entry when it
    /// is 4 bytes or fewer.
    fn ascii(&self, ifd: usize, count: usize, tag: u16) -> Option<&[u8]> {
        let at = self.find(ifd, count, tag)?;
        if self.u16_at(at + 2)? != 2 {
            return None;
        }
        let len = usize::try_from(self.u32_at(at + 4)?).ok()?;
        let from = match len {
            0..=4 => at + 8,
            _ => usize::try_from(self.u32_at(at + 8)?).ok()?,
        };
        self.bytes.get(from..from.checked_add(len)?)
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

    /// The offset and entry count of the IFD the entry tagged `tag` in the IFD at `ifd` points to.
    fn sub_ifd(&self, ifd: usize, count: usize, tag: u16) -> Option<(usize, usize)> {
        let at = self.find(ifd, count, tag)?;
        let ok = matches!(self.u16_at(at + 2), Some(4 | 13)) && self.u32_at(at + 4) == Some(1);
        let sub = usize::try_from(self.u32_at(at + 8).filter(|_| ok)?).ok()?;
        Some((sub, self.count_at(sub)?))
    }

    /// The IFDs a copy keeps: IFD0 and the Exif, GPS and interoperability IFDs, each once, as its
    /// offset and entry count.
    fn kept_ifds(&self) -> Vec<(usize, usize)> {
        let exif = self.sub_ifd(self.ifd, self.count, 0x8769);
        let subs = [
            exif,
            self.sub_ifd(self.ifd, self.count, 0x8825),
            exif.and_then(|(ifd, count)| self.sub_ifd(ifd, count, 0xa005)),
        ];
        let mut out = vec![(self.ifd, self.count)];
        for sub in subs.into_iter().flatten() {
            if !out.contains(&sub) {
                out.push(sub);
            }
        }
        out
    }

    /// Where the value of the entry at `at` lies when it is too long for the entry itself. Err
    /// when the entry's type is unknown.
    fn value_outside(&self, at: usize) -> Result<Option<Range<usize>>, ()> {
        let size: usize = match self.u16_at(at + 2) {
            // 129 is Exif 3.0's UTF-8 text.
            Some(1 | 2 | 6 | 7 | 129) => 1,
            Some(3 | 8) => 2,
            Some(4 | 9 | 11 | 13) => 4,
            Some(5 | 10 | 12) => 8,
            _ => return Err(()),
        };
        let long = |at| self.u32_at(at).map_or(0, |v| v as usize);
        let len = size.saturating_mul(long(at + 4));
        let from = long(at + 8);
        Ok((len > 4).then(|| from..from.saturating_add(len)))
    }

    /// The bytes the IFD at `ifd` of `count` entries and each value it holds outside itself take.
    fn spans(&self, ifd: usize, count: usize) -> impl Iterator<Item = Range<usize>> {
        let values = (0..count).filter_map(move |i| self.value_outside(ifd + 2 + 12 * i).ok()?);
        std::iter::once(ifd..ifd + 2 + 12 * count + 4).chain(values)
    }

    /// The SHORT or LONG values of the entry tagged `tag` in the IFD at `ifd` of `count` entries,
    /// up to the first past the end.
    fn numbers(&self, ifd: usize, count: usize, tag: u16) -> impl Iterator<Item = usize> {
        let at = self.find(ifd, count, tag);
        let short = at.is_some_and(|at| self.u16_at(at + 2) == Some(3));
        let from = at.map(|at| match self.value_outside(at) {
            Ok(Some(r)) => r.start,
            _ => at + 8,
        });
        let n = at.and_then(|at| self.u32_at(at + 4)).unwrap_or(0) as usize;
        (0..n).map_while(move |i| match short {
            true => self.u16_at(from?.checked_add(2 * i)?).map(usize::from),
            false => Some(self.u32_at(from?.checked_add(4 * i)?)? as usize),
        })
    }

    /// The bytes IFD1, any IFD linked after it, their values and their thumbnails take.
    fn thumbnails(&self) -> Vec<Range<usize>> {
        let mut out = vec![];
        let mut last = (self.ifd, self.count);
        for _ in 0..MOST_LINKED {
            let next = self.u32_at(last.0 + 2 + 12 * last.1).unwrap_or(0) as usize;
            let Some(count) = self.count_at(next).filter(|_| next != 0) else {
                break;
            };
            out.extend(self.spans(next, count));
            for [from, len] in PICTURE_DATA {
                let at = self.numbers(next, count, from);
                let ranges = at.zip(self.numbers(next, count, len)).take(MOST_PARTS);
                out.extend(ranges.map(|(at, len)| at..at.saturating_add(len)));
            }
            last = (next, count);
        }
        out
    }

    /// Writes `v` as a SHORT (3) or LONG at `at` in `out`, a copy of the TIFF; false when it does
    /// not fit a SHORT.
    fn put(&self, out: &mut [u8], at: usize, kind: u16, v: u32) -> bool {
        let b = match (kind, self.big) {
            (3, big) => match u16::try_from(v) {
                Ok(v) if big => v.to_be_bytes().to_vec(),
                Ok(v) => v.to_le_bytes().to_vec(),
                Err(_) => return false,
            },
            (_, true) => v.to_be_bytes().to_vec(),
            (_, false) => v.to_le_bytes().to_vec(),
        };
        out[at..at + b.len()].copy_from_slice(&b);
        true
    }

    /// Takes the entries whose tag `gone` picks out of the IFD at `ifd` of `count` entries in
    /// `out`, a copy of the TIFF: later entries and the next-IFD offset move up, and the bytes
    /// freed at the end are zeroed. Every offset into the TIFF stays valid.
    fn drop_entries(&self, out: &mut [u8], ifd: usize, count: usize, gone: impl Fn(u16) -> bool) {
        let mut n = count;
        for i in (0..count).rev() {
            let at = ifd + 2 + 12 * i;
            if self.u16_at(at).is_some_and(&gone) {
                let end = ifd + 2 + 12 * n + 4;
                out.copy_within(at + 12..end, at);
                out[end - 12..end].fill(0);
                n -= 1;
            }
        }
        let n = n as u16;
        let b = if self.big {
            n.to_be_bytes()
        } else {
            n.to_le_bytes()
        };
        out[ifd..ifd + 2].copy_from_slice(&b);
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

/// `ranges` in order, those that touch or overlap made one.
fn merged(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|r| r.start);
    let mut out: Vec<Range<usize>> = vec![];
    for r in ranges {
        match out.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

/// Zeroes the bytes of `out`, a TIFF whose IFD1 is unlinked, that no kept IFD reaches, and cuts
/// them off at the end; no offset moves. A MakerNote, SubIFDs, an entry of an unknown type and a
/// kept IFD that does not parse may use bytes anywhere, so beside one only `thumbnails` is zeroed.
/// With `private`, so may an entry that points to an IFD not kept, such as a camera maker's own;
/// without, what it points to goes.
fn clear_unreached(out: &mut Vec<u8>, thumbnails: Vec<Range<usize>>, private: bool) {
    let Some(t) = Tiff::of(out) else {
        return;
    };
    let ifds = t.kept_ifds();
    let mut kept: Vec<_> = std::iter::once(0..8).collect();
    let mut anywhere = false;
    for &(ifd, count) in &ifds {
        kept.extend(t.spans(ifd, count));
        anywhere |= (0..count).map(|i| ifd + 2 + 12 * i).any(|at| {
            let tag = t.u16_at(at).unwrap_or(0);
            let known = matches!(tag, 0x8769 | 0x8825 | 0xa005);
            let points = known || t.u16_at(at + 2) == Some(13);
            matches!(tag, 0x14a | 0x927c)
                || t.value_outside(at).is_err()
                || points
                    && match t.sub_ifd(ifd, count, tag) {
                        None => known || private,
                        Some(sub) => private && !ifds.contains(&sub),
                    }
        });
        for sub in t.numbers(ifd, count, 0x14a).take(MOST_LINKED) {
            kept.extend(t.count_at(sub).into_iter().flat_map(|n| t.spans(sub, n)));
        }
    }
    let kept = merged(kept);
    let gone = match anywhere {
        true => merged(thumbnails),
        false => std::iter::once(0..out.len()).collect(),
    };
    let len = out.len();
    for r in gone {
        let mut at = r.start;
        let end = r.end.min(len);
        for k in &kept[kept.partition_point(|k| k.end <= r.start)..] {
            if k.start >= end {
                break;
            }
            if at < k.start {
                out[at..k.start].fill(0);
            }
            at = k.end;
        }
        if at < end {
            out[at..end].fill(0);
        }
    }
    if !anywhere {
        out.truncate(kept.last().map_or(0, |k| k.end));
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

/// The facing Exif `tiff` states; None when its IFD0 does not parse or its Orientation is not a
/// single SHORT.
pub fn exif_facing(tiff: &[u8]) -> Option<Orient> {
    facing(&Tiff::of(tiff)?).ok()
}

/// When a picture was taken, as its camera's clock told it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Taken {
    pub year: i32,
    pub month: i32,
    pub day: i32,
    pub hour: i32,
    pub minute: i32,
    pub second: i32,
}

impl Taken {
    /// None for a date or time that no calendar or clock shows.
    pub fn real([year, month, day]: [i32; 3], [hour, minute, second]: [i32; 3]) -> Option<Taken> {
        let days = match month {
            2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        };
        let real = (1..=9999).contains(&year)
            && (1..=12).contains(&month)
            && (1..=days).contains(&day)
            && (0..24).contains(&hour)
            && (0..60).contains(&minute)
            && (0..=60).contains(&second);
        real.then_some(Taken {
            year,
            month,
            day,
            hour,
            minute,
            second,
        })
    }

    /// Seconds from the epoch to this time in UTC.
    pub(crate) fn as_utc(self) -> i64 {
        // Years from March, so a leap day ends one.
        let months = i64::from(self.month + 9) % 12;
        let year = i64::from(self.year) - i64::from(months >= 10);
        let day = (153 * months + 2) / 5 + i64::from(self.day) - 1;
        let days = 365 * year + year / 4 - year / 100 + year / 400 + day - 719_468;
        let time = 3600 * self.hour + 60 * self.minute + self.second;
        86_400 * days + i64::from(time)
    }

    /// The computer's clock.
    pub fn now() -> Option<Taken> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?;
        Taken::local(now.as_secs() as i64)
    }

    /// The time `secs` since the epoch in the computer's time zone; None for one before 1970.
    pub fn local(secs: i64) -> Option<Taken> {
        let tm = (secs >= 0).then(|| crate::locale::localtime(secs))?;
        let date = [tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday];
        Taken::real(date, [tm.tm_hour, tm.tm_min, tm.tm_sec])
    }
}

/// When Exif `tiff` says its picture was taken (DateTimeOriginal). None for a date that is
/// missing, blank or no calendar date.
pub fn exif_taken_at(tiff: &[u8]) -> Option<Taken> {
    let t = Tiff::of(tiff)?;
    let (ifd, count) = t.sub_ifd(t.ifd, t.count, 0x8769)?;
    let text = std::str::from_utf8(t.ascii(ifd, count, 0x9003)?.get(..19)?).ok()?;
    let (date, time) = text.split_once(' ')?;
    let three = |s: &str| -> Option<[i32; 3]> {
        let n: Vec<i32> = s
            .split(':')
            .map(|n| n.parse().ok())
            .collect::<Option<_>>()?;
        n.try_into().ok()
    };
    Taken::real(three(date)?, three(time)?)
}

/// [`exif_taken_at`] as a local time, in seconds since the epoch.
pub fn exif_taken(tiff: &[u8]) -> Option<i64> {
    let t = exif_taken_at(tiff)?;
    let secs = crate::locale::mktime(t.year, t.month, t.day, t.hour, t.minute, t.second);
    (secs != -1).then_some(secs)
}

/// The camera Exif `tiff` names: its Model, led by its Make unless the model starts with the same
/// word. None when it names neither; control characters are left out.
pub fn exif_camera(tiff: &[u8]) -> Option<String> {
    let t = Tiff::of(tiff)?;
    let text = |tag| {
        let value = t.ascii(t.ifd, t.count, tag)?;
        let value = value.split(|&b| b == 0).next()?;
        let shown = crate::names::shown_line(&String::from_utf8_lossy(value), CAMERA_MAX);
        Some(shown.trim().to_string()).filter(|s| !s.is_empty())
    };
    let word = |s: &str| {
        s.split_whitespace()
            .next()
            .unwrap_or_default()
            .to_lowercase()
    };
    Some(match (text(0x10f), text(0x110)) {
        (Some(make), Some(model)) if word(&make) != word(&model) => format!("{make} {model}"),
        (_, Some(model)) => model,
        (make, None) => make?,
    })
}

/// The most of a camera's make or model kept, in characters.
const CAMERA_MAX: usize = 60;

/// The TIFF of `jpeg`'s first Exif segment, though `jpeg` may be cut short anywhere after it.
pub fn jpeg_exif(jpeg: &[u8]) -> Option<&[u8]> {
    let mut tiff = None;
    walk_segments(jpeg, |s| {
        if s.marker == 0xe1 {
            tiff = jpeg[s.body].strip_prefix(EXIF);
        }
        tiff.is_some()
    })?;
    tiff
}

/// The marker and body of each segment of `jpeg` ahead of its first scan.
pub(crate) fn segment_bodies(jpeg: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    let mut out = Vec::new();
    walk_segments(jpeg, |s| {
        out.push((s.marker, &jpeg[s.body]));
        false
    });
    out.into_iter()
}

/// Whether a segment of `jpeg` ahead of its first scan holds a part of an ICC profile.
pub(crate) fn states_profile(jpeg: &[u8]) -> bool {
    let mut stated = false;
    walk_segments(jpeg, |s| {
        stated |= s.marker == 0xe2 && jpeg[s.body].starts_with(b"ICC_PROFILE\0");
        stated
    });
    stated
}

/// IFD0 tags that state the coded picture's size.
const IFD0_SIZE: [u16; 2] = [0x100, 0x101];
/// Exif IFD tags that state the coded picture's size.
const EXIF_SIZE: [u16; 2] = [0xa002, 0xa003];
/// Exif IFD tags placed on the source's pixel grid: SubjectArea, SubjectLocation and the focal
/// plane resolution with its unit. A turn or resize moves the grid, so a copy drops them.
const ON_GRID: [u16; 5] = [0x9214, 0xa214, 0xa20e, 0xa20f, 0xa210];
/// Tags that place a picture's data, each with the one that gives its length: a JPEG thumbnail,
/// strips and tiles.
const PICTURE_DATA: [[u16; 2]; 3] = [[0x201, 0x202], [0x111, 0x117], [0x144, 0x145]];
/// Tags whose value can hold a preview: JpgFromRaw, SubIFDs, XMP, IPTC, Photoshop's resources and
/// layers, the MakerNote and DNG's private data.
pub(crate) const PICTURE_TAGS: [u16; 8] =
    [0x2e, 0x14a, 0x2bc, 0x83bb, 0x8649, 0x935c, 0x927c, 0xc634];
/// The most IFDs followed from IFD0 on, where a photo links one, and the most SubIFDs read.
const MOST_LINKED: usize = 16;
/// The most strips or tiles of a thumbnail read, where a photo's has a few.
const MOST_PARTS: usize = 1 << 16;

/// Exif `tiff` for a copy of its picture coded again upright at `size`: IFD0's Orientation set to
/// upright (dropped when it is not a single SHORT), each pixel size set to `size` (a SHORT that
/// cannot hold it made a LONG, one that is neither dropped), [`ON_GRID`] tags dropped, and IFD1,
/// whose thumbnail shows the picture as it was, unlinked and its bytes gone ([`clear_unreached`]).
/// None when IFD0 does not parse.
pub fn upright_exif(tiff: &[u8], (w, h): (u32, u32)) -> Option<Vec<u8>> {
    let t = Tiff::of(tiff)?;
    let mut out = tiff.to_vec();
    let exif = (t.sub_ifd(t.ifd, t.count, 0x8769)).filter(|&(ifd, _)| ifd != t.ifd);
    let mut drops = vec![];
    match t.orientation() {
        Ok(Some(at)) => _ = t.put(&mut out, at, 3, 1),
        Ok(None) => {}
        Err(()) => drops.push((t.ifd, 0x112)),
    }
    let sizes = [(t.ifd, t.count, IFD0_SIZE)];
    for (ifd, count, tags) in sizes
        .into_iter()
        .chain(exif.map(|(o, n)| (o, n, EXIF_SIZE)))
    {
        for (tag, v) in tags.into_iter().zip([w, h]) {
            let Some(at) = t.find(ifd, count, tag) else {
                continue;
            };
            match t.single(at) {
                Some((kind, value)) if t.put(&mut out, value, kind, v) => {}
                Some(_) => {
                    t.put(&mut out, at + 2, 3, 4);
                    t.put(&mut out, at + 8, 4, v);
                }
                None => drops.push((ifd, tag)),
            }
        }
    }
    if let Some((ifd, _)) = exif {
        drops.extend(ON_GRID.map(|tag| (ifd, tag)));
    }
    let thumbnails = t.thumbnails();
    t.put(&mut out, t.entry(t.count), 4, 0);
    for (ifd, count) in [(t.ifd, t.count)].into_iter().chain(exif) {
        t.drop_entries(&mut out, ifd, count, |tag| drops.contains(&(ifd, tag)));
    }
    clear_unreached(&mut out, thumbnails, true);
    Some(out)
}

/// Exif `tiff` without the tags that can hold a picture of their own ([`PICTURE_TAGS`], or a value
/// a JPEG lies in) and without IFD1, their bytes gone too: for a picture that is edited, so nothing
/// cropped or painted out stays in its Exif. An entry of an unknown type or pointing to an IFD that
/// does not parse goes as well, as no one can tell what it holds. None when IFD0 does not parse.
pub fn without_pictures(tiff: &[u8]) -> Option<Vec<u8>> {
    let t = Tiff::of(tiff)?;
    let mut out = tiff.to_vec();
    t.put(&mut out, t.entry(t.count), 4, 0);
    let jpegs: Vec<usize> = (tiff.windows(3).enumerate())
        .filter_map(|(i, w)| (w == b"\xff\xd8\xff").then_some(i))
        .collect();
    for (ifd, count) in t.kept_ifds() {
        let gone: HashSet<u16> = (0..count)
            .map(|i| ifd + 2 + 12 * i)
            .filter_map(|at| {
                let tag = t.u16_at(at)?;
                let pointer = matches!(tag, 0x8769 | 0x8825 | 0xa005);
                let holds = match t.value_outside(at) {
                    Err(()) => true,
                    Ok(None) => false,
                    Ok(Some(r)) => {
                        let next = jpegs.partition_point(|&at| at < r.start);
                        r.end > tiff.len() || jpegs.get(next).is_some_and(|&at| at < r.end)
                    }
                };
                let gone = PICTURE_TAGS.contains(&tag)
                    || PICTURE_DATA.as_flattened().contains(&tag)
                    || (pointer && t.sub_ifd(ifd, count, tag).is_none())
                    || holds;
                gone.then_some(tag)
            })
            .collect();
        t.drop_entries(&mut out, ifd, count, |tag| gone.contains(&tag));
    }
    clear_unreached(&mut out, vec![], false);
    Some(out)
}

/// An APP1 Exif segment holding `tiff`; None when it passes a segment's 64 KiB.
pub fn exif_app1(tiff: &[u8]) -> Option<Vec<u8>> {
    segment(0xe1, EXIF, tiff)
}

/// A segment `marker` of `body`, told from others of its marker by `id`; None when it passes a
/// segment's 64 KiB.
pub(crate) fn segment(marker: u8, id: &[u8], body: &[u8]) -> Option<Vec<u8>> {
    let len = u16::try_from(2 + id.len() + body.len()).ok()?;
    Some([&[0xff, marker][..], &len.to_be_bytes(), id, body].concat())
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
    exif_app1(&tiff).expect("a short TIFF")
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageEncoder;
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
        use image::ImageDecoder;
        let read = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format();
        let mut d = read.unwrap().into_decoder().unwrap();
        let facing = d.orientation().unwrap();
        let mut img = image::DynamicImage::from_decoder(d).unwrap();
        img.apply_orientation(facing);
        let px = (img.to_rgb8().pixels())
            .map(|&image::Rgb([r, g, b])| u32::from_be_bytes([0xff, r, g, b]))
            .collect();
        Canvas::from_pixels(img.width(), img.height(), px)
    }

    /// The span of the segment starting at `at` (its marker), to its end.
    fn segment_at(bytes: &[u8], at: usize) -> Range<usize> {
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

    /// A photo's TIFF: IFD0 holds a width of 5 (a SHORT), a height of 3 (a LONG), the
    /// Orientation entry `orientation` (its type and value) and a pointer to an Exif IFD, and
    /// links an IFD1 with a 16-byte thumbnail. The Exif IFD holds a date taken, a subject area,
    /// the same pixel size and a focal plane resolution. The date lies after the thumbnail when
    /// `date_last`, else before IFD1 at 136.
    fn photo_tiff(big: bool, (kind, v): (u16, u32), date_last: bool) -> Vec<u8> {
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
        let inline = |a: u16, b: u16| {
            let ([w, x], [y, z]) = (short(a), short(b));
            [w, x, y, z]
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
        let (ifd1, date) = if date_last { (136, 194) } else { (156, 136) };
        let orientation = match kind {
            3 => inline(v as u16, 0),
            _ => long(v),
        };
        let ifd0 = [
            (0x100, 3, 1, inline(5, 0)),
            (0x101, 4, 1, long(3)),
            (0x112, kind, 1, orientation),
            (0x8769, 4, 1, long(62)),
        ];
        ifd(&mut t, &ifd0, ifd1);
        let exif = [
            (0x9003, 2, 20, long(date)),
            (0x9214, 3, 2, inline(2, 1)),
            (0xa002, 3, 1, inline(5, 0)),
            (0xa003, 4, 1, long(3)),
            (0xa20e, 5, 1, long(128)),
        ];
        ifd(&mut t, &exif, 0);
        t.extend_from_slice(&[long(4000), long(1)].concat());
        let taken = b"2024:07:15 20:05:00\0";
        if !date_last {
            t.extend_from_slice(taken);
        }
        let thumbnail = [(0x103, 3, 1, inline(6, 0)), (0x201, 4, 1, long(ifd1 + 42))];
        ifd(
            &mut t,
            &[thumbnail[0], thumbnail[1], (0x202, 4, 1, long(16))],
            0,
        );
        t.extend_from_slice(&[0xab; 16]);
        if date_last {
            t.extend_from_slice(taken);
        }
        t
    }

    /// The IFD at `ifd`'s entries: each tag and its first value read as a SHORT or a LONG.
    fn entries(t: &Tiff, ifd: usize) -> Vec<(u16, u32)> {
        let count = t.count_at(ifd).unwrap();
        (0..count)
            .map(|i| ifd + 2 + 12 * i)
            .map(|at| {
                let v = match t.u16_at(at + 2) {
                    Some(3) => t.u16_at(at + 8).map(u32::from),
                    _ => t.u32_at(at + 8),
                };
                (t.u16_at(at).unwrap(), v.unwrap())
            })
            .collect()
    }

    #[test]
    fn a_copy_s_exif_is_upright_at_its_new_size_with_its_date_and_no_thumbnail() {
        for big in [false, true] {
            let before = photo_tiff(big, (3, 8), false);
            assert_eq!(before.len(), 214);
            let tiff = upright_exif(&before, (40, 30)).expect("a TIFF");
            assert_eq!(tiff.len(), 156, "{big}: cut where IFD1 began");
            let t = Tiff::of(&tiff).unwrap();
            assert_eq!(
                entries(&t, 8),
                [(0x100, 40), (0x101, 30), (0x112, 1), (0x8769, 62)],
                "{big}: upright at the new size"
            );
            assert_eq!(t.u32_at(t.entry(t.count)), Some(0), "{big}: IFD1 unlinked");
            assert_eq!(
                entries(&t, 62),
                [(0x9003, 136), (0xa002, 40), (0xa003, 30)],
                "{big}: the date and new size kept, the grid's tags gone"
            );
            assert_eq!(&tiff[136..156], b"2024:07:15 20:05:00\0", "{big}");
            let copy = with_segment(&jpeg(None), &exif_app1(&tiff).unwrap()).expect("a JPEG");
            assert_eq!(jpeg_exif(&copy), Some(&tiff[..]), "{big}");
            let got = decoded(&copy);
            assert_eq!(
                (got.width, got.height),
                (5, 3),
                "{big}: the decoder keeps it as coded"
            );
        }
        assert_eq!(jpeg_exif(&jpeg(None)), None);
    }

    #[test]
    fn the_exif_reads_from_a_head_that_ends_in_a_later_segment() {
        let tiff = photo_tiff(true, (3, 8), false);
        let photo = with_segment(&jpeg(None), &exif_app1(&tiff).unwrap()).unwrap();
        let after = app1_at(&photo) + segment_at(&photo, app1_at(&photo)).len();
        let long = with_app1(&photo, after, &[0; 60_000]);
        let head = &long[..after + 30_000];
        assert!(segments(head).is_none(), "cut before the scan");
        assert_eq!(jpeg_exif(head), Some(&tiff[..]));
        assert_eq!(jpeg_exif(&photo[..after - 1]), None, "cut in the Exif");
    }

    #[test]
    fn a_photo_gives_its_date_taken_as_local_time_and_a_blank_or_impossible_one_none() {
        for big in [false, true] {
            let mut tiff = photo_tiff(big, (3, 1), false);
            let taken = crate::locale::mktime(2024, 7, 15, 20, 5, 0);
            assert_eq!(exif_taken(&tiff), Some(taken), "{big}");
            for date in [
                "    :  :     :  :  ",
                "0000:00:00 00:00:00",
                "2024:13:15 20:05:00",
            ] {
                tiff[136..155].copy_from_slice(date.as_bytes());
                assert_eq!(exif_taken(&tiff), None, "{date:?}");
            }
            assert_eq!(exif_taken(&tiff[..150]), None, "cut short");
        }
        assert_eq!(exif_taken(&tiff(true, Some(1))), None);
    }

    #[test]
    fn a_picture_s_date_taken_reads_from_a_jpeg_png_and_jpeg_xl() {
        use crate::stillfile::{Jxl, Pixels, PngLevel, Still, encode};
        let tiff = photo_tiff(false, (3, 1), false);
        let coded = |how: &Still| encode(Pixels::Rgb(&[0; 12]), 2, 2, how).unwrap();
        let (jpg, png) = (Still::Jpg(90), Still::Png(PngLevel::Fast));
        let jxl = Still::Jxl(Jxl {
            lossless: false,
            quality: 90,
            effort: 7,
        });
        let codestream = vec![0xff, 0x0a, 0x08, 0x10, 0xb0, 0x12];
        for (bytes, how) in [(coded(&jpg), jpg), (coded(&png), png), (codestream, jxl)] {
            let file = tempfile::NamedTempFile::new().unwrap();
            let bytes = crate::exif::with_exif(&bytes, &how, &tiff).unwrap();
            std::fs::write(&file, bytes).unwrap();
            let taken = crate::media::picture(file.path()).and_then(|m| m.taken);
            assert!(taken.is_some() && taken == exif_taken(&tiff), "{how:?}");
        }
    }

    #[test]
    fn the_camera_is_its_model_led_by_a_make_the_model_does_not_repeat() {
        let named = |make: &[u8], model: &[u8]| {
            let mut t = b"MM\0*\0\0\0\x08\0\x02".to_vec();
            let mut data = t.len() + 24 + 4;
            for (tag, value) in [(0x10fu16, make), (0x110, model)] {
                t.extend(tag.to_be_bytes());
                t.extend(2u16.to_be_bytes());
                t.extend((value.len() as u32).to_be_bytes());
                match value.len() {
                    0..=4 => t.extend(value.iter().chain(&[0; 4]).take(4)),
                    len => {
                        t.extend((data as u32).to_be_bytes());
                        data += len;
                    }
                }
            }
            t.extend([0; 4]);
            for value in [make, model].iter().filter(|v| v.len() > 4) {
                t.extend(*value);
            }
            t
        };
        for (make, model, camera) in [
            (
                &b"Canon\0"[..],
                &b"Canon EOS 5D\0"[..],
                Some("Canon EOS 5D"),
            ),
            (b"NIKON CORPORATION\0", b"Nikon D70\0", Some("Nikon D70")),
            (b"SONY\0", b"ILCE-7M3 \0junk", Some("SONY ILCE-7M3")),
            (b"HP\0", b"C5\0", Some("HP C5")),
            (b"\0", b"X100\0", Some("X100")),
            (b"FUJIFILM\0", b"   \0", Some("FUJIFILM")),
            (b"\0", b"\0", None),
        ] {
            assert_eq!(exif_camera(&named(make, model)).as_deref(), camera);
        }
        let mut cut = named(b"Canon\0", b"Canon EOS 5D\0");
        cut.truncate(cut.len() - 4);
        assert_eq!(
            exif_camera(&cut).as_deref(),
            Some("Canon"),
            "the model is cut short"
        );
        let long = exif_camera(&named(b"\0", &[b'a'; 4000])).expect("a model");
        assert!(long.chars().count() <= CAMERA_MAX, "{}", long.len());
    }

    #[test]
    fn a_thumbnail_with_data_after_it_or_beside_a_maker_note_or_sub_ifds_is_zeroed_in_its_place() {
        let with_tag = |at: usize, tag: u16| {
            let mut t = photo_tiff(false, (3, 6), false);
            t[at..at + 2].copy_from_slice(&tag.to_le_bytes());
            t
        };
        let strips = |mut t: Vec<u8>| {
            for (at, tag) in [(158 + 12, 0x111u16), (158 + 24, 0x117)] {
                t[at..at + 2].copy_from_slice(&tag.to_le_bytes());
            }
            t
        };
        let note = with_tag(62 + 2 + 12, 0x927c);
        for (before, ifd1, what) in [
            (photo_tiff(false, (3, 6), true), 136, "a date after it"),
            (note.clone(), 156, "a MakerNote"),
            (strips(note), 156, "a MakerNote and a thumbnail in strips"),
            (with_tag(8 + 2, 0x14a), 156, "SubIFDs"),
        ] {
            let tiff = upright_exif(&before, (5, 3)).unwrap();
            assert_eq!(tiff.len(), before.len(), "{what}: nothing moves");
            let t = Tiff::of(&tiff).unwrap();
            assert_eq!(t.u32_at(t.entry(t.count)), Some(0), "{what}: unlinked");
            let gone = &tiff[ifd1..ifd1 + 42 + 16];
            assert!(gone.iter().all(|&b| b == 0), "{what}: {gone:?}");
            assert_eq!(exif_taken(&tiff), exif_taken(&before), "{what}");
            assert!(exif_taken(&tiff).is_some(), "{what}");
        }
    }

    #[test]
    fn an_ifd_behind_a_pointer_not_followed_stays_in_a_copy_and_goes_from_an_edited_one() {
        let mut before = b"MM\0*\0\0\0\x08".to_vec();
        let entry = |tag: u16, to: u32| {
            let [tag, kind] = [tag, 13].map(u16::to_be_bytes);
            [&tag[..], &kind, &1u32.to_be_bytes(), &to.to_be_bytes()].concat()
        };
        // IFD0 at 8 points to a maker's IFD at 38 and the Exif IFD at 58, which points to a GPS IFD
        // at 76.
        for part in [
            &2u16.to_be_bytes()[..],
            &entry(0x8769, 58),
            &entry(0xfe01, 38),
            &[0; 4],
            &1u16.to_be_bytes(),
            b"\xfe\x02\0\x04\0\0\0\x01\xab\xab\xab\xab",
            &[0; 4 + 2],
            &1u16.to_be_bytes(),
            &entry(0x8825, 76),
            &[0; 4],
            &1u16.to_be_bytes(),
            b"\0\x01\0\x04\0\0\0\x01\xcd\xcd\xcd\xcd",
            &[0; 4],
        ] {
            before.extend_from_slice(part);
        }
        let holds = |t: &[u8], b: u8| t.windows(4).any(|w| w == [b; 4]);
        for tag in [0xfe01u16, 0x8825] {
            let mut one = before.clone();
            let other = if tag == 0xfe01 { 60 } else { 22 };
            // The other pointer becomes a plain number.
            one[other..other + 4].copy_from_slice(b"\xfe\x03\0\x04");
            let byte = if tag == 0xfe01 { 0xab } else { 0xcd };
            let copy = upright_exif(&one, (5, 3)).unwrap();
            assert!(holds(&copy, byte), "{tag:#x} stays");
            let edited = without_pictures(&one).unwrap();
            assert!(!holds(&edited, byte), "{tag:#x} goes");
        }
    }

    #[test]
    fn a_thumbnail_that_overlaps_a_kept_value_leaves_that_value_whole() {
        let mut before = photo_tiff(false, (3, 6), true);
        before[136 + 2 + 24 + 8..][..4].copy_from_slice(&26u32.to_le_bytes());
        let tiff = upright_exif(&before, (5, 3)).unwrap();
        assert!(tiff[136..194].iter().all(|&b| b == 0));
        assert_eq!(&tiff[194..], &before[194..]);
        before[62 + 2 + 12..][..2].copy_from_slice(&0x927cu16.to_le_bytes());
        let tiff = upright_exif(&before, (5, 3)).unwrap();
        assert!(tiff[136..194].iter().all(|&b| b == 0), "beside a MakerNote");
        assert_eq!(&tiff[194..], &before[194..], "beside a MakerNote");
    }

    #[test]
    fn exif_without_pictures_keeps_its_date_camera_and_lens_and_no_byte_of_a_tag_that_can_hold_one()
    {
        let ifd = |out: &mut Vec<u8>, entries: &[(u16, u16, &[u8])]| {
            let mut data = out.len() + 2 + 12 * entries.len() + 4;
            out.extend((entries.len() as u16).to_be_bytes());
            for (tag, kind, value) in entries {
                out.extend([tag.to_be_bytes(), kind.to_be_bytes()].concat());
                out.extend((value.len() as u32).to_be_bytes());
                out.extend((data as u32).to_be_bytes());
                data += value.len();
            }
            out.extend([0; 4]);
            entries.iter().for_each(|(_, _, value)| out.extend(*value));
        };
        let mut before = b"MM\0*\0\0\0\x08".to_vec();
        ifd(
            &mut before,
            &[
                (0x10f, 2, b"Camera\0"),
                (0x2bc, 1, &[0xab; 40]),
                (0x8649, 7, &[0xab; 40]),
                (0x8769, 13, b"\0\0\0\0"),
                (0xfe00, 7, b"\xab\xab\xab\xff\xd8\xff\xab"),
            ],
        );
        let exif = before.len() as u32;
        let at = 8 + 2 + 3 * 12 + 4;
        before[at..at + 8].copy_from_slice(&[1u32.to_be_bytes(), exif.to_be_bytes()].concat());
        ifd(
            &mut before,
            &[
                (0x9003, 2, b"2024:07:15 20:05:00\0"),
                (0x927c, 7, &[0xab; 60]),
                (0x9999, 99, &[0xab; 60]),
                (0xa434, 129, b"35mm F2\0"),
            ],
        );
        let kept = without_pictures(&before).unwrap();
        assert_eq!(kept.len(), before.len(), "the lens is the last value");
        let t = Tiff::of(&kept).unwrap();
        let tags = |ifd| -> Vec<u16> { entries(&t, ifd).iter().map(|e| e.0).collect() };
        assert_eq!(tags(8), [0x10f, 0x8769]);
        assert_eq!(tags(exif as usize), [0x9003, 0xa434]);
        assert_eq!(exif_taken(&kept), exif_taken(&before));
        assert!(exif_taken(&kept).is_some());
        for text in [&b"Camera\0"[..], b"35mm F2\0"] {
            assert!(kept.windows(text.len()).any(|w| w == text), "{text:?}");
        }
        assert!(!kept.iter().any(|b| [0xab, 0xff].contains(b)));
    }

    #[test]
    fn an_orientation_that_is_not_one_short_is_dropped_and_a_size_past_a_short_made_a_long() {
        for big in [false, true] {
            let tiff = upright_exif(&photo_tiff(big, (4, 6), false), (70_000, 30)).unwrap();
            let t = Tiff::of(&tiff).unwrap();
            assert_eq!(t.orientation(), Ok(None), "{big}: no Orientation");
            assert_eq!(
                entries(&t, 8),
                [(0x100, 70_000), (0x101, 30), (0x8769, 62)],
                "{big}"
            );
            assert_eq!(
                entries(&t, 62),
                [(0x9003, 136), (0xa002, 70_000), (0xa003, 30)],
                "{big}"
            );
            for at in [8 + 2, 62 + 2 + 12] {
                assert_eq!(t.u16_at(at + 2), Some(4), "{big}: a LONG at {at}");
            }
            assert_eq!(t.u32_at(8 + 2 + 36), Some(0), "{big}: IFD1 unlinked");
            assert!(tiff[8 + 2 + 40..62].iter().all(|&b| b == 0), "{big}: freed");
        }
    }
}
