//! The picture in an ICO file that is a PNG of its own. The `image` crate's ICO decoder reads that
//! PNG without a memory limit, so whoever decodes pictures from outside decodes it as a PNG.

use crate::pngturn::is_png;

const HEADER: usize = 6;
const ENTRY: usize = 16;

/// The PNG to decode in place of `file`: the picture `image`'s `IcoDecoder` picks in an ICO, up to
/// the file's end. `file` itself when it is no ICO or the picture is a BMP.
pub fn picture(file: &[u8]) -> &[u8] {
    picked(file).filter(|p| is_png(p)).unwrap_or(file)
}

/// The first entry with the most bits a pixel, then the most pixels; the last entry wins a tie.
fn picked(file: &[u8]) -> Option<&[u8]> {
    if !file.starts_with(&[0, 0, 1, 0]) {
        return None;
    }
    let count = u16::from_le_bytes([*file.get(4)?, *file.get(5)?]);
    let entries = file.get(HEADER..HEADER + usize::from(count) * ENTRY)?;
    let score = |e: &[u8; ENTRY]| {
        let side = |s: u8| if s == 0 { 256 } else { u32::from(s) };
        (u16::from_le_bytes([e[6], e[7]]), side(e[0]) * side(e[1]))
    };
    let (mut best, others) = entries.as_chunks::<ENTRY>().0.split_last()?;
    for e in others {
        if score(e) > score(best) {
            best = e;
        }
    }
    let at = u32::from_le_bytes([best[12], best[13], best[14], best[15]]);
    file.get(at as usize..)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An ICO of `entries`: width, height, bits a pixel and the picture's bytes.
    fn ico(entries: &[(u8, u8, u8, &[u8])]) -> Vec<u8> {
        let mut out = vec![0, 0, 1, 0, entries.len() as u8, 0];
        let mut at = HEADER + ENTRY * entries.len();
        for (w, h, bits, picture) in entries {
            out.extend([*w, *h, 0, 0, 1, 0, *bits, 0]);
            out.extend((picture.len() as u32).to_le_bytes());
            out.extend((at as u32).to_le_bytes());
            at += picture.len();
        }
        for (.., picture) in entries {
            out.extend(*picture);
        }
        out
    }

    #[test]
    fn the_png_with_the_most_bits_then_pixels_is_picked_and_the_last_wins_a_tie() {
        let png = |n: u8| [&b"\x89PNG\r\n\x1a\n"[..], &[n]].concat();
        let (a, b, c) = (png(1), png(2), png(3));
        for (want, entries) in [
            (1, [(16, 16, 32, &a[..]), (0, 0, 8, &b), (8, 8, 32, &c)]),
            (2, [(16, 16, 32, &a), (0, 0, 32, &b), (255, 255, 32, &c)]),
            (3, [(16, 16, 32, &a), (16, 16, 32, &b), (16, 16, 32, &c)]),
            (1, [(16, 16, 32, &a), (16, 16, 32, &b), (8, 8, 32, &c)]),
        ] {
            let file = ico(&entries);
            assert_eq!(picture(&file)[8], want, "{entries:?}");
        }
    }

    #[test]
    fn a_file_without_a_png_to_pick_stays_itself() {
        let bmp = ico(&[
            (16, 16, 32, &[40, 0, 0, 0]),
            (8, 8, 32, b"\x89PNG\r\n\x1a\n"),
        ]);
        let short = &ico(&[(16, 16, 32, b"")])[..20];
        for file in [
            &bmp[..],
            short,
            &[0, 0, 1, 0, 0, 0],
            &[0, 0, 1, 0],
            b"GIF89a",
            b"",
        ] {
            assert_eq!(picture(file), file);
        }
    }
}
