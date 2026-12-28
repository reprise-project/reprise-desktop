//! What a TIFF picture says about itself. Its tags lie among those of its pixels, so a copy carries
//! them in a small TIFF of its own, the form Exif has in other files.

use crate::icc::{Source, bytes_at};
use crate::imagesize::{tiff_order, u16_in, u32_in};
use crate::orient::PICTURE_TAGS;
use std::collections::HashSet;

/// ImageDescription, Make, Model, Software, DateTime, Artist, Rating, RatingPercent, Copyright,
/// XPTitle, XPComment, XPAuthor, XPKeywords, XPSubject.
const TOLD: [u16; 14] = [
    0x10e, 0x10f, 0x110, 0x131, 0x132, 0x13b, 0x4746, 0x4749, 0x8298, 0x9c9b, 0x9c9c, 0x9c9d,
    0x9c9e, 0x9c9f,
];
const EXIF_IFD: u16 = 0x8769;
const GPS_IFD: u16 = 0x8825;
const INTEROPERABILITY_IFD: u16 = 0xa005;
/// The most bytes of one value carried.
const VALUE_MAX: usize = 64 << 10;
/// The most bytes of all values of an IFD carried.
const VALUES_MAX: usize = 1 << 20;
const NEW_SUBFILE_TYPE: u16 = 0xfe;
/// The most IFDs [`pages`] reads, as each can state 786 KB of entries that all of them share.
const PAGES_MAX: usize = 9999;

/// The value is in the file's byte order.
struct Entry {
    tag: u16,
    kind: u16,
    count: u32,
    value: Vec<u8>,
}

/// The [`TOLD`] tags and the Exif and GPS IFDs as a TIFF of their own, without what [`skips`]
/// names. None when there are none; Err when they take more than `most` bytes.
pub(crate) fn exif(file: &(impl Source + ?Sized), most: usize) -> Option<Result<Vec<u8>, ()>> {
    let tiff = gather(file)?.0?;
    Some(Some(tiff).filter(|t| t.len() <= most).ok_or(()))
}

/// Whether [`exif`] leaves out a value that is too long or cannot be read.
pub(crate) fn skips(file: &(impl Source + ?Sized)) -> bool {
    gather(file).is_some_and(|(_, skipped)| skipped)
}

/// What [`exif`] and [`skips`] say.
fn gather(file: &(impl Source + ?Sized)) -> Option<(Option<Vec<u8>>, bool)> {
    let (big, ifd0) = start(file)?;
    let ifd0 = table(file, big, ifd0)?;
    let (mut top, mut skipped) = entries(file, big, &ifd0, |tag| TOLD.contains(&tag));
    let mut out = match big {
        true => b"MM\0*\0\0\0\0".to_vec(),
        false => b"II*\0\0\0\0\0".to_vec(),
    };
    for pointer in [EXIF_IFD, GPS_IFD] {
        let Some(e) = entry(&ifd0, big, pointer) else {
            continue;
        };
        let one = matches!(u16_in(e, 2, big), Some(4 | 13)) && u32_in(e, 4, big) == Some(1);
        let at = u32_in(e, 8, big).filter(|_| one);
        let Some(sub) = at.and_then(|at| table(file, big, at)) else {
            skipped = true;
            continue;
        };
        let kept = |tag| !PICTURE_TAGS.contains(&tag) && tag != INTEROPERABILITY_IFD;
        let (sub, short) = entries(file, big, &sub, kept);
        skipped |= short;
        if !sub.is_empty() {
            let at = put_ifd(&mut out, big, &sub);
            top.push(Entry { tag: pointer, kind: 4, count: 1, value: long(big, at).to_vec() });
        }
    }
    if top.is_empty() {
        return Some((None, skipped));
    }
    top.sort_by_key(|e| e.tag);
    let at = put_ifd(&mut out, big, &top);
    out[4..8].copy_from_slice(&long(big, at));
    Some((Some(out), skipped))
}

/// Err when the value takes more than `most` bytes or cannot be read.
pub(crate) fn value(
    file: &(impl Source + ?Sized),
    tag: u16,
    most: usize,
) -> Option<Result<Vec<u8>, ()>> {
    let (big, ifd0) = start(file)?;
    let table = table(file, big, ifd0)?;
    Some(read_value(file, big, entry(&table, big, tag)?, most).ok_or(()))
}

/// IFD0 and each IFD after it but a smaller copy and a mask of another; 0 for no TIFF.
pub fn pages(file: &[u8], stop: &dyn Fn() -> bool) -> usize {
    let Some((big, mut at)) = start(file) else {
        return 0;
    };
    let (mut seen, mut pages) = (HashSet::new(), 0);
    while at != 0
        && !stop()
        && seen.len() < PAGES_MAX
        && seen.insert(at)
        && let Some(table) = table(file, big, at)
    {
        let kind = entry(&table, big, NEW_SUBFILE_TYPE).and_then(|e| u32_in(e, 8, big));
        pages += usize::from(pages == 0 || kind.is_none_or(|k| k & 0b101 == 0));
        let next = u64::from(at) + 2 + table.len() as u64;
        at = bytes_at(file, next, 4).and_then(|b| u32_in(&b, 0, big)).unwrap_or(0);
    }
    pages
}

fn entry(table: &[u8], big: bool, tag: u16) -> Option<&[u8; 12]> {
    let mut entries = table.as_chunks::<12>().0.iter();
    entries.find(|e| u16_in(&e[..], 0, big) == Some(tag))
}

/// The byte order of a TIFF and the offset of its IFD0.
fn start(file: &(impl Source + ?Sized)) -> Option<(bool, u32)> {
    let head = bytes_at(file, 0, 8)?;
    let big = tiff_order(&head)?;
    Some((big, u32_in(&head, 4, big)?))
}

/// The raw 12-byte entries.
fn table(file: &(impl Source + ?Sized), big: bool, at: u32) -> Option<Vec<u8>> {
    let count = u16_in(&bytes_at(file, at.into(), 2)?, 0, big)?;
    bytes_at(file, u64::from(at) + 2, 12 * usize::from(count))
}

/// The first entry of each `wanted` tag, and whether one was left out: its value cannot be read or
/// passes [`VALUE_MAX`], or all of them [`VALUES_MAX`].
fn entries(
    file: &(impl Source + ?Sized),
    big: bool,
    table: &[u8],
    wanted: impl Fn(u16) -> bool,
) -> (Vec<Entry>, bool) {
    let mut out = Vec::new();
    let mut skipped = false;
    let mut seen = HashSet::new();
    let mut room = VALUES_MAX;
    for e in table.as_chunks::<12>().0 {
        let field = |at| u16_in(e, at, big);
        let (Some(tag), Some(kind), Some(count)) = (field(0), field(2), u32_in(e, 4, big)) else {
            continue;
        };
        if !wanted(tag) || !seen.insert(tag) {
            continue;
        }
        let value = read_value(file, big, e, VALUE_MAX.min(room));
        let left = value.as_ref().and_then(|v| room.checked_sub(v.len()));
        let (Some(value), Some(left)) = (value, left) else {
            skipped = true;
            continue;
        };
        room = left;
        out.push(Entry { tag, kind, count, value });
    }
    (out, skipped)
}

/// None for an unknown type, a type that points to another IFD, and a value past `most` bytes or
/// past the end.
fn read_value(file: &(impl Source + ?Sized), big: bool, e: &[u8], most: usize) -> Option<Vec<u8>> {
    let size: usize = match u16_in(e, 2, big)? {
        // 129 is Exif 3.0's UTF-8 text.
        1 | 2 | 6 | 7 | 129 => 1,
        3 | 8 => 2,
        4 | 9 | 11 => 4,
        5 | 10 | 12 => 8,
        _ => return None,
    };
    let len = size.checked_mul(u32_in(e, 4, big)? as usize)?;
    match len {
        _ if len > most => None,
        0..=4 => Some(e[8..8 + len].to_vec()),
        _ => bytes_at(file, u32_in(e, 8, big)?.into(), len),
    }
}

/// Returns the offset it is put at.
fn put_ifd(out: &mut Vec<u8>, big: bool, entries: &[Entry]) -> u32 {
    let at = out.len();
    let mut values: Vec<u8> = Vec::new();
    let from = at + 2 + 12 * entries.len() + 4;
    out.extend(short(big, entries.len() as u16));
    for e in entries {
        out.extend(short(big, e.tag));
        out.extend(short(big, e.kind));
        out.extend(long(big, e.count));
        match e.value.len() {
            n @ 0..=4 => {
                out.extend(&e.value);
                out.extend(&[0; 4][n..]);
            }
            n => {
                out.extend(long(big, (from + values.len()) as u32));
                values.extend(&e.value);
                values.extend(&[0][..n % 2]);
            }
        }
    }
    out.extend([0; 4]);
    out.extend(values);
    at as u32
}

fn short(big: bool, v: u16) -> [u8; 2] {
    match big {
        true => v.to_be_bytes(),
        false => v.to_le_bytes(),
    }
}

fn long(big: bool, v: u32) -> [u8; 4] {
    match big {
        true => v.to_be_bytes(),
        false => v.to_le_bytes(),
    }
}

#[cfg(test)]
pub(crate) mod tests;
