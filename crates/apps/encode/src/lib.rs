//! reprise-encode turns a screenshot's pixels into a file in a process of its own, confined before
//! it reads them, so a codec bug or a broken codec library costs one screenshot and never the
//! session. The compositor starts it as `reprise-encode --budget BYTES --deadline SECONDS`,
//! writes a [`Request`] and the pixels to its stdin and reads a [`Reply`] from its stdout.
//! Its stderr is for the compositor's log only.

pub mod codec;
pub mod confine;

use std::io::{self, Read, Write};
use std::time::Duration;

use codec::JxlCodec;
use repriseconfine::helper::{PROFILE_MAX, TEXT_MAX, printable};

/// A request's first byte: the protocol's version, which the compositor and its reprise-encode
/// agree on when both come from one build.
pub const PROTOCOL: u8 = 3;

/// A request's format byte: JPEG XL with [`Jxl`] settings.
pub const FORMAT_JXL: u8 = 1;

/// The bytes ahead of the color profile: [`PROTOCOL`], the format, the width and height
/// (little-endian), the channel count, four bytes of the format's settings and the profile's
/// length (little-endian).
pub const REQUEST_LEN: usize = 19;

/// What to encode; the color profile, then 8-bit pixels of `channels`, row by row, follow it on
/// stdin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub w: u32,
    pub h: u32,
    pub channels: Channels,
    pub format: Format,
    /// The bytes of the ICC profile the pixels are in, at most [`PROFILE_MAX`]; 0 for sRGB.
    pub profile: u32,
}

/// A pixel's 8-bit channels, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channels {
    /// Opaque red, green and blue.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Jxl(Jxl),
}

/// `[screenshot] jxl_lossless`, `jxl_quality` and `jxl_effort`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Jxl {
    pub lossless: bool,
    pub quality: u8,
    pub effort: u8,
}

impl Request {
    pub fn to_bytes(self) -> [u8; REQUEST_LEN] {
        let mut b = [0; REQUEST_LEN];
        b[0] = PROTOCOL;
        b[2..6].copy_from_slice(&self.w.to_le_bytes());
        b[6..10].copy_from_slice(&self.h.to_le_bytes());
        b[10] = self.channels.count();
        match self.format {
            Format::Jxl(j) => {
                b[1] = FORMAT_JXL;
                b[11] = j.lossless.into();
                b[12] = j.quality;
                b[13] = j.effort;
            }
        }
        b[15..].copy_from_slice(&self.profile.to_le_bytes());
        b
    }

    pub fn from_bytes(b: &[u8; REQUEST_LEN]) -> Result<Request, Unknown> {
        if b[0] != PROTOCOL {
            return Err(Unknown::Protocol(b[0]));
        }
        let word = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        let format = match b[1] {
            FORMAT_JXL => Format::Jxl(Jxl {
                lossless: b[11] != 0,
                quality: b[12],
                effort: b[13],
            }),
            other => return Err(Unknown::Format(other)),
        };
        let profile = word(15);
        if profile as usize > PROFILE_MAX {
            return Err(Unknown::Profile(profile));
        }
        Ok(Request {
            w: word(2),
            h: word(6),
            channels: Channels::of_count(b[10]).ok_or(Unknown::Channels(b[10]))?,
            format,
            profile,
        })
    }

    /// The length of the pixels that follow.
    pub fn pixels_len(&self) -> Option<usize> {
        (self.w as usize)
            .checked_mul(self.h as usize)?
            .checked_mul(self.channels.count().into())
    }
}

/// A request this build cannot read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unknown {
    /// The protocol version of another build.
    Protocol(u8),
    Format(u8),
    /// A channel count no [`Channels`] has.
    Channels(u8),
    /// A profile of this many bytes, past [`PROFILE_MAX`].
    Profile(u32),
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
    /// Nothing came back.
    Empty,
    /// A first byte no reply has.
    Tag(u8),
}

/// What the compositor allows one encode, fixed before the helper reads its request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The bytes the codec may allocate.
    pub budget: u64,
    /// When the compositor kills the helper.
    pub deadline: Duration,
}

impl Limits {
    pub fn to_args(self) -> [String; 4] {
        [
            "--budget".into(),
            self.budget.to_string(),
            "--deadline".into(),
            self.deadline.as_secs().to_string(),
        ]
    }

    pub fn from_args(args: &[String]) -> Option<Limits> {
        let [budget_flag, budget, deadline_flag, deadline] = args else {
            return None;
        };
        if budget_flag != "--budget" || deadline_flag != "--deadline" {
            return None;
        }
        Some(Limits {
            budget: budget.parse().ok()?,
            deadline: Duration::from_secs(deadline.parse().ok()?),
        })
    }
}

/// Answers the request on `input` on `output`. Pixels past `budget` are refused unread: the codec
/// copies them into memory it counts against the budget anyway.
pub fn serve(
    input: &mut impl Read,
    output: &mut impl Write,
    jxl: &Result<JxlCodec, String>,
    budget: u64,
    threads: usize,
) -> io::Result<()> {
    let mut head = [0; REQUEST_LEN];
    input.read_exact(&mut head)?;
    let reply = match Request::from_bytes(&head) {
        Err(Unknown::Protocol(p)) => Reply::Codec(format!(
            "the encoder is from another version (protocol {p} asked, reprise-encode speaks \
             {PROTOCOL})"
        )),
        Err(Unknown::Format(format)) => {
            Reply::Codec(format!("no format {format} in this reprise-encode"))
        }
        Err(Unknown::Channels(n)) => Reply::Codec(format!("no pixels of {n} channels")),
        Err(Unknown::Profile(n)) => Reply::Codec(format!("a color profile of {n} bytes")),
        Ok(r) => match r.pixels_len() {
            Some(len) if (len as u64).saturating_add(r.profile.into()) <= budget => {
                let mut profile = vec![0; r.profile as usize];
                input.read_exact(&mut profile)?;
                let mut px = vec![0; len];
                input.read_exact(&mut px)?;
                match (r.format, jxl) {
                    (Format::Jxl(_), Ok(codec)) => {
                        codec.encode(r, &profile, &px, budget, threads as u32)
                    }
                    (Format::Jxl(_), Err(why)) => Reply::Unavailable(why.clone()),
                }
            }
            _ => Reply::Memory,
        },
    };
    reply.write_to(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_reads_back_as_written() {
        let r = Request {
            w: 1920,
            h: 1080,
            channels: Channels::Rgb,
            format: Format::Jxl(Jxl {
                lossless: false,
                quality: 90,
                effort: 7,
            }),
            profile: 3144,
        };
        let b = r.to_bytes();
        assert_eq!(
            b[..2],
            [PROTOCOL, FORMAT_JXL],
            "the version, then the format"
        );
        assert_eq!(Request::from_bytes(&b), Ok(r));
        assert_eq!(r.pixels_len(), Some(1920 * 1080 * 3));
        let rgba = Request {
            channels: Channels::Rgba,
            ..r
        };
        assert_eq!(Request::from_bytes(&rgba.to_bytes()), Ok(rgba));
        assert_eq!(rgba.pixels_len(), Some(1920 * 1080 * 4));
        let mut two = b;
        two[10] = 2;
        assert_eq!(Request::from_bytes(&two), Err(Unknown::Channels(2)));
        let mut avif = b;
        avif[1] = 2;
        assert_eq!(Request::from_bytes(&avif), Err(Unknown::Format(2)));
        let mut long = b;
        long[15..].copy_from_slice(&(PROFILE_MAX as u32 + 1).to_le_bytes());
        assert_eq!(
            Request::from_bytes(&long),
            Err(Unknown::Profile(PROFILE_MAX as u32 + 1))
        );
        let mut newer = b;
        newer[0] = PROTOCOL + 1;
        assert_eq!(
            Request::from_bytes(&newer),
            Err(Unknown::Protocol(PROTOCOL + 1))
        );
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
        assert_eq!(
            Reply::parse(said),
            Ok(Reply::Codec("bad line [31m \u{fffd}".into()))
        );
        let mut long = vec![REPLY_UNAVAILABLE];
        long.resize(5000, b'x');
        let Ok(Reply::Unavailable(why)) = Reply::parse(long) else {
            panic!("an unavailable reply")
        };
        assert_eq!(why.len(), TEXT_MAX);
    }

    #[test]
    fn the_limits_read_back_from_the_arguments() {
        let l = Limits {
            budget: 512 << 20,
            deadline: Duration::from_secs(600),
        };
        assert_eq!(Limits::from_args(&l.to_args()), Some(l));
        assert_eq!(Limits::from_args(&["--budget".into(), "1".into()]), None);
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
        let mut input = r.to_bytes().to_vec();
        input.extend_from_slice(rgb);
        let mut out = Vec::new();
        serve(&mut input.as_slice(), &mut out, jxl, budget, 2).unwrap();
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
        format: Format::Jxl(Jxl {
            lossless: true,
            quality: 90,
            effort: 3,
        }),
        profile: 0,
    };

    #[test]
    fn a_request_gets_the_file_or_why_not() {
        let px = rgb(64, 48);
        let Reply::File(file) = ask(LOSSLESS, &px, &jxl(), 256 << 20) else {
            panic!("a file")
        };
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
        let request = Request {
            w: 1,
            h: 1,
            profile: 4,
            ..LOSSLESS
        };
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
        let rgba = Request {
            channels: Channels::Rgba,
            ..LOSSLESS
        };
        let Reply::File(file) = ask(rgba, &px, &jxl(), 256 << 20) else {
            panic!("a file")
        };
        let dec = jpegxl_rs::decoder_builder()
            .pixel_format(jpegxl_rs::decode::PixelFormat {
                num_channels: 4,
                ..Default::default()
            })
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

    #[test]
    fn a_request_of_another_protocol_version_is_a_codec_error() {
        let mut input = LOSSLESS.to_bytes().to_vec();
        input[0] = PROTOCOL + 1;
        let mut out = Vec::new();
        serve(&mut input.as_slice(), &mut out, &jxl(), 1 << 20, 1).unwrap();
        let Ok(Reply::Codec(why)) = Reply::parse(out) else {
            panic!("a codec error")
        };
        assert!(
            why.starts_with("the encoder is from another version"),
            "{why}"
        );
    }

    #[test]
    fn a_format_this_build_lacks_is_a_codec_error() {
        let mut input = LOSSLESS.to_bytes().to_vec();
        input[1] = 9;
        let mut out = Vec::new();
        serve(&mut input.as_slice(), &mut out, &jxl(), 1 << 20, 1).unwrap();
        assert_eq!(
            Reply::parse(out),
            Ok(Reply::Codec("no format 9 in this reprise-encode".into()))
        );
    }
}
