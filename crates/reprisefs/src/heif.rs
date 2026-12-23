//! The boxes of a JPEG XL container and of a HEIF (a HEIC or AVIF photo), read where they lie in
//! the file, and the Exif and XMP a HEIF keeps as items of its `meta` box.

use crate::icc::{Source, bytes_at};
use crate::imagesize::boxes;
use std::collections::HashMap;
use std::ops::Range;

/// The most bytes of a `meta` box read: it lists the items and holds no pixels.
const META_MAX: u64 = 1 << 20;
/// The most boxes gone through at the top of a file. A JPEG XL has one for each part of its
/// codestream.
const BOXES_MAX: usize = 4096;

/// The kind and body of each box at the top of `file`, up to one that runs past its end.
pub(crate) fn top_boxes(
    file: &(impl Source + ?Sized),
) -> impl Iterator<Item = ([u8; 4], Range<u64>)> {
    boxes_in(file, 0..file.size())
}

/// The kind and body of each box in `within` of `file`, up to one that runs past its end.
pub(crate) fn boxes_in(
    file: &(impl Source + ?Sized),
    within: Range<u64>,
) -> impl Iterator<Item = ([u8; 4], Range<u64>)> {
    let mut at = within.start;
    std::iter::from_fn(move || {
        let head: [u8; 8] = bytes_at(file, at, 8)?.try_into().ok()?;
        let (size, kind) = head.split_at(4);
        let (start, len) = match u32::from_be_bytes(size.try_into().ok()?) {
            0 => (8, within.end.checked_sub(at)?),
            1 => {
                let long = bytes_at(file, at.checked_add(8)?, 8)?;
                (16, u64::from_be_bytes(long.try_into().ok()?))
            }
            n => (8, u64::from(n)),
        };
        let end = at.checked_add(len).filter(|&e| e <= within.end)?;
        let body = at.checked_add(start)?..end;
        if body.start > end {
            return None;
        }
        at = end;
        Some((kind.try_into().ok()?, body))
    })
    .take(BOXES_MAX)
}

/// An item of a HEIF that says something about its picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Item {
    Exif,
    Xmp,
}

/// What the `item` of HEIF `file`'s main picture holds, up to `most` bytes; Err for one that is
/// longer, or that lies where this does not look, and for a `meta` box of more than [`META_MAX`]
/// bytes, which may list one.
pub(crate) fn item(
    file: &(impl Source + ?Sized),
    item: Item,
    most: usize,
) -> Option<Result<Vec<u8>, ()>> {
    let at = top_boxes(file).find(|b| b.0 == *b"meta")?.1;
    let len = Some(at.end - at.start).filter(|&n| n <= META_MAX);
    let Some(meta) = len.and_then(|n| bytes_at(file, at.start, n as usize)) else {
        return Some(Err(()));
    };
    let part = |kind: &[u8; 4]| {
        (boxes(meta.get(4..)?).find(|b| b.0 == *kind)).map(|(_, body)| Bytes(body))
    };
    let iinf = part(b"iinf")?;
    let about = match part(b"iref") {
        None => HashMap::new(),
        Some(iref) => match (part(b"pitm").and_then(main_item)).and_then(|m| described(iref, m)) {
            Some(about) => about,
            // Which picture an item describes cannot be told: a wrong one's date would do harm.
            None => return item_id(iinf, item, &HashMap::new()).map(|_| Err(())),
        },
    };
    let id = item_id(iinf, item, &about)?;
    let idat = part(b"idat").map(|b| b.0);
    let found = part(b"iloc").and_then(|iloc| {
        let place = place(iloc, id)?;
        let mut out = Vec::new();
        for (at, len) in place.extents {
            let len = usize::try_from(len)
                .ok()
                .filter(|&n| n > 0 && n <= most - out.len())?;
            out.extend(match place.in_meta {
                true => bytes_at(idat?, at, len)?,
                false => bytes_at(file, at, len)?,
            });
        }
        Some(out).filter(|o| !o.is_empty())
    });
    Some(found.ok_or(()))
}

/// Big-endian fields taken off the front.
#[derive(Clone, Copy)]
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    /// A number of `n` bytes, at most 8; 0 for none.
    fn number(&mut self, n: usize) -> Option<u64> {
        (n <= 8).then_some(())?;
        Some((self.take(n)?.iter()).fold(0, |v, &b| v << 8 | u64::from(b)))
    }

    /// The bytes up to a NUL, which goes too.
    fn string(&mut self) -> Option<&'a [u8]> {
        let end = self.0.iter().position(|&b| b == 0)?;
        self.take(end + 1).map(|s| &s[..end])
    }
}

/// The id a `pitm` box gives the main picture.
fn main_item(mut pitm: Bytes) -> Option<u64> {
    let version = pitm.number(1)?;
    pitm.take(3)?;
    pitm.number(if version == 0 { 2 } else { 4 })
}

/// The items an `iref` box says describe a picture, each with whether that is `main`.
fn described(mut iref: Bytes, main: u64) -> Option<HashMap<u64, bool>> {
    let id = if iref.number(1)? == 0 { 2 } else { 4 };
    iref.take(3)?;
    let mut out = HashMap::new();
    for (_, body) in boxes(iref.0).filter(|b| b.0 == *b"cdsc") {
        let mut body = Bytes(body);
        let from = body.number(id)?;
        for _ in 0..body.number(2)? {
            *out.entry(from).or_default() |= body.number(id)? == main;
        }
    }
    Some(out)
}

/// The id of the first `item` an `iinf` box lists that is `about` the main picture ([`described`]),
/// else of the first about none: a gain map and a depth picture have words of their own.
fn item_id(mut iinf: Bytes, item: Item, about: &HashMap<u64, bool>) -> Option<u64> {
    let version = iinf.number(1)?;
    iinf.take(3)?;
    iinf.number(if version == 0 { 2 } else { 4 })?;
    let mut free = None;
    let main = item_ids(iinf, item).find(|id| match about.get(id) {
        Some(main) => *main,
        None => {
            free = free.or(Some(*id));
            false
        }
    });
    main.or(free)
}

/// The id of each `item` in the entries of an `iinf` box.
fn item_ids(entries: Bytes, item: Item) -> impl Iterator<Item = u64> {
    boxes(entries.0)
        .filter(|b| b.0 == *b"infe")
        .filter_map(move |(_, body)| {
            let mut entry = Bytes(body);
            let version = entry.number(1).filter(|v| matches!(v, 2 | 3))?;
            entry.take(3)?;
            let id = entry.number(if version == 2 { 2 } else { 4 })?;
            entry.take(2)?;
            let is = match entry.take(4)? {
                b"Exif" => item == Item::Exif,
                b"mime" => {
                    entry.string()?;
                    item == Item::Xmp && entry.string()? == b"application/rdf+xml"
                }
                _ => false,
            };
            is.then_some(id)
        })
}

/// Where an item's bytes lie.
struct Place {
    /// In the `meta` box's `idat`, else in the file.
    in_meta: bool,
    /// The offset and length of each part.
    extents: Vec<(u64, u64)>,
}

/// The place an `iloc` box gives item `id`; None for one in another file or built from other items.
fn place(mut iloc: Bytes, id: u64) -> Option<Place> {
    let version = iloc.number(1).filter(|&v| v <= 2)?;
    iloc.take(3)?;
    let sizes = iloc.number(2)?;
    let size = |shift: u32| (sizes >> shift & 15) as usize;
    let (offset, length, base) = (size(12), size(8), size(4));
    let index = if version == 0 { 0 } else { size(0) };
    let wide = if version == 2 { 4 } else { 2 };
    for _ in 0..iloc.number(wide)? {
        let this = iloc.number(wide)?;
        let method = if version == 0 {
            0
        } else {
            iloc.number(2)? & 15
        };
        let other_file = iloc.number(2)?;
        let base = iloc.number(base)?;
        let count = iloc.number(2)? as usize;
        // Skipped as a whole: entries of no size would cost their count and no bytes.
        let mut extents = Bytes(iloc.take(count * (index + offset + length))?);
        if this != id {
            continue;
        }
        if method > 1 || other_file != 0 || length == 0 {
            return None;
        }
        let extents = (0..count).map(|_| {
            extents.number(index)?;
            let at = base.checked_add(extents.number(offset)?)?;
            Some((at, extents.number(length)?))
        });
        return Some(Place {
            in_meta: method == 1,
            extents: extents.collect::<Option<_>>()?,
        });
    }
    None
}

#[cfg(test)]
pub(crate) mod tests;
