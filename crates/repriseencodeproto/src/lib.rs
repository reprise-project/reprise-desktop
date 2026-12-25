//! What the compositor and reprise-encode say to each other. The compositor starts it with a
//! [`Request`] as its arguments, writes the color profile and the pixels to its stdin and reads a
//! [`Reply`] from its stdout. Its stderr is for the compositor's log only.

use std::io::{self, Write};
use std::time::Duration;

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
/// As [`REPLY_FILE`], without the request's color profile, which the codec refused.
pub const REPLY_UNTAGGED: u8 = 4;

#[derive(Debug, PartialEq, Eq)]
pub enum Reply {
    File(Vec<u8>),
    /// The file without the request's color profile, which the codec refused.
    Untagged(Vec<u8>),
    Memory,
    Codec(String),
}

impl Reply {
    pub fn write_to(&self, out: &mut impl Write) -> io::Result<()> {
        let (tag, rest) = match self {
            Reply::File(file) => (REPLY_FILE, file.as_slice()),
            Reply::Untagged(file) => (REPLY_UNTAGGED, file.as_slice()),
            Reply::Memory => (REPLY_MEMORY, &[][..]),
            Reply::Codec(why) => (REPLY_CODEC, why.as_bytes()),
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
        let mut long = vec![REPLY_CODEC];
        long.resize(5000, b'x');
        let Ok(Reply::Codec(why)) = Reply::parse(long) else { panic!("a text") };
        assert_eq!(why.len(), TEXT_MAX);
    }
}
