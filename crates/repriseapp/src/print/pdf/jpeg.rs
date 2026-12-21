//! A JPEG file held in a PDF as it is (DCTDecode), so printing a photo stores no second coding
//! of it.

use image::metadata::Orientation;
use std::sync::Arc;

/// A JPEG a PDF reader draws as the picture decoder does: baseline or progressive, 8 bits a
/// sample, grey or YCbCr colour, whole to its end of image.
#[derive(Clone)]
pub struct Jpeg {
    pub(super) data: Arc<Vec<u8>>,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) gray: bool,
    /// The file's Exif facing: mirrored left to right, then turned this many quarter turns
    /// clockwise.
    pub(super) mirror: bool,
    pub(super) turns: u8,
}

impl Jpeg {
    /// `bytes` when they are such a JPEG, facing as the picture decoder reads its Exif.
    pub fn of(bytes: Arc<Vec<u8>>) -> Option<Jpeg> {
        let Frame {
            width,
            height,
            gray,
            exif,
        } = frame(&bytes)?;
        let (mirror, turns) = facing(exif);
        Some(Jpeg {
            data: bytes,
            width,
            height,
            gray,
            mirror,
            turns,
        })
    }

    /// Its size facing as its Exif says.
    pub fn size(&self) -> (u32, u32) {
        match self.turns % 2 {
            0 => (self.width, self.height),
            _ => (self.height, self.width),
        }
    }
}

/// An Exif Orientation (1 to 8) as a mirror left to right, then quarter turns clockwise.
pub(super) fn facing(exif: u8) -> (bool, u8) {
    match exif {
        2 => (true, 0),
        3 => (false, 2),
        4 => (true, 2),
        5 => (true, 3),
        6 => (false, 1),
        7 => (true, 1),
        8 => (false, 3),
        _ => (false, 0),
    }
}

#[derive(Debug, PartialEq)]
struct Frame {
    width: u32,
    height: u32,
    gray: bool,
    /// The Exif Orientation, 1 when it has none.
    exif: u8,
}

/// The frame header of `b` when a PDF reader decodes it as the picture decoder does and `b`
/// ends in an end of image, past any zero bytes padding it. Three components stored as RGB (an
/// Adobe segment saying so, or components named R, G and B) are left to the decoder, and the
/// last Exif segment gives the orientation, as the decoder reads them.
fn frame(b: &[u8]) -> Option<Frame> {
    if !b.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let (mut at, mut sof, mut rgb, mut exif) = (2, None, false, None);
    loop {
        if *b.get(at)? != 0xFF {
            return None;
        }
        while *b.get(at)? == 0xFF {
            at += 1;
        }
        let marker = b[at];
        at += 1;
        if marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        let len = u16::from_be_bytes([*b.get(at)?, *b.get(at + 1)?]) as usize;
        let seg = b.get(at + 2..at + len)?;
        match marker {
            0xDA => break,
            0xC0..=0xC2 => sof = Some(seg),
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | 0xD9 => return None,
            0xEE if seg.starts_with(b"Adobe") => rgb |= seg.get(11) == Some(&0),
            0xE1 if seg.len() > 6 && seg.starts_with(b"Exif\0\0") => exif = Some(&seg[6..]),
            _ => {}
        }
        at += len;
    }
    let end = b.iter().rposition(|&x| x != 0)?;
    if end <= at || b[end - 1..=end] != [0xFF, 0xD9] {
        return None;
    }
    let (&[precision, h0, h1, w0, w1, n], comps) = sof?.split_first_chunk::<6>()?;
    let (width, height) = (u16::from_be_bytes([w0, w1]), u16::from_be_bytes([h0, h1]));
    let ids: Vec<u8> = comps.as_chunks::<3>().0.iter().map(|c| c[0]).collect();
    let gray = match n {
        1 => true,
        3 if !rgb && ids != b"RGB" => false,
        _ => return None,
    };
    let exif = exif.and_then(Orientation::from_exif_chunk);
    (precision == 8 && width > 0 && height > 0 && ids.len() == n as usize).then_some(Frame {
        width: width.into(),
        height: height.into(),
        gray,
        exif: exif.map_or(1, Orientation::to_exif),
    })
}

#[cfg(test)]
mod tests;
