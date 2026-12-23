//! What an MP4 or QuickTime film says of itself in its `moov` box: when it was taken and how long
//! it runs.

use crate::heif::boxes_in;
use crate::icc::{FileAt, Source, bytes_at};
use crate::orient::Taken;
use std::ops::Range;
use std::path::Path;

/// The most of a film's `meta` box read: it holds a few lines of text.
const META_MAX: u64 = 1 << 20;
/// From 1904, where the format's clock starts, to 1970.
const TO_UNIX: i64 = 2_082_844_800;
const CREATED: &[u8] = b"com.apple.quicktime.creationdate";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Film {
    /// By an iPhone's own clock.
    pub created: Option<Taken>,
    /// In the computer's time zone, as the film gives it in UTC. Some cameras write their own time
    /// there.
    pub taken: Option<Taken>,
    /// Rounded up; 0 for a film written in parts, which leaves its length out.
    pub seconds: Option<u64>,
}

/// What the film at `path` says; None for a file that is no MP4 or QuickTime film.
pub fn read(path: &Path) -> Option<Film> {
    let file = crate::ops::open_regular(path).ok()?;
    let size = file.metadata().ok()?.len();
    film(&FileAt(&file, size))
}

fn film(file: &(impl Source + ?Sized)) -> Option<Film> {
    let (_, moov) = boxes_in(file, 0..file.size()).find(|(kind, _)| kind == b"moov")?;
    let mut out = Film::default();
    for (kind, body) in boxes_in(file, moov) {
        match &kind {
            b"mvhd" => {
                let (taken, seconds) = head(file, &body).unzip();
                (out.taken, out.seconds) = (taken.flatten(), seconds.flatten());
            }
            b"meta" => out.created = created(file, body),
            _ => {}
        }
    }
    Some(out)
}

/// The date and length in the film's `mvhd` box.
fn head(file: &(impl Source + ?Sized), body: &Range<u64>) -> Option<(Option<Taken>, Option<u64>)> {
    let long = *bytes_at(file, body.start, 1)?.first()? == 1;
    let (word, len) = if long { (8, 32) } else { (4, 20) };
    let bytes = bytes_at(file, body.start, len)?;
    let number = |at: usize, n: usize| {
        bytes[at..at + n]
            .iter()
            .fold(0u64, |v, &b| v << 8 | b as u64)
    };
    let scale_at = 4 + 2 * word;
    let (scale, duration) = (number(scale_at, 4), number(scale_at + 4, word));
    // All ones say that the length is not known.
    let known = duration != u64::MAX >> (64 - 8 * word);
    let seconds = (known && scale > 0).then(|| duration.div_ceil(scale));
    let unix = i64::try_from(number(4, word)).ok()?.checked_sub(TO_UNIX);
    Some((unix.and_then(Taken::local), seconds))
}

/// The date an iPhone writes, `2024-07-15T20:05:00+0200`, by its own clock.
fn created(file: &(impl Source + ?Sized), body: Range<u64>) -> Option<Taken> {
    if body.end - body.start > META_MAX {
        return None;
    }
    // MP4 puts four bytes before the boxes, QuickTime none.
    let plain = bytes_at(file, body.start.checked_add(4)?, 4)? == b"hdlr"[..];
    let body = body.start + if plain { 0 } else { 4 }..body.end;
    let part = |of: &Range<u64>, want: [u8; 4]| {
        boxes_in(file, of.clone()).find_map(|(kind, body)| (kind == want).then_some(body))
    };
    let whole = |r: Range<u64>| bytes_at(file, r.start, usize::try_from(r.end - r.start).ok()?);
    let keys = whole(part(&body, *b"keys")?)?;
    let mut rest = keys.get(8..)?;
    let mut place = 1u32;
    while rest.get(8..u32::from_be_bytes(rest.get(..4)?.try_into().ok()?) as usize)? != CREATED {
        rest = &rest[u32::from_be_bytes(rest[..4].try_into().ok()?).max(8) as usize..];
        place += 1;
    }
    let entry = part(&part(&body, *b"ilst")?, place.to_be_bytes())?;
    let text = whole(part(&entry, *b"data")?)?;
    let text = std::str::from_utf8(text.get(8..27)?).ok()?;
    let (date, time) = text.split_once('T')?;
    let three = |s: &str, mark| -> Option<[i32; 3]> {
        let n: Option<Vec<i32>> = s.split(mark).map(|n| n.parse().ok()).collect();
        n?.try_into().ok()
    };
    Taken::real(three(date, '-')?, three(time, ':')?)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn boxed(kind: &[u8], body: &[u8]) -> Vec<u8> {
        [&(body.len() as u32 + 8).to_be_bytes()[..], kind, body].concat()
    }

    /// A film of no pictures, `seconds` long, taken at `unix` and, by an iPhone's clock, `created`.
    pub fn sample(unix: i64, seconds: u32, created: Option<&str>) -> Vec<u8> {
        let made = ((unix + TO_UNIX) as u32).to_be_bytes();
        let clock = [600u32.to_be_bytes(), (seconds * 600).to_be_bytes()].concat();
        let mvhd = boxed(
            b"mvhd",
            &[&[0; 4][..], &made, &made, &clock, &[0; 80]].concat(),
        );
        let meta = created.map_or(Vec::new(), |date| {
            let key =
                |name: &[u8]| [&(name.len() as u32 + 8).to_be_bytes()[..], b"mdta", name].concat();
            let keys = [&[0, 0, 0, 0, 0, 0, 0, 2][..], &key(b"make"), &key(CREATED)].concat();
            let data = |text: &str| {
                boxed(
                    b"data",
                    &[&[0, 0, 0, 1, 0, 0, 0, 0], text.as_bytes()].concat(),
                )
            };
            let list = [
                boxed(&[0, 0, 0, 1], &data("Apple")),
                boxed(&[0, 0, 0, 2], &data(date)),
            ];
            let parts = [
                boxed(b"hdlr", &[0; 24]),
                boxed(b"keys", &keys),
                boxed(b"ilst", &list.concat()),
            ];
            boxed(b"meta", &parts.concat())
        });
        [
            boxed(b"ftyp", b"qt  \0\0\0\0qt  "),
            boxed(b"mdat", &[0; 64]),
            boxed(b"moov", &[mvhd, meta].concat()),
        ]
        .concat()
    }

    #[test]
    fn a_film_says_its_length_and_its_date_by_the_cameras_clock_where_it_can() {
        let at = |secs| Taken::local(secs).unwrap();
        let of = |bytes: &[u8]| film(bytes).unwrap();
        let secs = 1_721_073_900;
        let said = of(&sample(secs, 3, None));
        assert_eq!((said.taken, said.seconds), (Some(at(secs)), Some(3)));
        assert_eq!(said.created, None);
        let said = of(&sample(secs, 90, Some("2024-07-16T01:05:00+0300")));
        assert_eq!(said.seconds, Some(90));
        assert_eq!(said.taken, Some(at(secs)));
        assert_eq!(said.created, Taken::real([2024, 7, 16], [1, 5, 0]));
        let said = of(&sample(secs, 90, Some("2024-13-16T01:05:00+0300")));
        assert_eq!(said.created, None, "no real date");
        assert_eq!(of(&sample(-TO_UNIX, 1, None)).taken, None, "left at zero");
        assert_eq!(
            of(&sample(253_402_300_800 - TO_UNIX, 1, None)).seconds,
            Some(1)
        );
        let mut short = sample(secs, 0, None);
        assert_eq!(of(&short).seconds, Some(0));
        let mvhd = short.windows(4).position(|w| w == b"mvhd").unwrap() + 4;
        short[mvhd + 16..mvhd + 20].copy_from_slice(&1u32.to_be_bytes());
        assert_eq!(of(&short).seconds, Some(1), "a part of a second");
        short[mvhd + 12..mvhd + 16].fill(0);
        assert_eq!(of(&short).seconds, None, "no scale");
    }

    #[test]
    fn a_file_cut_short_or_of_another_kind_says_nothing() {
        let whole = sample(1_721_073_900, 3, Some("2024-07-16T01:05:00+0300"));
        for cut in 0..whole.len() {
            assert_eq!(film(&whole[..cut]), None, "{cut}");
        }
        assert_eq!(film(&b"RIFF\0\0\0\0AVI LIST"[..]), None);
    }
}
