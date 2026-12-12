//! What a program and `reprise-decode --serve` say to each other: SVG icons, request after
//! request, until the program closes stdin. A request is an [`SvgRequest`] and its file; the reply
//! is one [`Drawn`] per size asked, in order. A reply outgrows a pipe's buffer, so the program
//! reads a request's replies before it writes the next request, or reads them on another thread.

use std::io::{self, Read, Write};

use repriseconfine::helper::{TEXT_MAX, printable};

use crate::{
    PICTURE_HEAD, PROTOCOL, REPLY_FAILED, REPLY_PICTURE, REPLY_TOO_LARGE, REPLY_UNREADABLE,
};

/// The longest SVG file drawn; a longer one is read past and answered [`Drawn::TooLarge`], so a
/// program sends none.
pub const FILE_MAX: u64 = 1 << 20;
/// The most sizes one request asks for.
pub const SIZES_MAX: usize = 4;
/// The largest size asked for, in pixels a side.
pub const SIDE_MAX: u32 = 1024;
/// The CPU seconds a serving reprise-decode may use over its whole life; each request is held to
/// a deadline of its own.
pub const SERVE_CPU: u64 = 120;

/// An SVG request's second byte, after [`PROTOCOL`], where a one-shot [`crate::Request`] has its
/// format; no format has it.
pub const SVG: u8 = 3;

/// The bytes ahead of an [`SvgRequest`]'s sizes: [`PROTOCOL`], [`SVG`], the file's length
/// (little-endian), whether embedded pictures may draw, and how many sizes follow (each a
/// little-endian word).
const HEAD_LEN: usize = 12;

/// An SVG icon drawn at each of `sizes`, square; its `len` bytes follow the request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SvgRequest {
    pub len: u64,
    /// Embedded pictures draw; without, an SVG holding one is refused.
    pub images: bool,
    pub sizes: Vec<u32>,
}

impl SvgRequest {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = vec![PROTOCOL, SVG];
        b.extend(self.len.to_le_bytes());
        b.extend([u8::from(self.images), self.sizes.len() as u8]);
        for side in &self.sizes {
            b.extend(side.to_le_bytes());
        }
        b
    }

    /// The next request on `input`, None when it closed before one. Err(why) for one this build
    /// does not take: another protocol or kind, no size, more than [`SIZES_MAX`], or a size
    /// outside 1..=[`SIDE_MAX`].
    pub fn read_from(input: &mut impl Read) -> io::Result<Option<Result<SvgRequest, String>>> {
        let mut head = [0; HEAD_LEN];
        if !read_or_closed(input, &mut head)? {
            return Ok(None);
        }
        let [version, kind, .., images, count] = head;
        let refused = |why: String| Ok(Some(Err(why)));
        if version != PROTOCOL {
            return refused(format!(
                "reprise-decode is from another version (protocol {version} asked, it speaks {PROTOCOL})"
            ));
        }
        if kind != SVG {
            return refused(format!(
                "a request of kind {kind} to reprise-decode --serve"
            ));
        }
        if images > 1 {
            return refused(format!("an images flag of {images}"));
        }
        if count == 0 || usize::from(count) > SIZES_MAX {
            return refused(format!("{count} sizes asked"));
        }
        let mut sizes = Vec::with_capacity(count.into());
        for _ in 0..count {
            let mut side = [0; 4];
            input.read_exact(&mut side)?;
            sizes.push(u32::from_le_bytes(side));
        }
        if let Some(side) = sizes.iter().find(|&&s| s == 0 || s > SIDE_MAX) {
            return refused(format!("a size of {side} px"));
        }
        let mut len = [0; 8];
        len.copy_from_slice(&head[2..10]);
        Ok(Some(Ok(SvgRequest {
            len: u64::from_le_bytes(len),
            images: images == 1,
            sizes,
        })))
    }
}

/// Fills `buf` from `input`, false when it closed before the first byte.
fn read_or_closed(input: &mut impl Read, buf: &mut [u8]) -> io::Result<bool> {
    let mut got = 0;
    while got < buf.len() {
        match input.read(&mut buf[got..]) {
            Ok(0) if got == 0 => return Ok(false),
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

/// The reply for one size of an [`SvgRequest`].
#[derive(Debug, PartialEq, Eq)]
pub enum Drawn {
    /// `side` x `side` premultiplied ARGB words, rows top to bottom.
    Picture { side: u32, pixels: Vec<u32> },
    /// The file is longer than [`FILE_MAX`].
    TooLarge,
    /// The SVG is not drawn at this size: broken, or past the decoder's limits.
    Refused(String),
    /// reprise-decode could not take the request (another version, a request it cannot read)
    /// and stops after this reply.
    Failed(String),
}

impl Drawn {
    /// Writes the reply: [`REPLY_PICTURE`] with the side twice and the words little-endian,
    /// [`REPLY_TOO_LARGE`], or a text reply's tag, its length (a little-endian u16, at most
    /// [`TEXT_MAX`]) and its bytes.
    pub fn write_to(&self, out: &mut impl Write) -> io::Result<()> {
        let text = |tag: u8, why: &str, out: &mut dyn Write| {
            let why = &why.as_bytes()[..why.len().min(TEXT_MAX)];
            out.write_all(&[tag])?;
            out.write_all(&(why.len() as u16).to_le_bytes())?;
            out.write_all(why)
        };
        match self {
            Drawn::Picture { side, pixels } => {
                out.write_all(&[REPLY_PICTURE])?;
                out.write_all(&side.to_le_bytes())?;
                out.write_all(&side.to_le_bytes())?;
                let mut buf = [[0; 4]; 4 << 10];
                for words in pixels.chunks(buf.len()) {
                    for (b, w) in buf.iter_mut().zip(words) {
                        *b = w.to_le_bytes();
                    }
                    out.write_all(buf[..words.len()].as_flattened())?;
                }
                Ok(())
            }
            Drawn::TooLarge => out.write_all(&[REPLY_TOO_LARGE]),
            Drawn::Refused(why) => text(REPLY_UNREADABLE, why, out),
            Drawn::Failed(why) => text(REPLY_FAILED, why, out),
        }
    }

    /// The reply for a size of `side` read from `input`. A picture of another size, a text
    /// longer than [`TEXT_MAX`] or an unknown tag is an [`io::ErrorKind::InvalidData`] error; a
    /// reply cut short, [`io::ErrorKind::UnexpectedEof`]. The text is [`printable`].
    pub fn read_from(input: &mut impl Read, side: u32) -> io::Result<Drawn> {
        let bad = |why: String| io::Error::new(io::ErrorKind::InvalidData, why);
        let mut tag = [0];
        input.read_exact(&mut tag)?;
        let text = |input: &mut dyn Read| -> io::Result<String> {
            let mut len = [0; 2];
            input.read_exact(&mut len)?;
            let len = usize::from(u16::from_le_bytes(len));
            if len > TEXT_MAX {
                return Err(bad(format!("a reply text of {len} bytes")));
            }
            let mut why = vec![0; len];
            input.read_exact(&mut why)?;
            Ok(printable(&why))
        };
        match tag[0] {
            REPLY_PICTURE => {
                let mut size = [0; PICTURE_HEAD - 1];
                input.read_exact(&mut size)?;
                let (w, h) = (crate::word(&size, 0), crate::word(&size, 4));
                if w != Some(side) || h != Some(side) || side > SIDE_MAX {
                    return Err(bad(format!(
                        "a picture of {w:?} x {h:?} for {side} px asked"
                    )));
                }
                let mut bytes = vec![[0; 4]; side as usize * side as usize];
                input.read_exact(bytes.as_flattened_mut())?;
                let pixels = bytes.into_iter().map(u32::from_le_bytes).collect();
                Ok(Drawn::Picture { side, pixels })
            }
            REPLY_TOO_LARGE => Ok(Drawn::TooLarge),
            REPLY_UNREADABLE => Ok(Drawn::Refused(text(input)?)),
            REPLY_FAILED => Ok(Drawn::Failed(text(input)?)),
            other => Err(bad(format!("reprise-decode replied {other}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(bytes: &[u8]) -> Result<SvgRequest, String> {
        SvgRequest::read_from(&mut &bytes[..]).unwrap().unwrap()
    }

    fn with(sizes: Vec<u32>) -> Vec<u8> {
        SvgRequest {
            len: 1,
            images: false,
            sizes,
        }
        .to_bytes()
    }

    #[test]
    fn an_svg_request_reads_back_as_written() {
        let r = SvgRequest {
            len: 0x0102_0304_0506,
            images: true,
            sizes: vec![16, 1024],
        };
        let b = r.to_bytes();
        assert_eq!(b[..2], [PROTOCOL, SVG], "the version, then the kind");
        assert_eq!(b.len(), HEAD_LEN + 8);
        assert_eq!(ask(&b), Ok(r));
        let head: [u8; crate::REQUEST_LEN] = b[..crate::REQUEST_LEN].try_into().unwrap();
        assert_eq!(
            crate::Request::from_bytes(&head),
            Err(crate::Unknown::Format(SVG)),
            "no one-shot format"
        );
        assert_eq!(SvgRequest::read_from(&mut &[][..]).unwrap(), None);
        assert_eq!(
            SvgRequest::read_from(&mut &b[..4]).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }

    #[test]
    fn an_svg_request_asks_one_to_four_sizes_of_1_to_1024_px() {
        assert!(ask(&with(vec![1, 2, 3, 1024])).is_ok());
        assert_eq!(ask(&with(vec![])), Err("0 sizes asked".into()));
        assert_eq!(ask(&with(vec![16; 5])), Err("5 sizes asked".into()));
        assert_eq!(ask(&with(vec![16, 0])), Err("a size of 0 px".into()));
        assert_eq!(ask(&with(vec![1025])), Err("a size of 1025 px".into()));
        let mut flag = with(vec![16]);
        flag[HEAD_LEN - 2] = 2;
        assert_eq!(ask(&flag), Err("an images flag of 2".into()));
    }

    #[test]
    fn a_request_of_another_version_or_kind_is_refused() {
        let mut newer = with(vec![16]);
        newer[0] = PROTOCOL + 1;
        assert!(
            ask(&newer)
                .unwrap_err()
                .starts_with("reprise-decode is from another version")
        );
        let mut jxl = with(vec![16]);
        jxl[1] = 1;
        assert_eq!(
            ask(&jxl),
            Err("a request of kind 1 to reprise-decode --serve".into())
        );
    }

    #[test]
    fn each_drawn_reply_reads_back_as_written_one_after_another() {
        let replies = [
            Drawn::Picture {
                side: 3,
                pixels: (0..9).map(|i| 0x8040_2010 + i).collect(),
            },
            Drawn::TooLarge,
            Drawn::Refused("svg refused: past the render budget".into()),
            Drawn::Failed("another version".into()),
        ];
        let mut bytes = Vec::new();
        for r in &replies {
            r.write_to(&mut bytes).unwrap();
        }
        let mut input = bytes.as_slice();
        for r in &replies {
            assert_eq!(&Drawn::read_from(&mut input, 3).unwrap(), r);
        }
        assert!(input.is_empty());
    }

    #[test]
    fn a_drawn_reply_of_another_size_a_long_text_or_cut_short_is_refused() {
        let mut bytes = Vec::new();
        Drawn::Picture {
            side: 2,
            pixels: vec![0; 4],
        }
        .write_to(&mut bytes)
        .unwrap();
        let kind = |b: &[u8], side| Drawn::read_from(&mut &b[..], side).unwrap_err().kind();
        assert_eq!(kind(&bytes, 3), io::ErrorKind::InvalidData);
        assert_eq!(
            kind(&bytes[..bytes.len() - 1], 2),
            io::ErrorKind::UnexpectedEof
        );
        let mut long = vec![REPLY_UNREADABLE];
        long.extend(((TEXT_MAX + 1) as u16).to_le_bytes());
        long.resize(long.len() + TEXT_MAX + 1, b'x');
        assert_eq!(kind(&long, 2), io::ErrorKind::InvalidData);
        assert_eq!(kind(&[9], 2), io::ErrorKind::InvalidData);
        let mut written = Vec::new();
        Drawn::Refused("y".repeat(5000))
            .write_to(&mut written)
            .unwrap();
        let Drawn::Refused(why) = Drawn::read_from(&mut written.as_slice(), 2).unwrap() else {
            panic!("refused")
        };
        assert_eq!(why.len(), TEXT_MAX, "a long text is cut to TEXT_MAX");
    }
}
