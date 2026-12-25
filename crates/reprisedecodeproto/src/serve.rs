//! What a program and `reprise-decode --serve` say to each other: SVG icons, request after
//! request, until the program closes stdin. A request is an [`SvgRequest`] and its file; the reply
//! is one [`Drawn`] per size asked, in order. A reply outgrows a pipe's buffer, so the program
//! reads a request's replies before it writes the next request, or reads them on another thread.

use std::io::{self, Read, Write};

use repriseconfine::helper::{TEXT_MAX, printable};

use crate::{PICTURE_HEAD, REPLY_PICTURE, REPLY_UNREADABLE};

/// The longest SVG file sent to be drawn.
pub const FILE_MAX: u64 = 1 << 20;
pub const SIZES_MAX: usize = 4;
/// The largest size asked for, in pixels a side.
pub const SIDE_MAX: u32 = 1024;
/// The CPU seconds a serving reprise-decode may use over its whole life; each request is held to
/// a deadline of its own.
pub const SERVE_CPU: u64 = 120;

/// Each request's first bytes, which a reprise-decode of another build may read: a new frame is
/// asked for by another word than `--serve`.
const MARK: [u8; 2] = [1, 3];

/// The bytes ahead of an [`SvgRequest`]'s sizes: [`MARK`], the file's length (little-endian),
/// whether embedded pictures may draw, and how many sizes follow (each a little-endian word).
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
        let mut b = MARK.to_vec();
        b.extend(self.len.to_le_bytes());
        b.extend([u8::from(self.images), self.sizes.len() as u8]);
        for side in &self.sizes {
            b.extend(side.to_le_bytes());
        }
        b
    }

    /// The next request on `input`, None when it closed before one. Not checked: the caps are held
    /// by [`crate::svgclient::SvgClient`], of the program that started this process.
    pub fn read_from(input: &mut impl Read) -> io::Result<Option<SvgRequest>> {
        let mut head = [0; HEAD_LEN];
        if !read_or_closed(input, &mut head)? {
            return Ok(None);
        }
        let [_, _, len @ .., images, count] = head;
        let mut sizes = vec![[0; 4]; count.into()];
        input.read_exact(sizes.as_flattened_mut())?;
        let sizes = sizes.into_iter().map(u32::from_le_bytes).collect();
        Ok(Some(SvgRequest { len: u64::from_le_bytes(len), images: images != 0, sizes }))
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
    /// The SVG is not drawn at this size: broken, or past the decoder's limits.
    Refused(String),
}

impl Drawn {
    /// [`REPLY_PICTURE`], the side twice and the words, or [`REPLY_UNREADABLE`], a u16 length and
    /// the text cut to [`TEXT_MAX`] bytes, all little-endian.
    pub fn write_to(&self, out: &mut impl Write) -> io::Result<()> {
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
            Drawn::Refused(why) => {
                let why = &why.as_bytes()[..why.len().min(TEXT_MAX)];
                out.write_all(&[REPLY_UNREADABLE])?;
                out.write_all(&(why.len() as u16).to_le_bytes())?;
                out.write_all(why)
            }
        }
    }

    /// The reply for a size of `side` read from `input`. A picture of another size, a text
    /// longer than [`TEXT_MAX`] or an unknown tag is an [`io::ErrorKind::InvalidData`] error; a
    /// reply cut short, [`io::ErrorKind::UnexpectedEof`]. The text is [`printable`].
    pub fn read_from(input: &mut impl Read, side: u32) -> io::Result<Drawn> {
        let bad = |why: String| io::Error::new(io::ErrorKind::InvalidData, why);
        let mut tag = [0];
        input.read_exact(&mut tag)?;
        match tag[0] {
            REPLY_PICTURE => {
                let mut size = [0; PICTURE_HEAD - 1];
                input.read_exact(&mut size)?;
                let (w, h) = (crate::word(&size, 0), crate::word(&size, 4));
                if w != Some(side) || h != Some(side) || side > SIDE_MAX {
                    return Err(bad(format!("a picture of {w:?} x {h:?} for {side} px asked")));
                }
                let mut bytes = vec![[0; 4]; side as usize * side as usize];
                input.read_exact(bytes.as_flattened_mut())?;
                let pixels = bytes.into_iter().map(u32::from_le_bytes).collect();
                Ok(Drawn::Picture { side, pixels })
            }
            REPLY_UNREADABLE => {
                let mut len = [0; 2];
                input.read_exact(&mut len)?;
                let len = usize::from(u16::from_le_bytes(len));
                if len > TEXT_MAX {
                    return Err(bad(format!("a reply text of {len} bytes")));
                }
                let mut why = vec![0; len];
                input.read_exact(&mut why)?;
                Ok(Drawn::Refused(printable(&why)))
            }
            other => Err(bad(format!("reprise-decode replied {other}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_svg_request_reads_back_as_written() {
        let r = SvgRequest { len: 0x0102_0304_0506, images: true, sizes: vec![16, 1024] };
        let b = r.to_bytes();
        assert_eq!(b.len(), HEAD_LEN + 8);
        assert_eq!(SvgRequest::read_from(&mut b.as_slice()).unwrap(), Some(r));
        assert_eq!(SvgRequest::read_from(&mut &[][..]).unwrap(), None);
        assert_eq!(
            SvgRequest::read_from(&mut &b[..4]).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }

    #[test]
    fn each_drawn_reply_reads_back_as_written_one_after_another() {
        let replies = [
            Drawn::Picture { side: 3, pixels: (0..9).map(|i| 0x8040_2010 + i).collect() },
            Drawn::Refused("svg refused: past the render budget".into()),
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
        Drawn::Picture { side: 2, pixels: vec![0; 4] }.write_to(&mut bytes).unwrap();
        let kind = |b: &[u8], side| Drawn::read_from(&mut &b[..], side).unwrap_err().kind();
        assert_eq!(kind(&bytes, 3), io::ErrorKind::InvalidData);
        assert_eq!(kind(&bytes[..bytes.len() - 1], 2), io::ErrorKind::UnexpectedEof);
        let mut long = vec![REPLY_UNREADABLE];
        long.extend(((TEXT_MAX + 1) as u16).to_le_bytes());
        long.resize(long.len() + TEXT_MAX + 1, b'x');
        assert_eq!(kind(&long, 2), io::ErrorKind::InvalidData);
        assert_eq!(kind(&[9], 2), io::ErrorKind::InvalidData);
        let mut written = Vec::new();
        Drawn::Refused("y".repeat(5000)).write_to(&mut written).unwrap();
        let Drawn::Refused(why) = Drawn::read_from(&mut written.as_slice(), 2).unwrap() else {
            panic!("refused")
        };
        assert_eq!(why.len(), TEXT_MAX, "a long text is cut to TEXT_MAX");
    }
}
