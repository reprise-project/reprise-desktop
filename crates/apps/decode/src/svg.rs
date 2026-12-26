//! `reprise-decode --serve`: SVG icons drawn until stdin closes, one reply per size asked.

use std::io::{self, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};

use reprise_decode_protocol::serve::{Drawn, SvgRequest};
use reprisesvg::Svg;

pub fn serve(input: &mut impl Read, output: &mut impl Write) -> io::Result<()> {
    while let Some(r) = SvgRequest::read_from(input)? {
        let mut bytes = vec![0; r.len as usize];
        input.read_exact(&mut bytes)?;
        let svg = caught(|| Svg::parse(&bytes, r.images));
        for &px in &r.sizes {
            let draw = |svg: &Svg| caught(|| svg.draw(px));
            let drawn = match svg.as_ref().map_err(String::clone).and_then(draw) {
                Ok(pixels) => Drawn::Picture { side: px, pixels },
                Err(why) => Drawn::Refused(why),
            };
            drawn.write_to(output)?;
        }
        output.flush()?;
    }
    Ok(())
}

/// usvg unwraps boxes that a file's numbers push past what an f32 holds.
fn caught<T>(read: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(read))
        .unwrap_or_else(|_| Err("svg refused: it breaks the decoder".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><circle cx="8" cy="8" r="6" fill="#36c"/></svg>"##;
    /// About 120 000 dashes on 61 units of path, past the decoder's work estimate at any size.
    const DASHES: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><path d="M0 0L16 16L0 16L16 0" stroke="#000" stroke-dasharray="0.00025 0.00025"/></svg>"##;

    /// Its pattern tile, a part of the shape's box, is too wide for an f32.
    const HUGE_TILE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><pattern id="p" width="1e30" height="1"><rect width="1" height="1"/></pattern><rect width="1e30" height="1e30" fill="url(#p)"/></svg>"##;

    fn request(file: &[u8], sizes: &[u32]) -> Vec<u8> {
        let mut b =
            SvgRequest { len: file.len() as u64, images: false, sizes: sizes.to_vec() }.to_bytes();
        b.extend_from_slice(file);
        b
    }

    #[test]
    fn each_request_gets_one_reply_per_size_until_stdin_closes() {
        let mut input = request(ICON.as_bytes(), &[16, 48]);
        input.extend(request(DASHES.as_bytes(), &[16]));
        input.extend(request(b"<svg", &[16, 48]));
        input.extend(request(HUGE_TILE.as_bytes(), &[16]));
        input.extend(request(ICON.as_bytes(), &[24]));
        let mut out = Vec::new();
        serve(&mut input.as_slice(), &mut out).unwrap();
        let mut out = out.as_slice();
        for px in [16, 48] {
            let pixels = Svg::parse(ICON.as_bytes(), false).unwrap().draw(px).unwrap();
            assert_eq!(
                Drawn::read_from(&mut out, px).unwrap(),
                Drawn::Picture { side: px, pixels }
            );
        }
        let Drawn::Refused(why) = Drawn::read_from(&mut out, 16).unwrap() else {
            panic!("refused")
        };
        assert!(why.contains("past the render budget"), "{why}");
        for px in [16, 48, 16] {
            assert!(matches!(Drawn::read_from(&mut out, px).unwrap(), Drawn::Refused(_)), "{px}");
        }
        assert!(matches!(Drawn::read_from(&mut out, 24).unwrap(), Drawn::Picture { side: 24, .. }));
        assert!(out.is_empty());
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
