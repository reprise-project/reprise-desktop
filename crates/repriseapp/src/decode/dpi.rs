//! The resolution a picture file states for itself. Only the across resolution is read; pictures
//! with unequal ones are rare and print with square pixels.

use reprisefs::orient::{exif_dpi, is_jpeg, segment_bodies};

/// A file that says 1 dpi means none.
const PLAUSIBLE: std::ops::RangeInclusive<u32> = 24..=9600;

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// `None` when `bytes` says nothing usable.
pub fn dpi(bytes: &[u8]) -> Option<u32> {
    if bytes.starts_with(PNG_SIGNATURE) {
        png(&bytes[PNG_SIGNATURE.len()..]).filter(plausible)
    } else if is_jpeg(bytes) {
        jpeg(bytes)
    } else {
        exif_dpi(bytes).filter(plausible)
    }
}

fn plausible(dpi: &u32) -> bool {
    PLAUSIBLE.contains(dpi)
}

fn be16(b: &[u8], at: usize) -> Option<u32> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?) as u32)
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// pHYs before the first IDAT; its unit 1 is the metre.
fn png(mut b: &[u8]) -> Option<u32> {
    loop {
        let len = be32(b, 0)? as usize;
        let kind = b.get(4..8)?;
        let data = b.get(8..8usize.checked_add(len)?)?;
        match kind {
            b"pHYs" if data.len() == 9 && data[8] == 1 => {
                let per_metre = be32(data, 0)? as u64;
                return u32::try_from((per_metre * 254 + 5000) / 10000).ok();
            }
            b"IDAT" | b"IEND" => return None,
            _ => b = b.get(len.checked_add(12)?..)?,
        }
    }
}

/// The first of JFIF and EXIF, in file order, that states a plausible resolution.
fn jpeg(b: &[u8]) -> Option<u32> {
    segment_bodies(b).find_map(|(marker, data)| {
        let found = match marker {
            0xE0 => jfif(data),
            0xE1 => data.strip_prefix(b"Exif\0\0").and_then(exif_dpi),
            _ => None,
        };
        found.filter(plausible)
    })
}

/// JFIF's density: unit 1 dots per inch, 2 per centimetre, 0 an aspect ratio only.
fn jfif(d: &[u8]) -> Option<u32> {
    let d = d.strip_prefix(b"JFIF\0")?;
    let x = be16(d, 3)?;
    match d.get(2)? {
        1 => Some(x),
        2 => Some((x * 254 + 50) / 100),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const X_RESOLUTION: u16 = 0x011A;
    const RESOLUTION_UNIT: u16 = 0x0128;
    const RATIONAL: u16 = 5;

    fn png_with(chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut b = PNG_SIGNATURE.to_vec();
        for (kind, data) in chunks {
            b.extend((data.len() as u32).to_be_bytes());
            b.extend(*kind);
            b.extend(data);
            b.extend([0; 4]);
        }
        b
    }

    fn phys(per_metre: u32, unit: u8) -> Vec<u8> {
        let mut d = per_metre.to_be_bytes().to_vec();
        d.extend(per_metre.to_be_bytes());
        d.push(unit);
        d
    }

    #[test]
    fn a_png_states_its_dpi_in_phys_before_its_pixels() {
        let ihdr = (b"IHDR", vec![0; 13]);
        let ok = png_with(&[ihdr.clone(), (b"pHYs", phys(11811, 1)), (b"IDAT", vec![])]);
        assert_eq!(dpi(&ok), Some(300), "11811 per metre is 300 dpi");
        let late = png_with(&[ihdr.clone(), (b"IDAT", vec![]), (b"pHYs", phys(11811, 1))]);
        assert_eq!(dpi(&late), None, "pHYs after IDAT is not read");
        let aspect = png_with(&[ihdr.clone(), (b"pHYs", phys(1, 0)), (b"IDAT", vec![])]);
        assert_eq!(dpi(&aspect), None, "unit 0 is an aspect ratio only");
        let none = png_with(&[ihdr, (b"IDAT", vec![])]);
        assert_eq!(dpi(&none), None);
    }

    fn jpeg_with(segments: &[(u8, Vec<u8>)]) -> Vec<u8> {
        let mut b = vec![0xFF, 0xD8];
        for (marker, data) in segments {
            b.extend([0xFF, *marker]);
            b.extend(((data.len() + 2) as u16).to_be_bytes());
            b.extend(data);
        }
        b.extend([0xFF, 0xDA, 0, 2]);
        b
    }

    fn jfif_density(unit: u8, x: u16) -> Vec<u8> {
        let mut d = b"JFIF\0\x01\x02".to_vec();
        d.push(unit);
        d.extend(x.to_be_bytes());
        d.extend(x.to_be_bytes());
        d.extend([0, 0]);
        d
    }

    /// A big-endian EXIF block.
    fn exif_res(num: u32, den: u32, unit: u16) -> Vec<u8> {
        let mut t = b"MM\0*".to_vec();
        t.extend(8u32.to_be_bytes());
        t.extend(2u16.to_be_bytes());
        let rational_at = 8 + 2 + 2 * 12 + 4;
        t.extend(X_RESOLUTION.to_be_bytes());
        t.extend(RATIONAL.to_be_bytes());
        t.extend(1u32.to_be_bytes());
        t.extend((rational_at as u32).to_be_bytes());
        t.extend(RESOLUTION_UNIT.to_be_bytes());
        t.extend(3u16.to_be_bytes());
        t.extend(1u32.to_be_bytes());
        t.extend(unit.to_be_bytes());
        t.extend([0, 0]);
        t.extend(0u32.to_be_bytes());
        t.extend(num.to_be_bytes());
        t.extend(den.to_be_bytes());
        let mut d = b"Exif\0\0".to_vec();
        d.extend(t);
        d
    }

    #[test]
    fn a_jpeg_states_its_dpi_in_jfif_or_exif() {
        assert_eq!(dpi(&jpeg_with(&[(0xE0, jfif_density(1, 150))])), Some(150));
        assert_eq!(
            dpi(&jpeg_with(&[(0xE0, jfif_density(2, 118))])),
            Some(300),
            "118 per centimetre is 300 dpi"
        );
        let aspect_then_exif = jpeg_with(&[(0xE0, jfif_density(0, 1)), (0xE1, exif_res(72, 1, 2))]);
        assert_eq!(dpi(&aspect_then_exif), Some(72), "JFIF without a unit defers to EXIF");
        assert_eq!(dpi(&jpeg_with(&[(0xE1, exif_res(1200, 10, 3))])), Some(305));
        assert_eq!(dpi(&jpeg_with(&[(0xE0, jfif_density(0, 1))])), None);
    }

    #[test]
    fn an_implausible_jfif_density_defers_to_exif_and_a_tiff_states_its_own() {
        let both = jpeg_with(&[(0xE0, jfif_density(1, 1)), (0xE1, exif_res(300, 1, 2))]);
        assert_eq!(dpi(&both), Some(300), "JFIF's 1 dpi hides nothing");
        let mut filled = jpeg_with(&[(0xE0, jfif_density(1, 150))]);
        filled.splice(2..2, [0xFF, 0xFF]);
        assert_eq!(dpi(&filled), Some(150), "fill bytes before a marker");
        let tiff = exif_res(600, 1, 2)[6..].to_vec();
        assert_eq!(dpi(&tiff), Some(600));
    }

    #[test]
    fn an_implausible_or_cut_short_file_states_no_dpi() {
        assert_eq!(dpi(&jpeg_with(&[(0xE0, jfif_density(1, 1))])), None, "1 dpi");
        let cut = jpeg_with(&[(0xE1, exif_res(300, 1, 2))]);
        assert_eq!(dpi(&cut[..30]), None);
        assert_eq!(dpi(b"GIF89a"), None);
    }
}
