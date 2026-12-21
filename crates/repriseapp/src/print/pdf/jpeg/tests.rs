use super::*;
use image::ImageEncoder as _;

/// A `w` x `h` JPEG, grey or colour, tagged Exif Orientation `exif` when given.
fn jpeg(w: u32, h: u32, gray: bool, exif: Option<u8>) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 90);
    if let Some(v) = exif {
        // A big-endian TIFF header and one IFD entry: Orientation (0x0112), SHORT, count 1.
        let tiff = [
            b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, v, 0, 0, 0, 0, 0,
            0,
        ];
        enc.set_exif_metadata(tiff.to_vec()).unwrap();
    }
    let (px, colour) = match gray {
        true => (vec![90; (w * h) as usize], image::ExtendedColorType::L8),
        false => (
            vec![90; (w * h * 3) as usize],
            image::ExtendedColorType::Rgb8,
        ),
    };
    enc.write_image(&px, w, h, colour).unwrap();
    bytes
}

fn of(b: &[u8]) -> Option<Jpeg> {
    Jpeg::of(Arc::new(b.to_vec()))
}

/// The offset of the first segment with `marker`.
fn segment(b: &[u8], marker: u8) -> usize {
    b.windows(2).position(|w| w == [0xFF, marker]).unwrap()
}

/// `b` with a `marker` segment holding `payload` right after its start of image.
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
fn a_colour_jpeg_is_held_byte_for_byte() {
    let b = jpeg(5, 3, false, None);
    let j = of(&b).expect("a baseline colour JPEG");
    assert_eq!(j.data[..], b[..]);
    assert_eq!((j.width, j.height, j.gray), (5, 3, false));
    assert_eq!((j.mirror, j.turns, j.size()), (false, 0, (5, 3)));
}

#[test]
fn a_grey_jpeg_is_one_component() {
    let j = of(&jpeg(4, 4, true, None)).unwrap();
    assert!(j.gray);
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
fn other_files_and_cut_jpegs_are_none() {
    let b = jpeg(4, 4, false, None);
    assert!(of(b"\x89PNG\r\n\x1a\n").is_none());
    assert!(of(&b[..segment(&b, 0xC0) + 6]).is_none());
}

#[test]
fn a_jpeg_cut_short_of_its_end_of_image_is_none() {
    let b = jpeg(16, 16, false, None);
    assert!(of(&b[..b.len() - 2]).is_none(), "no end of image");
    let sos = segment(&b, 0xDA);
    assert!(
        of(&b[..(sos + b.len()) / 2]).is_none(),
        "cut inside its scan"
    );
    let padded = [b.as_slice(), &[0; 7]].concat();
    assert!(of(&padded).is_some(), "zero bytes past the end of image");
}

#[test]
fn the_last_exif_segment_gives_the_facing() {
    let b = jpeg(6, 2, false, Some(6));
    let tiff = [
        b"Exif\0\0".as_slice(),
        &[
            b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 8, 0, 0, 0, 0, 0,
            0,
        ],
    ]
    .concat();
    let app1 = segment(&b, 0xE1);
    let len = u16::from_be_bytes([b[app1 + 2], b[app1 + 3]]) as usize;
    let mut twice = b[..app1 + 2 + len].to_vec();
    twice.extend([0xFF, 0xE1]);
    twice.extend(((tiff.len() + 2) as u16).to_be_bytes());
    twice.extend(&tiff);
    twice.extend(&b[app1 + 2 + len..]);
    assert_eq!(of(&twice).map(|j| j.turns), Some(3));
}
