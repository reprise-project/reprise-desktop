//! reprise-encode turns a screenshot's pixels into a JPEG XL file in a process of its own, confined
//! before it reads them, so a codec bug costs one screenshot and never the session. No other program
//! links libjxl, so a missing one stops these screenshots alone. [`reprise_encode_protocol`] is what
//! it speaks.

mod allocbudget;
pub mod confine;
mod jxl;
#[cfg(test)]
#[path = "../../decode/src/pictures.rs"]
mod pictures;

use std::io::{self, Read, Write};

use reprise_encode_protocol::{Reply, Request};

/// Answers `r`, whose profile and pixels are on `input`, on `output`. Pixels past the budget are
/// refused unread: libjxl copies them into memory it counts against the budget anyway.
pub fn serve(
    input: &mut impl Read,
    output: &mut impl Write,
    r: Request,
    threads: usize,
) -> io::Result<()> {
    let reply = match r.pixels_len() {
        Some(len) if (len as u64).saturating_add(r.profile as u64) <= r.budget => {
            let mut profile = vec![0; r.profile];
            input.read_exact(&mut profile)?;
            let mut px = vec![0; len];
            input.read_exact(&mut px)?;
            encode(r, &profile, &px, threads)
        }
        _ => Reply::Memory,
    };
    reply.write_to(output)
}

fn encode(r: Request, profile: &[u8], px: &[u8], threads: usize) -> Reply {
    let coded = |profile| {
        let pic = jxl::Picture { px, channels: r.channels.count().into(), w: r.w, h: r.h, profile };
        jxl::encode(pic, r.jxl, r.budget as usize, threads)
    };
    match coded(profile) {
        // libjxl may fail on the profile as it is set or as the pixels are converted from it.
        Err(Reply::Codec(_)) if !profile.is_empty() => coded(&[]).map(Reply::Untagged),
        file => file.map(Reply::File),
    }
    .unwrap_or_else(|failed| failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprise_encode_protocol::{Channels, Jxl};
    use std::time::Duration;

    fn rgb(w: u32, h: u32) -> Vec<u8> {
        (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                [(x * 4) as u8, (y * 5) as u8, (((x ^ y) * 3) & 0xff) as u8]
            })
            .collect()
    }

    fn ask(r: Request, input: &[u8], budget: u64) -> Reply {
        let mut out = Vec::new();
        serve(&mut &input[..], &mut out, Request { budget, ..r }, 2).unwrap();
        Reply::parse(out).unwrap()
    }

    const LOSSLESS: Request = Request {
        w: 64,
        h: 48,
        channels: Channels::Rgb,
        jxl: Jxl { lossless: true, quality: 90, effort: 3 },
        profile: 0,
        budget: 256 << 20,
        deadline: Duration::from_secs(60),
    };

    #[test]
    fn a_request_gets_the_file_or_why_not() {
        let px = rgb(64, 48);
        let Reply::File(file) = ask(LOSSLESS, &px, 256 << 20) else { panic!("a file") };
        assert!(file.starts_with(&[0xff, 0x0a]), "a JPEG XL codestream");
        assert_eq!(ask(LOSSLESS, &px, 64 << 10), Reply::Memory);
        assert_eq!(ask(LOSSLESS, &[], 1000), Reply::Memory, "pixels past the budget are not read");
    }

    #[test]
    fn a_profile_libjxl_refuses_is_left_out_and_a_profile_counts_against_the_budget() {
        let px = rgb(64, 48);
        let lossy = Jxl { lossless: false, quality: 90, effort: 1 };
        let tagged = |icc: &[u8], budget| {
            let r = Request { jxl: lossy, profile: icc.len(), ..LOSSLESS };
            ask(r, &[icc, &px].concat(), budget)
        };
        let icc = pictures::tabled_srgb_icc();
        let Reply::File(plain) = tagged(&[], 256 << 20) else { panic!("a file") };
        assert!(matches!(tagged(&icc, 256 << 20), Reply::File(_)));
        assert_eq!(tagged(&icc[..200], 256 << 20), Reply::Untagged(plain.clone()), "cut short");
        // The header and the white point alone: its table's other tags get names of no meaning.
        let mut curveless = icc.clone();
        for tag in curveless[132..216].as_chunks_mut::<12>().0 {
            if tag[..4] != *b"wtpt" {
                tag[0] = b'x';
            }
        }
        assert_eq!(tagged(&curveless, 256 << 20), Reply::Untagged(plain), "no curves");
        let both = Request { profile: icc.len(), ..LOSSLESS };
        assert_eq!(ask(both, &[], (px.len() + icc.len() - 1) as u64), Reply::Memory);
    }

    #[test]
    fn an_rgba_request_keeps_its_alpha() {
        let px: Vec<u8> = rgb(64, 48)
            .chunks(3)
            .enumerate()
            .flat_map(|(i, p)| [p[0], p[1], p[2], (i * 7) as u8])
            .collect();
        let rgba = Request { channels: Channels::Rgba, ..LOSSLESS };
        let Reply::File(file) = ask(rgba, &px, 256 << 20) else { panic!("a file") };
        let dec = jpegxl_rs::decoder_builder()
            .pixel_format(jpegxl_rs::decode::PixelFormat { num_channels: 4, ..Default::default() })
            .build()
            .unwrap();
        let (_, back) = dec.decode_with::<u8>(&file).unwrap();
        assert_eq!(back, px);
        assert_eq!(
            ask(rgba, &[], (64 * 48 * 4) - 1),
            Reply::Memory,
            "four bytes a pixel count against the budget"
        );
    }
}
