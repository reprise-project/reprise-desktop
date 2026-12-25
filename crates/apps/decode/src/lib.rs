//! Turns a picture file or an SVG icon into pixels in a process of its own, so a decoder's crash,
//! abort or runaway allocation never costs the program that asked. It speaks
//! [`reprise_decode_protocol`]: a [`Request`] on its command line for one picture, or `--serve` for
//! SVG icons ([`svg`]). For a HEIC it loads libde265 before the confinement, which can open no file
//! ([`hevc`]).

pub mod avif;
#[cfg(test)]
mod avif_pictures;
mod colour;
pub mod confine;
pub mod heapcap;
pub mod heif;
pub mod hevc;
pub mod jxl;
pub mod photo;
#[cfg(test)]
mod pictures;
pub mod svg;

use std::io::{self, Read, Write};

use reprise_decode_protocol::{Format, Reply, Request};

#[cfg(test)]
#[global_allocator]
static HEAP: heapcap::Capped = heapcap::Capped;

pub fn heap_budget(pixel_bytes: u64) -> u64 {
    jxl::heap_budget(pixel_bytes).max(avif::heap_budget(pixel_bytes))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// The picture, or one of its frames, states more than the pixel budget.
    Size,
    /// The decode asked for more than its heap budget, the file passes the decoder's own limits,
    /// or the heap budget cannot be held because [`heapcap::Capped`] is not the global allocator.
    Memory,
    Time,
    /// The library that decodes its format is not installed.
    NoDecoder,
    /// Not a file of its format the decoder reads, or cut short.
    Broken,
}

/// Unpremultiplied 8-bit RGBA, rows top to bottom, with the file's orientation applied: sRGB, or in
/// `profile`.
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub px: Vec<u8>,
    /// The file's ICC profile, when its pixels are still in it.
    pub profile: Option<Vec<u8>>,
}

pub fn serve(input: &mut impl Read, output: &mut impl Write, r: Request) -> io::Result<()> {
    let mut bytes = Vec::new();
    if bytes.try_reserve_exact(r.len as usize).is_err() {
        return Reply::TooLarge.write_to(output);
    }
    input.take(r.len).read_to_end(&mut bytes)?;
    let (decoded, name) = match r.format {
        Format::Jxl => (jxl::first_frame(&bytes, r.pixels, r.deadline), "a JPEG XL"),
        Format::Avif => (avif::first_frame(&bytes, r.pixels, r.deadline), "an AVIF"),
        Format::Heic => (hevc::first_frame(&bytes, r.pixels, r.deadline), "a HEIC"),
        Format::Photo => (photo::first_frame(&bytes, r.pixels), "a TIFF, WebP or GIF"),
    };
    drop(bytes);
    let reply = match decoded {
        Ok(p) => {
            return reprise_decode_protocol::write_picture(
                output,
                p.width,
                p.height,
                &p.px,
                p.profile.as_deref(),
            );
        }
        Err(Refused::Size | Refused::Memory) => Reply::TooLarge,
        Err(Refused::NoDecoder) => Reply::NoDecoder,
        Err(Refused::Time) => {
            Reply::Unreadable(format!("the decode ran past its {} s limit", r.deadline.as_secs()))
        }
        Err(Refused::Broken) => {
            Reply::Unreadable(format!("not {name} this decoder reads, or cut short"))
        }
    };
    reply.write_to(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const PIXELS: u64 = 1 << 20;

    fn ask(format: Format, file: &[u8], pixels: u64) -> Reply {
        let request =
            Request { format, len: file.len() as u64, pixels, deadline: Duration::from_secs(60) };
        let mut out = Vec::new();
        serve(&mut &file[..], &mut out, request).unwrap();
        Reply::parse(out, pixels).unwrap()
    }

    #[test]
    fn a_request_gets_the_picture_or_why_not() {
        let px: Vec<u8> = (0..8 * 6 * 4).map(|i| (i * 5) as u8).collect();
        let file = pictures::encode(8, 6, &[&px], false);
        let Reply::Picture(p) = ask(Format::Jxl, &file, PIXELS) else { panic!("a picture") };
        assert_eq!((p.width, p.height), (8, 6));
        assert_eq!(p.rgba(), px);
        assert_eq!(ask(Format::Jxl, &file, 8 * 6 * 4 - 1), Reply::TooLarge);
        let cut = &file[..file.len() / 2];
        assert!(matches!(ask(Format::Jxl, cut, PIXELS), Reply::Unreadable(_)));
    }

    #[test]
    fn an_avif_request_gets_the_picture_or_why_not() {
        use crate::avif_pictures::*;
        let rgb = noise_rgb(8, 6, 8);
        let file = single(av1_rgb(8, 6, &rgb, Coding::EXACT), vec![ispe(8, 6)]);
        let Reply::Picture(p) = ask(Format::Avif, &file, PIXELS) else { panic!("a picture") };
        assert_eq!((p.width, p.height), (8, 6));
        assert_eq!(ask(Format::Avif, &file, 8 * 6 * 4 - 1), Reply::TooLarge);
        let cut = &file[..file.len() / 2];
        assert_eq!(
            ask(Format::Avif, cut, PIXELS),
            Reply::Unreadable("not an AVIF this decoder reads, or cut short".into())
        );
    }
}
