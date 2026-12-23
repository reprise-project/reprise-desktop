//! The date phones, cameras and screenshot programs write in a file's name:
//! `IMG_20261223_101112.jpg`, `PXL_20261223_091112345.jpg`, `VID-20261223-WA0001.mp4`,
//! `Screenshot_2026-12-23-10-11-12.png`, `Screenshot 2026-12-23 at 1.11.12 PM.png`,
//! `2026-12-23 10.11.12.jpg`.

use crate::bydate::{Date, Said};
use crate::orient::Taken;

/// What such a name starts with, in lower case; one with a time may start with the date.
const KINDS: [&str; 14] = [
    "img",
    "vid",
    "pxl",
    "mvimg",
    "pano",
    "burst",
    "photo",
    "video",
    "screenshot",
    "screenshot from",
    "screen_recording",
    "screenrecorder",
    "whatsapp image",
    "whatsapp video",
];
/// No phone wrote names like these before.
const FIRST_YEAR: i32 = 1990;

/// The date in file name `name`, a real one that is not after `now`.
pub(crate) fn read(name: &str, now: Taken) -> Option<Date> {
    let stem = crate::names::stem(name).to_ascii_lowercase();
    let kind = (KINDS.into_iter().filter(|k| stem.starts_with(k))).max_by_key(|k| k.len());
    let rest = match kind {
        Some(kind) => stem[kind.len()..].strip_prefix(['_', '-', ' '])?,
        None => &stem,
    };
    let (date, rest) = three(rest, 4, &['-'])?;
    let (time, said) = match time(rest) {
        Some(time) => (time, Said::InName),
        None if day_alone(kind, &stem, rest) => ([0; 3], Said::DayInName),
        None => return None,
    };
    let mut at = Taken::real(date, time).filter(|t| t.year >= FIRST_YEAR)?;
    if kind == Some("pxl") {
        at = Taken::local(at.as_utc())?;
    }
    (at <= now).then_some(Date { at, said })
}

/// The time at the start of `rest`, behind the mark after the date.
fn time(rest: &str) -> Option<[i32; 3]> {
    if let Some(rest) = rest.strip_prefix(" at ") {
        let hours = digits(rest).clamp(1, 2);
        let (time, rest) = three(rest, hours, &['-', '.'])?;
        return match half(rest) {
            Some(half) => by_halves(time, half),
            None => matches!(digits(rest), 0 | 3).then_some(time),
        };
    }
    let (time, rest) = three(rest.strip_prefix(['_', '-', ' '])?, 2, &['-', '.'])?;
    // Some add the thousandths of the second.
    matches!(digits(rest), 0 | 3).then_some(time)
}

/// How many digits `text` starts with.
fn digits(text: &str) -> usize {
    text.bytes().take_while(u8::is_ascii_digit).count()
}

/// The half of the day a 12-hour clock names.
#[derive(Clone, Copy)]
enum Half {
    Am,
    Pm,
}

/// The half `rest` starts with in lower case, with or without a space before it.
fn half(rest: &str) -> Option<Half> {
    let rest = rest
        .strip_prefix([' ', '\u{a0}', '\u{202f}'])
        .unwrap_or(rest);
    let (half, rest) = match (rest.strip_prefix("am"), rest.strip_prefix("pm")) {
        (Some(rest), _) => (Half::Am, rest),
        (_, Some(rest)) => (Half::Pm, rest),
        _ => return None,
    };
    (!rest.starts_with(char::is_alphanumeric)).then_some(half)
}

/// The 24-hour time of `hour`, minute and second on a 12-hour clock.
fn by_halves([hour, minute, second]: [i32; 3], half: Half) -> Option<[i32; 3]> {
    let after = match half {
        Half::Am => 0,
        Half::Pm => 12,
    };
    (1..=12)
        .contains(&hour)
        .then_some([hour % 12 + after, minute, second])
}

/// Whether a name of `kind` with `rest` after the date gives a day and no time on purpose: a file
/// WhatsApp saved (`-WA0001`), or a photo a rename gave its day (`2026-12-23 (2)`).
fn day_alone(kind: Option<&str>, stem: &str, rest: &str) -> bool {
    match kind {
        Some("img" | "vid") => {
            (rest.strip_prefix("-wa")).is_some_and(|n| n.starts_with(|c: char| c.is_ascii_digit()))
        }
        None => {
            let dashed = stem.as_bytes().get(4) == Some(&b'-');
            dashed && (rest.is_empty() || crate::names::is_paren(rest))
        }
        _ => false,
    }
}

/// Three numbers at the start of `text`, the first of `width` digits and the others of two, with
/// one of `marks` between them or none, and what follows.
fn three<'a>(text: &'a str, width: usize, marks: &[char]) -> Option<([i32; 3], &'a str)> {
    let mark = (text.get(width..)?.chars().next()).filter(|c| marks.contains(c));
    let (mut out, mut rest) = ([0; 3], text);
    for (i, n) in out.iter_mut().enumerate() {
        if let Some(mark) = mark.filter(|_| i > 0) {
            rest = rest.strip_prefix(mark)?;
        }
        let (digits, after) = rest.split_at_checked(if i == 0 { width } else { 2 })?;
        if !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        (*n, rest) = (digits.parse().ok()?, after);
    }
    Some((out, rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(date: [i32; 3], time: [i32; 3]) -> Taken {
        Taken::real(date, time).unwrap()
    }

    #[test]
    fn the_names_phones_and_cameras_give_say_a_date_and_time() {
        let now = at([2026, 12, 23], [12, 0, 0]);
        for name in [
            "IMG_20230501_120010.jpg",
            "img_20230501_120010_1.JPG",
            "IMG_20230501_120010123_HDR.jpg",
            "MVIMG_20230501_120010.jpg",
            "VID_20230501_120010.mp4",
            "VID-20230501-120010.mp4",
            "20230501_120010.jpg",
            "20230501_120010(0).jpg",
            "Screenshot_20230501-120010.png",
            "Screenshot_20230501_120010_Maps.png",
            "Screenshot_2023-05-01-12-00-10.png",
            "Screenshot from 2023-05-01 12-00-10.png",
            "WhatsApp Image 2023-05-01 at 12.00.10 (2).jpeg",
            "2023-05-01 12.00.10.jpg",
            "2023-05-01 12.00.10 (3).jpg",
        ] {
            let want = Date {
                at: at([2023, 5, 1], [12, 0, 10]),
                said: Said::InName,
            };
            assert_eq!(read(name, now), Some(want), "{name}");
        }
        let utc = at([2023, 5, 1], [12, 0, 10]).as_utc();
        let pixel = read("PXL_20230501_120010123.MP.jpg", now).unwrap();
        assert_eq!(pixel.at, Taken::local(utc).unwrap(), "in UTC");
    }

    #[test]
    fn a_12_hour_clock_says_which_half_of_the_day() {
        let now = at([2026, 12, 23], [12, 0, 0]);
        let time = |time: &str| {
            let name = format!("Screenshot 2023-05-01 at {time}.png");
            let date = read(&name, now).filter(|d| d.said == Said::InName)?;
            Some([date.at.hour, date.at.minute, date.at.second])
        };
        assert_eq!(time("10.15.20 PM"), Some([22, 15, 20]));
        assert_eq!(time("10.15.20 AM"), Some([10, 15, 20]));
        assert_eq!(time("1.05.10\u{202f}PM"), Some([13, 5, 10]));
        assert_eq!(time("1.05.10pm (2)"), Some([13, 5, 10]));
        assert_eq!(time("12.00.10 am"), Some([0, 0, 10]));
        assert_eq!(time("12.00.10 PM"), Some([12, 0, 10]));
        assert_eq!(time("9.05.10"), Some([9, 5, 10]));
        assert_eq!(time("22.15.20 Amsterdam"), Some([22, 15, 20]));
        for wrong in ["13.05.10 PM", "0.05.10 AM", "9", "105.10.10", ".05.10"] {
            assert_eq!(time(wrong), None, "{wrong}");
        }
        let whatsapp = "WhatsApp Image 2023-05-01 at 10.15.20 PM (1).jpeg";
        assert_eq!(read(whatsapp, now).map(|d| d.at.hour), Some(22));
    }

    #[test]
    fn a_name_with_a_day_alone_says_no_time() {
        let now = at([2026, 12, 23], [12, 0, 0]);
        for name in [
            "IMG-20230501-WA0001.jpg",
            "VID-20230501-WA0012.mp4",
            "2023-05-01 (2).jpg",
        ] {
            let want = Date {
                at: at([2023, 5, 1], [0; 3]),
                said: Said::DayInName,
            };
            assert_eq!(read(name, now), Some(want), "{name}");
        }
    }

    #[test]
    fn numbers_that_are_no_past_date_and_other_names_say_nothing() {
        let now = at([2026, 12, 23], [12, 0, 0]);
        assert!(read("IMG-20261223-WA0001.jpg", now).is_some(), "today");
        for name in [
            "IMG_20261223_120001.jpg",
            "IMG-20261224-WA0001.jpg",
            "IMG_20231301_120010.jpg",
            "IMG_20230229_120010.jpg",
            "IMG_20230501_250010.jpg",
            "IMG_18990501_120010.jpg",
            "IMG_20230501.jpg",
            "IMG_20230501_1200101.jpg",
            "IMG_1234.jpg",
            "IMG-20230501-WA.jpg",
            "DSC_20230501_120010.jpg",
            "Invoice 2023-05-01 12.00.10.jpg",
            "20230501.jpg",
            "2023-05-01 Anna.jpg",
            "IMG_2023\u{0661}501_120010.jpg",
            "IMG",
            "",
        ] {
            assert_eq!(read(name, now), None, "{name}");
        }
    }
}
