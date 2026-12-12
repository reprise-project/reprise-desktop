//! `reprise-decode --serve`: SVG icons drawn by [`reprisesvg`] at each size asked, request after
//! request, until stdin closes. A request this build cannot read is answered
//! [`Drawn::Failed`] and ends the loop, since what follows it on stdin can no longer be framed.

use std::io::{self, Read, Write};

use reprise_decode_protocol::serve::{Drawn, FILE_MAX, SvgRequest};

/// Answers the SVG requests on `input` on `output` until `input` closes.
pub fn serve(input: &mut impl Read, output: &mut impl Write) -> io::Result<()> {
    while let Some(request) = SvgRequest::read_from(input)? {
        match request {
            Ok(r) => answer(&r, input, output)?,
            Err(why) => {
                Drawn::Failed(why.clone()).write_to(output)?;
                output.flush()?;
                return Err(io::Error::new(io::ErrorKind::InvalidData, why));
            }
        }
    }
    Ok(())
}

/// Reads `r`'s file from `input` and writes one reply per size; a file past [`FILE_MAX`] is read
/// past unkept.
fn answer(r: &SvgRequest, input: &mut impl Read, output: &mut impl Write) -> io::Result<()> {
    if r.len > FILE_MAX {
        let skipped = io::copy(&mut input.take(r.len), &mut io::sink())?;
        if skipped < r.len {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        for _ in &r.sizes {
            Drawn::TooLarge.write_to(output)?;
        }
        return output.flush();
    }
    let mut bytes = vec![0; r.len as usize];
    input.read_exact(&mut bytes)?;
    for &px in &r.sizes {
        let drawn = match reprisesvg::draw(&bytes, px, r.images) {
            Ok(image) => Drawn::Picture {
                side: image.side,
                pixels: image.pixels,
            },
            Err(why) => Drawn::Refused(why),
        };
        drawn.write_to(output)?;
    }
    output.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><circle cx="8" cy="8" r="6" fill="#36c"/></svg>"##;
    /// About 120 000 dashes on 61 units of path, past the decoder's work estimate at any size.
    const DASHES: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><path d="M0 0L16 16L0 16L16 0" stroke="#000" stroke-dasharray="0.00025 0.00025"/></svg>"##;

    fn request(file: &[u8], sizes: &[u32]) -> Vec<u8> {
        let mut b = SvgRequest {
            len: file.len() as u64,
            images: false,
            sizes: sizes.to_vec(),
        }
        .to_bytes();
        b.extend_from_slice(file);
        b
    }

    #[test]
    fn each_request_gets_one_reply_per_size_until_stdin_closes() {
        let mut input = request(ICON.as_bytes(), &[16, 48]);
        input.extend(request(DASHES.as_bytes(), &[16]));
        let big = vec![b' '; FILE_MAX as usize + 1];
        input.extend(request(&big, &[16, 32]));
        input.extend(request(ICON.as_bytes(), &[24]));
        let mut out = Vec::new();
        serve(&mut input.as_slice(), &mut out).unwrap();
        let mut out = out.as_slice();
        for px in [16, 48] {
            let want = reprisesvg::draw(ICON.as_bytes(), px, false).unwrap();
            assert_eq!(
                Drawn::read_from(&mut out, px).unwrap(),
                Drawn::Picture {
                    side: px,
                    pixels: want.pixels
                }
            );
        }
        let Drawn::Refused(why) = Drawn::read_from(&mut out, 16).unwrap() else {
            panic!("refused")
        };
        assert!(why.contains("past the render budget"), "{why}");
        for px in [16, 32] {
            assert_eq!(Drawn::read_from(&mut out, px).unwrap(), Drawn::TooLarge);
        }
        assert!(matches!(
            Drawn::read_from(&mut out, 24).unwrap(),
            Drawn::Picture { side: 24, .. }
        ));
        assert!(out.is_empty());
    }

    #[test]
    fn a_request_it_cannot_read_fails_and_ends_the_loop() {
        let mut none = request(ICON.as_bytes(), &[]);
        none.extend(request(ICON.as_bytes(), &[16]));
        let mut out = Vec::new();
        assert!(serve(&mut none.as_slice(), &mut out).is_err());
        let mut out = out.as_slice();
        assert_eq!(
            Drawn::read_from(&mut out, 16).unwrap(),
            Drawn::Failed("0 sizes asked".into())
        );
        assert!(out.is_empty(), "nothing after it is answered");
    }

    #[test]
    fn a_request_cut_short_is_an_error() {
        let whole = request(ICON.as_bytes(), &[16]);
        let mut out = Vec::new();
        let cut = &whole[..whole.len() - 1];
        assert_eq!(
            serve(&mut &cut[..], &mut out).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }
}
