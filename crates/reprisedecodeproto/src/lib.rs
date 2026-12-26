//! What a program and reprise-decode say to each other. For one picture the program starts
//! `reprise-decode FORMAT LEN PIXELS SECONDS` (a [`Request`]), writes the file to its stdin and
//! reads a [`Reply`] from its stdout ([`client`]). SVG icons go to `reprise-decode --serve`
//! ([`serve`], [`svgclient`]). stderr is for the program's log only.

use std::io::{self, Write};
use std::time::Duration;

use repriseconfine::helper::{PROFILE_MAX, ReplyCap, TEXT_MAX, printable};

pub mod client;
pub mod serve;
pub mod svgclient;

pub const PROGRAM: &str = "reprise-decode";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Jxl,
    Avif,
    Heic,
    /// A TIFF, WebP, GIF, PNG, JPEG or BMP, told apart by its content.
    Photo,
}

impl Format {
    const ALL: [Format; 4] = [Format::Jxl, Format::Avif, Format::Heic, Format::Photo];

    fn word(self) -> &'static str {
        match self {
            Format::Jxl => "jxl",
            Format::Avif => "avif",
            Format::Heic => "heic",
            Format::Photo => "photo",
        }
    }
}

/// What to decode and what the decode may take, all of it reprise-decode's command line; stdin is
/// the file alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub format: Format,
    /// The file's length.
    pub len: u64,
    /// The most bytes of RGBA the picture, or any frame of it, may state.
    pub pixels: u64,
    /// How long the decode may run; the program kills reprise-decode a little after.
    pub deadline: Duration,
}

impl Request {
    pub fn to_args(self) -> [String; 4] {
        [
            self.format.word().into(),
            self.len.to_string(),
            self.pixels.to_string(),
            self.deadline.as_secs().to_string(),
        ]
    }

    pub fn from_args(args: &[String]) -> Option<Request> {
        let [format, len, pixels, seconds] = args else {
            return None;
        };
        Some(Request {
            format: Format::ALL.into_iter().find(|f| f.word() == format)?,
            len: len.parse().ok()?,
            pixels: pixels.parse().ok()?,
            deadline: Duration::from_secs(seconds.parse().ok()?),
        })
    }

    /// The most of reprise-decode's stdout a program reads, the largest picture reply, with a
    /// picture's buffer sized from its head.
    pub fn reply_cap(self) -> ReplyCap {
        let max = usize::try_from(self.pixels)
            .unwrap_or(usize::MAX)
            .saturating_add(PICTURE_HEAD + PROFILE_MAX);
        ReplyCap { max, head: PICTURE_HEAD, len_of: picture_len }
    }
}

/// The first byte of a reply: the width and height (little-endian words) and the RGBA follow.
pub const REPLY_PICTURE: u8 = 0;
/// The picture, or the memory its decode asked for, passes the limits.
pub const REPLY_TOO_LARGE: u8 = 1;
/// The file does not decode; why follows.
pub const REPLY_UNREADABLE: u8 = 2;
/// The library that decodes the format is not installed.
pub const REPLY_NO_DECODER: u8 = 4;
/// As [`REPLY_PICTURE`], and after the RGBA the ICC profile it is in, for a picture not turned to
/// sRGB: as the file states it, cut to [`PROFILE_MAX`] bytes.
pub const REPLY_PROFILED: u8 = 5;

/// The bytes of a picture reply ahead of its RGBA.
pub const PICTURE_HEAD: usize = 9;

/// The most bytes of the picture reply starting with `head`, None for another reply.
fn picture_len(head: &[u8]) -> Option<usize> {
    let profile = match *head.first()? {
        REPLY_PICTURE => 0,
        REPLY_PROFILED => PROFILE_MAX,
        _ => return None,
    };
    let (w, h) = (word(head, 1)?, word(head, 5)?);
    let rgba = u64::from(w) * u64::from(h) * 4;
    usize::try_from(rgba).ok()?.checked_add(PICTURE_HEAD + profile)
}

fn word(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// Unpremultiplied 8-bit RGBA, rows top to bottom, upright: sRGB, or in [`Picture::profile`].
#[derive(Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// The ICC profile the pixels are in, as the file states it and not checked. One of
    /// [`PROFILE_MAX`] bytes may be cut.
    pub profile: Option<Vec<u8>>,
    /// The reply as read: [`PICTURE_HEAD`] bytes, then [`Picture::rgba`].
    reply: Vec<u8>,
}

/// Writes the picture reply of `rgba`, `width` x `height` pixels in the ICC `profile`, or sRGB.
pub fn write_picture(
    out: &mut impl Write,
    width: u32,
    height: u32,
    rgba: &[u8],
    profile: Option<&[u8]>,
) -> io::Result<()> {
    out.write_all(&[match profile {
        Some(_) => REPLY_PROFILED,
        None => REPLY_PICTURE,
    }])?;
    out.write_all(&width.to_le_bytes())?;
    out.write_all(&height.to_le_bytes())?;
    out.write_all(rgba)?;
    if let Some(p) = profile {
        out.write_all(&p[..p.len().min(PROFILE_MAX)])?;
    }
    out.flush()
}

impl Picture {
    /// The picture reply `reply`, None when it is empty, its size and RGBA do not match or pass
    /// `pixels`, or its profile passes [`PROFILE_MAX`].
    fn of_reply(mut reply: Vec<u8>, pixels: u64) -> Option<Picture> {
        let (width, height) = (word(&reply, 1)?, word(&reply, 5)?);
        let len = (u64::from(width) * u64::from(height)).saturating_mul(4);
        if len == 0 || len > pixels {
            return None;
        }
        let end = usize::try_from(len).ok()?.checked_add(PICTURE_HEAD)?;
        let rest = reply.len().checked_sub(end)?;
        let profile = match reply[0] {
            REPLY_PROFILED if rest <= PROFILE_MAX => Some(reply.split_off(end)),
            REPLY_PICTURE if rest == 0 => None,
            _ => return None,
        };
        Some(Picture { width, height, profile, reply })
    }

    pub fn rgba(&self) -> &[u8] {
        &self.reply[PICTURE_HEAD..]
    }

    /// [`Picture::rgba`] in the reply's own buffer.
    pub fn into_rgba(self) -> Vec<u8> {
        let mut reply = self.reply;
        reply.drain(..PICTURE_HEAD);
        reply
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Reply {
    Picture(Picture),
    TooLarge,
    Unreadable(String),
    NoDecoder,
}

impl Reply {
    pub fn write_to(&self, out: &mut impl Write) -> io::Result<()> {
        match self {
            Reply::Picture(p) => {
                out.write_all(&p.reply)?;
                out.write_all(p.profile.as_deref().unwrap_or_default())?;
            }
            Reply::TooLarge => out.write_all(&[REPLY_TOO_LARGE])?,
            Reply::NoDecoder => out.write_all(&[REPLY_NO_DECODER])?,
            Reply::Unreadable(why) => {
                out.write_all(&[REPLY_UNREADABLE])?;
                out.write_all(why.as_bytes())?;
            }
        }
        out.flush()
    }

    /// The reply in `bytes`, all of reprise-decode's stdout, for a request of at most `pixels`
    /// bytes. Its text is [`printable`].
    pub fn parse(bytes: Vec<u8>, pixels: u64) -> Result<Reply, BadReply> {
        let Some(&tag) = bytes.first() else {
            return Err(BadReply::Empty);
        };
        let text = |b: &[u8]| printable(&b[..b.len().min(TEXT_MAX)]);
        match tag {
            REPLY_PICTURE | REPLY_PROFILED => {
                Picture::of_reply(bytes, pixels).map(Reply::Picture).ok_or(BadReply::Size)
            }
            REPLY_TOO_LARGE => Ok(Reply::TooLarge),
            REPLY_NO_DECODER => Ok(Reply::NoDecoder),
            REPLY_UNREADABLE => Ok(Reply::Unreadable(text(&bytes[1..]))),
            other => Err(BadReply::Tag(other)),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum BadReply {
    Empty,
    /// A first byte no reply has.
    Tag(u8),
    /// A picture whose RGBA is not its stated size, or passes the limits.
    Size,
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Picture {
        fn new(width: u32, height: u32, rgba: &[u8]) -> Option<Picture> {
            let mut reply = Vec::new();
            write_picture(&mut reply, width, height, rgba, None).unwrap();
            Picture::of_reply(reply, u64::MAX)
        }
    }

    const PIXELS: u64 = 1 << 20;
    const REQUEST: Request = Request {
        format: Format::Jxl,
        len: 0x0102_0304_0506,
        pixels: PIXELS,
        deadline: Duration::from_secs(60),
    };

    #[test]
    fn a_request_reads_back_from_its_arguments() {
        for format in Format::ALL {
            let r = Request { format, ..REQUEST };
            assert_eq!(Request::from_args(&r.to_args()), Some(r));
        }
        let other = ["--file", "1", "--pixels", "1"].map(String::from);
        assert_eq!(Request::from_args(&other), None);
    }

    #[test]
    fn each_reply_reads_back_as_written() {
        for reply in [
            Reply::Picture(Picture::new(2, 1, &[1, 2, 3, 4, 5, 6, 7, 8]).unwrap()),
            Reply::TooLarge,
            Reply::NoDecoder,
            Reply::Unreadable("cut short".into()),
        ] {
            let mut bytes = Vec::new();
            reply.write_to(&mut bytes).unwrap();
            assert_eq!(Reply::parse(bytes, PIXELS).as_ref(), Ok(&reply));
        }
        assert_eq!(Reply::parse(Vec::new(), PIXELS), Err(BadReply::Empty));
        assert_eq!(Reply::parse(vec![9, 1], PIXELS), Err(BadReply::Tag(9)));
        let rgba = [1, 2, 3, 4, 5, 6, 7, 8];
        assert_eq!(Picture::new(2, 1, &rgba).unwrap().into_rgba(), rgba);
        assert!(Picture::new(2, 2, &[0; 8]).is_none());
        for (w, h) in [(0, 0), (0, 5), (5, 0)] {
            assert!(Picture::new(w, h, &[]).is_none(), "{w}x{h}");
        }
    }

    #[test]
    fn a_picture_reply_is_its_stated_size_within_the_limits() {
        let mut short = Vec::new();
        Reply::Picture(Picture::new(2, 1, &[0; 8]).unwrap()).write_to(&mut short).unwrap();
        short.pop();
        assert_eq!(Reply::parse(short, PIXELS), Err(BadReply::Size));
        assert_eq!(Reply::parse(vec![0, 1, 0], PIXELS), Err(BadReply::Size));
        let mut bytes = Vec::new();
        Reply::Picture(Picture::new(2, 1, &[0; 8]).unwrap()).write_to(&mut bytes).unwrap();
        assert_eq!(Reply::parse(bytes, 7), Err(BadReply::Size));
        let most = PICTURE_HEAD + (1 << 20) + PROFILE_MAX;
        assert_eq!(REQUEST.reply_cap().max, most);
        let len_of = REQUEST.reply_cap().len_of;
        let mut head = vec![REPLY_PICTURE];
        head.extend(3u32.to_le_bytes());
        head.extend(2u32.to_le_bytes());
        assert_eq!(len_of(&head), Some(PICTURE_HEAD + 24));
        assert_eq!(len_of(&head[..5]), None, "a cut head");
        head[0] = REPLY_PROFILED;
        assert_eq!(len_of(&head), Some(PICTURE_HEAD + 24 + PROFILE_MAX));
        head[0] = REPLY_UNREADABLE;
        assert_eq!(len_of(&head), None, "text");
    }

    #[test]
    fn a_picture_in_a_profile_brings_it_after_its_pixels_cut_to_the_most() {
        let rgba = [1, 2, 3, 4, 5, 6, 7, 8];
        let read = |icc: &[u8]| {
            let mut bytes = Vec::new();
            write_picture(&mut bytes, 2, 1, &rgba, Some(icc)).unwrap();
            let Ok(Reply::Picture(p)) = Reply::parse(bytes.clone(), PIXELS) else {
                panic!("a picture")
            };
            assert_eq!(p.rgba(), rgba);
            let profile = p.profile.clone().unwrap();
            let mut again = Vec::new();
            Reply::Picture(p).write_to(&mut again).unwrap();
            assert!(again == bytes, "written as read");
            (profile, bytes)
        };
        assert_eq!(read(b"icc").0, b"icc");
        let (cut, mut bytes) = read(&vec![7; PROFILE_MAX + 1]);
        assert_eq!(cut.len(), PROFILE_MAX);
        bytes.push(7);
        assert_eq!(Reply::parse(bytes, PIXELS), Err(BadReply::Size));
    }

    #[test]
    fn a_replys_text_is_one_line_of_at_most_1_kib() {
        let mut said = vec![REPLY_UNREADABLE];
        said.extend_from_slice(b"bad\nline\x1b[31m\0\xff");
        assert_eq!(
            Reply::parse(said, PIXELS),
            Ok(Reply::Unreadable("bad line [31m \u{fffd}".into()))
        );
        let mut long = vec![REPLY_UNREADABLE];
        long.resize(5000, b'x');
        let Ok(Reply::Unreadable(why)) = Reply::parse(long, PIXELS) else { panic!("a text") };
        assert_eq!(why.len(), TEXT_MAX);
    }
}
