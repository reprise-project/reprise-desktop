use super::*;
use image::ImageEncoder as _;
use reprisebus::testbus::oriented;

fn jpeg(w: u32, h: u32, gray: bool, exif: Option<u8>) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 90);
    if let Some(v) = exif {
        enc.set_exif_metadata(oriented(v)).unwrap();
    }
    let (px, colour) = match gray {
        true => (vec![90; (w * h) as usize], image::ExtendedColorType::L8),
        false => (vec![90; (w * h * 3) as usize], image::ExtendedColorType::Rgb8),
    };
    enc.write_image(&px, w, h, colour).unwrap();
    bytes
}

fn of(b: &[u8]) -> Option<Jpeg> {
    Jpeg::of(Arc::new(b.to_vec()))
}

fn segment(b: &[u8], marker: u8) -> usize {
    b.windows(2).position(|w| w == [0xFF, marker]).unwrap()
}

/// Right after the start of image.
fn with_segment(b: &[u8], marker: u8, payload: &[u8]) -> Vec<u8> {
    let len = (payload.len() + 2) as u16;
    let mut out = b[..2].to_vec();
    out.extend([0xFF, marker]);
    out.extend(len.to_be_bytes());
    out.extend(payload);
    out.extend(&b[2..]);
    out
}

#[test]
fn a_colour_or_grey_jpeg_is_held_byte_for_byte() {
    for gray in [false, true] {
        let b = jpeg(5, 3, gray, None);
        let j = of(&b).expect("a baseline JPEG");
        assert_eq!(j.data[..], b[..]);
        assert_eq!((j.width, j.height, j.gray), (5, 3, gray));
        assert_eq!((j.mirror, j.turns, j.size()), (false, 0, (5, 3)));
    }
}

#[test]
fn an_exif_facing_is_read_as_the_decoder_reads_it() {
    let want = [
        (1, false, 0),
        (2, true, 0),
        (3, false, 2),
        (4, true, 2),
        (5, true, 3),
        (6, false, 1),
        (7, true, 1),
        (8, false, 3),
    ];
    for (exif, mirror, turns) in want {
        let j = of(&jpeg(6, 2, false, Some(exif))).unwrap();
        assert_eq!((j.mirror, j.turns), (mirror, turns), "Orientation {exif}");
        let size = if turns % 2 == 1 { (2, 6) } else { (6, 2) };
        assert_eq!(j.size(), size, "Orientation {exif}");
    }
}

#[test]
fn a_progressive_frame_is_held() {
    let mut b = jpeg(4, 4, false, None);
    let sof = segment(&b, 0xC0);
    b[sof + 1] = 0xC2;
    assert_eq!(frame(&b).map(|f| f.width), Some(4));
}

#[test]
fn coding_a_pdf_reader_may_not_decode_is_left_to_the_decoder() {
    let b = jpeg(4, 4, false, None);
    let sof = segment(&b, 0xC0);
    for marker in [0xC3, 0xC9, 0xCA] {
        let mut odd = b.clone();
        odd[sof + 1] = marker;
        assert!(frame(&odd).is_none(), "SOF {marker:02X}");
    }
    let mut twelve = b.clone();
    twelve[sof + 4] = 12;
    assert!(frame(&twelve).is_none(), "12 bits a sample");
}

#[test]
fn colour_stored_as_rgb_is_left_to_the_decoder() {
    let b = jpeg(4, 4, false, None);
    let adobe = |transform| [b"Adobe".as_slice(), &[0, 100, 0, 0, 0, 0, transform]].concat();
    assert!(of(&with_segment(&b, 0xEE, &adobe(0))).is_none());
    assert!(of(&with_segment(&b, 0xEE, &adobe(1))).is_some());
    let mut named = b.clone();
    let ids = segment(&b, 0xC0) + 4 + 6;
    for (k, id) in b"RGB".iter().enumerate() {
        named[ids + 3 * k] = *id;
    }
    assert!(frame(&named).is_none());
}

#[test]
fn a_cut_jpeg_or_another_file_is_none() {
    let b = jpeg(16, 16, false, None);
    let (sof, sos) = (segment(&b, 0xC0), segment(&b, 0xDA));
    for (what, file) in [
        ("a PNG", &b"\x89PNG\r\n\x1a\n"[..]),
        ("cut inside its frame header", &b[..sof + 6]),
        ("cut inside its scan", &b[..(sos + b.len()) / 2]),
        ("no end of image", &b[..b.len() - 2]),
    ] {
        assert!(of(file).is_none(), "{what}");
    }
    let padded = [b.as_slice(), &[0; 7]].concat();
    assert!(of(&padded).is_some(), "zero bytes past the end of image");
}

#[test]
fn the_last_exif_segment_gives_the_facing() {
    let b = jpeg(6, 2, false, Some(6));
    let tiff = [b"Exif\0\0".as_slice(), &oriented(8)].concat();
    let app1 = segment(&b, 0xE1);
    let len = u16::from_be_bytes([b[app1 + 2], b[app1 + 3]]) as usize;
    let mut twice = b[..app1 + 2 + len].to_vec();
    twice.extend([0xFF, 0xE1]);
    twice.extend(((tiff.len() + 2) as u16).to_be_bytes());
    twice.extend(&tiff);
    twice.extend(&b[app1 + 2 + len..]);
    assert_eq!(of(&twice).map(|j| j.turns), Some(3));
}
