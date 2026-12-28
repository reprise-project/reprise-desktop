use super::*;
use crate::orient::{exif_camera, exif_taken_at, upright_exif, without_pictures};

/// IFD0 follows `gap` bytes of pixels; `more` goes into it. The Exif IFD has a date and a maker
/// note.
pub(crate) fn photo(big: bool, gap: usize, more: Vec<(u16, u16, u32, Vec<u8>)>) -> Vec<u8> {
    let entry = |(tag, kind, count, value)| Entry { tag, kind, count, value };
    let ascii = |tag, text: &str| {
        let value = [text.as_bytes(), b"\0"].concat();
        entry((tag, 2, value.len() as u32, value))
    };
    let mut out = match big {
        true => b"MM\0*\0\0\0\0".to_vec(),
        false => b"II*\0\0\0\0\0".to_vec(),
    };
    out.resize(8 + gap.next_multiple_of(2), 0xab);
    let sub = [ascii(0x9003, "2018:06:13 18:12:33"), entry((0x927c, 7, 6, b"SECRET".to_vec()))];
    let sub = put_ifd(&mut out, big, &sub);
    let mut top = vec![
        entry((0x100, 4, 1, long(big, 2).to_vec())),
        entry((0x111, 4, 1, long(big, 8).to_vec())),
        entry((0x112, 3, 1, short(big, 6).to_vec())),
        ascii(0x10f, "Imacon"),
        ascii(0x13b, "Kovács"),
        entry((EXIF_IFD, 4, 1, long(big, sub).to_vec())),
    ];
    top.extend(more.into_iter().map(entry));
    top.sort_by_key(|e| e.tag);
    let at = put_ifd(&mut out, big, &top);
    out[4..8].copy_from_slice(&long(big, at));
    out
}

fn holds(file: &[u8], what: &[u8]) -> bool {
    file.windows(what.len()).any(|w| w == what)
}

#[test]
fn a_tiff_s_date_and_camera_come_out_without_its_pixels_facing_and_maker_note() {
    for big in [false, true] {
        let file = photo(big, 300_000, vec![(0x2bc, 1, 5, b"<xmp>".to_vec())]);
        let exif = exif(&file[..], 4096).unwrap().unwrap();
        let taken = exif_taken_at(&exif).unwrap();
        assert_eq!((taken.year(), taken.month(), taken.day()), (2018, 6, 13));
        assert_eq!(exif_camera(&exif).as_deref(), Some("Imacon"));
        assert!(holds(&exif, "Kovács".as_bytes()));
        assert!(!holds(&exif, &[0xab; 2]) && !holds(&exif, b"SECRET") && !holds(&exif, b"<xmp>"));
        assert_eq!(crate::orient::exif_facing(&exif).map(|o| o.exif()), Some(1));
        assert!(upright_exif(&exif, (2, 2)).is_some() && without_pictures(&exif).is_some());
        assert_eq!(value(&file[..], 0x2bc, 5), Some(Ok(b"<xmp>".to_vec())));
        assert_eq!(value(&file[..], 0x2bc, 4), Some(Err(())), "past the most");
        assert!(!skips(&file[..]));
    }
}

#[test]
fn a_broken_tiff_gives_nothing_that_is_past_its_end() {
    let file = photo(false, 0, vec![(0x10e, 2, u32::MAX, vec![1; 5])]);
    let exif = exif(&file[..], 4096).unwrap().unwrap();
    assert_eq!(exif_camera(&exif).as_deref(), Some("Imacon"), "without the rest");
    for at in 0..file.len() {
        for to in [0, 1, 0xff] {
            let mut file = file.clone();
            file[at] = to;
            if let Some(Ok(exif)) = super::exif(&file[..], 4096) {
                assert!(exif.len() <= 4096);
            }
        }
    }
    assert_eq!(super::exif(&b"II*\0\x08\0\0\0\0\0\0\0\0\0"[..], 64), None, "no tags");
}

#[test]
fn a_date_behind_a_pointer_of_the_ifd_type_is_read_and_a_tag_left_out_is_told() {
    let file = photo(true, 0, vec![(0x10e, 2, 70_000, vec![b'a'; 70_000])]);
    let taken = |file: &[u8]| exif_taken_at(&exif(file, 4096)?.ok()?);
    assert!(taken(&file).is_some());
    assert!(skips(&file[..]), "a description past the most");
    let mut file = photo(true, 0, vec![]);
    let pointer = (file.windows(4)).position(|w| w == b"\x87\x69\0\x04").unwrap();
    file[pointer + 3] = 13;
    assert!(taken(&file).is_some() && !skips(&file[..]));
    file[pointer + 3] = 7;
    assert!(taken(&file).is_none() && skips(&file[..]));
}

/// A TIFF whose Exif IFD has 16 values that take up all that is carried, a short one, and as many
/// more as it can list, each the same 64 KB of the file.
fn greedy() -> Vec<u8> {
    let mut out = b"MM\0*\0\0\0\x08\0\x01\x87\x69\0\x04\0\0\0\x01\0\0\0\x1a\0\0\0\0".to_vec();
    let tags: Vec<u16> = (1..=u16::MAX).filter(|t| !PICTURE_TAGS.contains(t)).collect();
    out.extend((tags.len() as u16).to_be_bytes());
    let values = (out.len() + 12 * tags.len()) as u32;
    for (i, tag) in tags.iter().enumerate() {
        let count = if i == 16 { 4 } else { VALUE_MAX as u32 };
        out.extend(tag.to_be_bytes());
        out.extend(7u16.to_be_bytes());
        out.extend(count.to_be_bytes());
        out.extend(values.to_be_bytes());
    }
    out.resize(out.len() + VALUE_MAX, 0xab);
    out
}

#[test]
fn values_the_file_states_over_and_over_take_no_more_memory_than_is_carried() {
    if !reprisebus::testsession::alone(|_| ()) {
        return;
    }
    let limit = rustix::process::Rlimit { current: Some(1 << 30), maximum: Some(1 << 30) };
    rustix::process::setrlimit(rustix::process::Resource::As, limit).unwrap();
    let file = greedy();
    assert!(file.len() < 1 << 20);
    assert!(exif(&file[..], VALUES_MAX * 2).unwrap().is_ok());
    assert!(skips(&file[..]));
}

#[test]
fn a_tiff_s_pages_are_counted_once_each_without_its_smaller_copies() {
    /// `magick xc:red xc:green xc:blue` of ImageMagick 7.1.2-39: IFDs at 14, 288 and 562.
    const THREE: &[u8] = include_bytes!("magick-3-pages.tif");
    let with = |at: usize, value: u32| {
        let mut file = THREE.to_vec();
        file[at..at + 4].copy_from_slice(&value.to_le_bytes());
        file
    };
    let (second_kind, third_next) = (288 + 10, 562 + 2 + 16 * 12);
    for (file, want, what) in [
        (THREE.to_vec(), 3, "as written"),
        (with(second_kind, 1), 2, "the second a smaller copy of the first"),
        (with(second_kind, 4), 2, "the second a mask"),
        (with(third_next, 14), 3, "a chain that starts over"),
        (with(third_next, u32::MAX), 3, "a chain that leaves the file"),
        (photo(true, 300_000, vec![]), 1, "one page"),
        (b"\x89PNG\r\n\x1a\n".to_vec(), 0, "no TIFF"),
    ] {
        assert_eq!(pages(&file, &|| false), want, "{what}");
    }
    assert_eq!(pages(THREE, &|| true), 0, "stopped");
}
