//! reprise-encode turns a screenshot's pixels into a file in a process of its own, confined before
//! it reads them, so a codec bug or a broken codec library costs one screenshot and never the
//! session. The compositor starts it with a [`Request`] as its arguments, writes the color profile
//! and the pixels to its stdin and reads a [`Reply`] from its stdout. Its stderr is for the
//! compositor's log only.

pub mod codec;
pub mod confine;

use std::io::{self, Read, Write};
use std::time::Duration;

use codec::JxlCodec;
use repriseconfine::helper::{TEXT_MAX, printable};

/// What to encode and what the encode may take, all of it reprise-encode's command line. Stdin is
/// the color profile, then 8-bit pixels of `channels`, row by row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub w: u32,
    pub h: u32,
    pub channels: Channels,
    pub jxl: Jxl,
    /// The bytes of the ICC profile the pixels are in; 0 for sRGB.
    pub profile: usize,
    /// The bytes the codec may allocate.
    pub budget: u64,
    /// When the compositor kills the helper.
    pub deadline: Duration,
}

/// A pixel's 8-bit channels, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channels {
    Rgb,
    /// Red, green, blue and straight (not premultiplied) alpha.
    Rgba,
}

impl Channels {
    pub fn count(self) -> u8 {
        match self {
            Channels::Rgb => 3,
            Channels::Rgba => 4,
        }
    }

    fn of_count(n: u8) -> Option<Channels> {
        match n {
            3 => Some(Channels::Rgb),
            4 => Some(Channels::Rgba),
            _ => None,
        }
    }
}

/// `[screenshot] jxl_lossless`, `jxl_quality` and `jxl_effort`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Jxl {
    pub lossless: bool,
    pub quality: u8,
    pub effort: u8,
}

impl Request {
    pub fn to_args(self) -> [String; 9] {
        [
            self.w.to_string(),
            self.h.to_string(),
            self.channels.count().to_string(),
            self.jxl.lossless.to_string(),
            self.jxl.quality.to_string(),
            self.jxl.effort.to_string(),
            self.profile.to_string(),
            self.budget.to_string(),
            self.deadline.as_secs().to_string(),
        ]
    }

    pub fn from_args(args: &[String]) -> Option<Request> {
        let [w, h, channels, lossless, quality, effort, profile, budget, seconds] = args else {
            return None;
        };
        Some(Request {
            w: w.parse().ok()?,
            h: h.parse().ok()?,
            channels: Channels::of_count(channels.parse().ok()?)?,
            jxl: Jxl {
                lossless: lossless.parse().ok()?,
                quality: quality.parse().ok()?,
                effort: effort.parse().ok()?,
            },
            profile: profile.parse().ok()?,
            budget: budget.parse().ok()?,
            deadline: Duration::from_secs(seconds.parse().ok()?),
        })
    }

    pub fn pixels_len(&self) -> Option<usize> {
        (self.w as usize).checked_mul(self.h as usize)?.checked_mul(self.channels.count().into())
    }
}

/// The first byte of a reply: the file follows.
pub const REPLY_FILE: u8 = 0;
/// The encode needed more than the budget.
pub const REPLY_MEMORY: u8 = 1;
/// The codec's error message follows.
pub const REPLY_CODEC: u8 = 2;
/// The format's codec library did not load; why follows.
pub const REPLY_UNAVAILABLE: u8 = 3;
/// As [`REPLY_FILE`], without the request's color profile, which the codec refused.
pub const REPLY_UNTAGGED: u8 = 4;

#[derive(Debug, PartialEq, Eq)]
pub enum Reply {
    File(Vec<u8>),
    /// The file without the request's color profile, which the codec refused.
    Untagged(Vec<u8>),
    Memory,
    Codec(String),
    Unavailable(String),
}

impl Reply {
    pub fn write_to(&self, out: &mut impl Write) -> io::Result<()> {
        let (tag, rest) = match self {
            Reply::File(file) => (REPLY_FILE, file.as_slice()),
            Reply::Untagged(file) => (REPLY_UNTAGGED, file.as_slice()),
            Reply::Memory => (REPLY_MEMORY, &[][..]),
            Reply::Codec(why) => (REPLY_CODEC, why.as_bytes()),
            Reply::Unavailable(why) => (REPLY_UNAVAILABLE, why.as_bytes()),
        };
        out.write_all(&[tag])?;
        out.write_all(rest)?;
        out.flush()
    }

    /// The reply in `bytes`, all of the helper's stdout. Its text is cut to [`TEXT_MAX`] bytes
    /// and [`printable`].
    pub fn parse(mut bytes: Vec<u8>) -> Result<Reply, BadReply> {
        let Some(&tag) = bytes.first() else {
            return Err(BadReply::Empty);
        };
        let text = |b: &[u8]| printable(&b[..b.len().min(TEXT_MAX)]);
        match tag {
            REPLY_FILE | REPLY_UNTAGGED => {
                bytes.remove(0);
                Ok(match tag {
                    REPLY_FILE => Reply::File(bytes),
                    _ => Reply::Untagged(bytes),
                })
            }
            REPLY_MEMORY => Ok(Reply::Memory),
            REPLY_CODEC => Ok(Reply::Codec(text(&bytes[1..]))),
            REPLY_UNAVAILABLE => Ok(Reply::Unavailable(text(&bytes[1..]))),
            other => Err(BadReply::Tag(other)),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum BadReply {
    Empty,
    /// A first byte no reply has.
    Tag(u8),
}

/// Answers `r`, whose profile and pixels are on `input`, on `output`. Pixels past the budget are
/// refused unread: the codec copies them into memory it counts against the budget anyway.
pub fn serve(
    input: &mut impl Read,
    output: &mut impl Write,
    jxl: &Result<JxlCodec, String>,
    r: Request,
    threads: usize,
) -> io::Result<()> {
    let reply = match r.pixels_len() {
        Some(len) if (len as u64).saturating_add(r.profile as u64) <= r.budget => {
            let mut profile = vec![0; r.profile];
            input.read_exact(&mut profile)?;
            let mut px = vec![0; len];
            input.read_exact(&mut px)?;
            match jxl {
                Ok(codec) => codec.encode(r, &profile, &px, r.budget, threads as u32),
                Err(why) => Reply::Unavailable(why.clone()),
            }
        }
        _ => Reply::Memory,
    };
    reply.write_to(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_reads_back_from_its_arguments() {
        let r = Request {
            w: 1920,
            h: 1080,
            channels: Channels::Rgb,
            jxl: Jxl { lossless: false, quality: 90, effort: 7 },
            profile: 3144,
            budget: 512 << 20,
            deadline: Duration::from_secs(600),
        };
        let rgba = Request { channels: Channels::Rgba, ..r };
        for (r, pixels) in [(r, 1920 * 1080 * 3), (rgba, 1920 * 1080 * 4)] {
            assert_eq!(Request::from_args(&r.to_args()), Some(r));
            assert_eq!(r.pixels_len(), Some(pixels));
        }
        let other = ["--budget", "1", "--deadline", "1"].map(String::from);
        assert_eq!(Request::from_args(&other), None);
    }

    #[test]
    fn each_reply_reads_back_as_written() {
        for reply in [
            Reply::File(vec![0xff, 0x0a, 0]),
            Reply::File(Vec::new()),
            Reply::Untagged(vec![0xff, 0x0a, 0]),
            Reply::Memory,
            Reply::Codec("bad".into()),
            Reply::Unavailable("libjxl.so.0.13: cannot open shared object file".into()),
        ] {
            let mut bytes = Vec::new();
            reply.write_to(&mut bytes).unwrap();
            assert_eq!(Reply::parse(bytes).as_ref(), Ok(&reply));
        }
        assert_eq!(Reply::parse(Vec::new()), Err(BadReply::Empty));
        assert_eq!(Reply::parse(vec![9, 1]), Err(BadReply::Tag(9)));
    }

    #[test]
    fn a_replys_text_is_one_line_of_at_most_1_kib() {
        let mut said = vec![REPLY_CODEC];
        said.extend_from_slice(b"bad\nline\x1b[31m\0\xff");
        assert_eq!(Reply::parse(said), Ok(Reply::Codec("bad line [31m \u{fffd}".into())));
        let mut long = vec![REPLY_UNAVAILABLE];
        long.resize(5000, b'x');
        let Ok(Reply::Unavailable(why)) = Reply::parse(long) else {
            panic!("an unavailable reply")
        };
        assert_eq!(why.len(), TEXT_MAX);
    }
}

#[cfg(test)]
mod serve_tests {
    use super::*;

    fn rgb(w: u32, h: u32) -> Vec<u8> {
        (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                [(x * 4) as u8, (y * 5) as u8, (((x ^ y) * 3) & 0xff) as u8]
            })
            .collect()
    }

    fn ask(r: Request, rgb: &[u8], jxl: &Result<JxlCodec, String>, budget: u64) -> Reply {
        let mut out = Vec::new();
        serve(&mut &rgb[..], &mut out, jxl, Request { budget, ..r }, 2).unwrap();
        Reply::parse(out).unwrap()
    }

    fn jxl() -> Result<JxlCodec, String> {
        // SAFETY: the codec crate's own entry.
        Ok(unsafe { JxlCodec::from_fn(reprise_encode_jxl::reprise_encode_jxl_v3) })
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
        let Reply::File(file) = ask(LOSSLESS, &px, &jxl(), 256 << 20) else { panic!("a file") };
        assert!(file.starts_with(&[0xff, 0x0a]), "a JPEG XL codestream");
        assert_eq!(ask(LOSSLESS, &px, &jxl(), 64 << 10), Reply::Memory);
        assert_eq!(
            ask(LOSSLESS, &px, &jxl(), 1000),
            Reply::Memory,
            "pixels past the budget are not read"
        );
    }

    #[test]
    fn the_codec_gets_the_profile_ahead_of_the_pixels_and_both_count_against_the_budget() {
        unsafe extern "C" fn echo(
            px: *const u8,
            channels: u32,
            w: u32,
            h: u32,
            _: bool,
            _: u8,
            _: u8,
            profile: *const u8,
            profile_len: usize,
            _: u64,
            _: u32,
            sink: codec::Sink,
            ctx: *mut std::ffi::c_void,
        ) -> u8 {
            // SAFETY: the codec's contract: `px` holds w * h * channels bytes, `profile`
            // `profile_len`, and `sink` takes `ctx`.
            unsafe {
                let px = std::slice::from_raw_parts(px, (channels * w * h) as usize);
                let profile = std::slice::from_raw_parts(profile, profile_len);
                let both = [profile, b"|", px].concat();
                sink(ctx, both.as_ptr(), both.len());
            }
            REPLY_FILE
        }
        // SAFETY: `echo` has the codec's signature and contract.
        let codec = Ok(unsafe { JxlCodec::from_fn(echo) });
        let request = Request { w: 1, h: 1, profile: 4, ..LOSSLESS };
        let got = ask(request, b"iccvRGB", &codec, 7);
        assert_eq!(got, Reply::File(b"iccv|RGB".to_vec()));
        assert_eq!(ask(request, b"iccvRGB", &codec, 6), Reply::Memory);
    }

    #[test]
    fn an_rgba_request_keeps_its_alpha() {
        let px: Vec<u8> = rgb(64, 48)
            .chunks(3)
            .enumerate()
            .flat_map(|(i, p)| [p[0], p[1], p[2], (i * 7) as u8])
            .collect();
        let rgba = Request { channels: Channels::Rgba, ..LOSSLESS };
        let Reply::File(file) = ask(rgba, &px, &jxl(), 256 << 20) else { panic!("a file") };
        let dec = jpegxl_rs::decoder_builder()
            .pixel_format(jpegxl_rs::decode::PixelFormat { num_channels: 4, ..Default::default() })
            .build()
            .unwrap();
        let (_, back) = dec.decode_with::<u8>(&file).unwrap();
        assert_eq!(back, px);
        assert_eq!(
            ask(rgba, &px, &jxl(), (64 * 48 * 4) - 1),
            Reply::Memory,
            "four bytes a pixel count against the budget"
        );
    }

    #[test]
    fn a_jxl_request_without_the_codec_says_why_it_did_not_load() {
        let why = "/usr/lib/reprise/libreprise_encode_jxl.so: libjxl.so.0.13: cannot open shared object file";
        assert_eq!(
            ask(LOSSLESS, &rgb(64, 48), &Err(why.into()), 256 << 20),
            Reply::Unavailable(why.into())
        );
    }
}
