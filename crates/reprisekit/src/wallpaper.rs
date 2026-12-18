//! A wallpaper on a screen: Center at its own size, Tile from the top-left, Stretch to the screen's shape, Fill to cover it evenly cropped, Fit whole, or Span, one Fill over the box of every screen spanning it, each showing its part, composed over the desktop colour. The compositor composes each output with it, Reprise Settings its monitor preview.

use std::borrow::Cow;

use crate::raster::{Canvas, Rect, RectF};
use crate::theme::Color;

/// The largest side of a wallpaper picture the desktop shows, in pixels.
pub const MAX_SIDE: u32 = 16384;

/// The most bytes of file, and of decoded pixels, one wallpaper picture may take: the image
/// crate's own allocation cap, so every format meets the same one.
pub const MAX_BYTES: u64 = 512 << 20;

/// How long reprise-decode may decode one JPEG XL or AVIF wallpaper.
pub const DECODE_DEADLINE: std::time::Duration = std::time::Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Position {
    Center,
    Tile,
    Stretch,
    /// Scaled evenly to cover the screen, the overflow cropped on both sides.
    #[default]
    Fill,
    /// Scaled evenly to fit whole, centred on the desktop colour.
    Fit,
    /// Fill over the layout box of every screen spanning the picture, each showing its part
    /// ([`spanned`]); on one screen it is Fill.
    Span,
}

impl Position {
    pub fn parse(s: &str) -> Option<Position> {
        match s.to_ascii_lowercase().as_str() {
            "center" => Some(Position::Center),
            "tile" => Some(Position::Tile),
            "stretch" => Some(Position::Stretch),
            "fill" => Some(Position::Fill),
            "fit" => Some(Position::Fit),
            "span" => Some(Position::Span),
            _ => None,
        }
    }

    /// Sized to the screen in device pixels, so the draw scale does not apply.
    pub fn scales_to_screen(self) -> bool {
        !matches!(self, Position::Center | Position::Tile)
    }
}

/// The size a `sw` x `sh` picture takes scaled evenly to cover `w` x `h`.
pub fn cover_size(sw: u32, sh: u32, w: u32, h: u32) -> (u32, u32) {
    let k = (w as f32 / sw.max(1) as f32).max(h as f32 / sh.max(1) as f32);
    (
        ((sw as f32 * k).round() as u32).max(w),
        ((sh as f32 * k).round() as u32).max(h),
    )
}

/// `img` placed on a `w` x `h` canvas of `bg` by `position`, borrowing `img` when it already is the
/// result: an opaque picture stretched or filled to its own size. `scale` is the image's draw size
/// relative to its own for Center and Tile; the others ignore it.
pub fn composed(
    img: &Canvas,
    w: u32,
    h: u32,
    position: Position,
    bg: Color,
    scale: f32,
) -> Cow<'_, Canvas> {
    composed_known(img, w, h, position, bg, scale, None)
}

/// [`composed`] for an `img` already known to be opaque or not, which spares a stretched picture
/// the scan of its pixels.
pub fn composed_known(
    img: &Canvas,
    w: u32,
    h: u32,
    position: Position,
    bg: Color,
    scale: f32,
    known_opaque: Option<bool>,
) -> Cow<'_, Canvas> {
    let blank = || {
        let mut out = Canvas::new(w, h);
        out.fill_rect(out.bounds(), bg);
        out
    };
    if img.width == 0 || img.height == 0 || w == 0 || h == 0 {
        return Cow::Owned(blank());
    }
    let out = match position {
        Position::Stretch | Position::Fill | Position::Span => {
            let fitted = if (img.width, img.height, img.scale()) == (w, h, 1) {
                Cow::Borrowed(img)
            } else if position != Position::Stretch {
                // The middle of the picture in the screen's shape, scaled to the screen.
                let (sw, sh) = img.device_size();
                let (cw, ch) = crate::saver::fit_size(w, h, sw, sh);
                let (ox, oy) = ((sw - cw) / 2, (sh - ch) / 2);
                Cow::Owned(Canvas::resample_box_from(cw, ch, w, h, |x, y| {
                    img.pixels[((oy + y) * sw + ox + x) as usize]
                }))
            } else {
                Cow::Owned(img.resample_box(w, h))
            };
            // The colour never shows under an opaque picture.
            // A box resample keeps every alpha of an opaque picture at 0xFF.
            if known_opaque.map_or_else(|| opaque(&fitted), |o| o && fitted.scale() == 1) {
                return fitted;
            }
            let mut out = blank();
            out.blit_over(0, 0, &fitted);
            out
        }
        Position::Fit => {
            let (sw, sh) = img.device_size();
            let (fw, fh) = crate::saver::fit_size(sw, sh, w, h);
            let fitted =
                Canvas::resample_box_from(sw, sh, fw, fh, |x, y| img.pixels[(y * sw + x) as usize]);
            let mut out = blank();
            out.blit_over((w - fw) as i32 / 2, (h - fh) as i32 / 2, &fitted);
            out
        }
        Position::Center | Position::Tile => {
            let mut out = blank();
            let (sw, sh) = (
                ((img.width as f32 * scale).round() as u32).max(1),
                ((img.height as f32 * scale).round() as u32).max(1),
            );
            let scaled = if (sw, sh) == (img.width, img.height) {
                None
            } else {
                Some(img.resample_box(sw, sh))
            };
            let tile = scaled.as_ref().unwrap_or(img);
            if position == Position::Center {
                out.blit_over((w as i32 - sw as i32) / 2, (h as i32 - sh as i32) / 2, tile);
            } else {
                // One band of tiles across the width, then its rows copied down: every band blends over the same colour.
                let mut band = Canvas::new(w, sh.min(h));
                band.fill_rect(band.bounds(), bg);
                for x in (0..w).step_by(sw as usize) {
                    band.blit_over(x as i32, 0, tile);
                }
                let (w, bh) = (w as usize, band.height as usize);
                for (y, row) in out.pixels.chunks_exact_mut(w).enumerate() {
                    let src = y % bh * w;
                    row.copy_from_slice(&band.pixels[src..src + w]);
                }
            }
            out
        }
    };
    Cow::Owned(out)
}

/// The fractional source pixels of a `sw` x `sh` picture that show on `part` when it fills `whole`
/// evenly (Span, over layout boxes). Neighbouring parts share their edges; `whole` is Fill's crop.
pub fn span_crop(sw: u32, sh: u32, whole: Rect, part: Rect) -> RectF {
    let (ww, wh) = (whole.width.max(1), whole.height.max(1));
    let (cw, ch) = crate::saver::fit_size(ww as u32, wh as u32, sw, sh);
    let (ox, oy) = ((sw - cw) / 2, (sh - ch) / 2);
    let edge = |at: i32, from: i32, len: i32, c: u32, o: u32| {
        let k = f64::from(at - from) * f64::from(c) / f64::from(len);
        f64::from(o) + k.clamp(0.0, c.into())
    };
    RectF {
        left: edge(part.x, whole.x, ww, cw, ox),
        right: edge(part.right(), whole.x, ww, cw, ox),
        top: edge(part.y, whole.y, wh, ch, oy),
        bottom: edge(part.bottom(), whole.y, wh, ch, oy),
    }
}

/// `img` spanned over the layout box `whole` as `part` shows it in `w` x `h` device pixels, over
/// `bg` where translucent. A part that is the whole box is Fill.
pub fn spanned(img: &Canvas, w: u32, h: u32, whole: Rect, part: Rect, bg: Color) -> Canvas {
    if part == whole || img.width == 0 || img.height == 0 || w == 0 || h == 0 {
        return compose(img, w, h, Position::Fill, bg, 1.0);
    }
    let (sw, sh) = img.device_size();
    let c = span_crop(sw, sh, whole, part);
    let fitted =
        Canvas::resample_area_from(sw, sh, c, w, h, |x, y| img.pixels[(y * sw + x) as usize]);
    if opaque(&fitted) {
        return fitted;
    }
    let mut out = Canvas::new(w, h);
    out.fill_rect(out.bounds(), bg);
    out.blit_over(0, 0, &fitted);
    out
}

/// [`composed`] as an owned canvas.
pub fn compose(img: &Canvas, w: u32, h: u32, position: Position, bg: Color, scale: f32) -> Canvas {
    composed(img, w, h, position, bg, scale).into_owned()
}

fn opaque(c: &Canvas) -> bool {
    c.scale() == 1 && c.pixels.iter().all(|&p| p >> 24 == 0xFF)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raster::Rect;

    fn img() -> Canvas {
        let mut c = Canvas::new(4, 2);
        c.fill_rect(Rect::new(0, 0, 4, 2), Color::rgb(255, 0, 0));
        c
    }

    fn numbered() -> Canvas {
        let mut c = Canvas::new(11, 9);
        for (i, p) in c.pixels.iter_mut().enumerate() {
            *p = 0xFF00_0000 | (i as u32 * 2_000);
        }
        c
    }

    #[test]
    fn a_position_parses_in_any_case() {
        assert_eq!(Position::parse("Center"), Some(Position::Center));
        assert_eq!(Position::parse("tile"), Some(Position::Tile));
        assert_eq!(Position::parse("STRETCH"), Some(Position::Stretch));
        assert_eq!(Position::parse("Fill"), Some(Position::Fill));
        assert_eq!(Position::parse("fit"), Some(Position::Fit));
        assert_eq!(Position::parse("Span"), Some(Position::Span));
        assert_eq!(Position::parse("zoom"), None);
        assert_eq!(Position::default(), Position::Fill);
    }

    #[test]
    fn tile_repeats_a_translucent_picture_over_the_colour() {
        let bg = Color::rgb(0, 0, 255);
        let mut tile = numbered();
        tile.pixels[0] = 0x8040_0000;
        let t = compose(&tile, 25, 20, Position::Tile, bg, 1.0);
        let mut one = Canvas::new(11, 9);
        one.fill_rect(one.bounds(), bg);
        one.blit_over(0, 0, &tile);
        for y in 0..20 {
            for x in 0..25 {
                assert_eq!(
                    t.get(x, y),
                    one.get(x % 11, y % 9),
                    "tile pixel at ({x}, {y})"
                );
            }
        }
    }

    #[test]
    fn stretch_composes_an_opaque_picture_as_its_own_pixels_and_a_translucent_one_over_the_colour()
    {
        let bg = Color::rgb(0, 0, 255);
        let pic = numbered();
        assert_eq!(
            compose(&pic, 11, 9, Position::Stretch, bg, 1.0).pixels,
            pic.pixels,
            "an opaque picture at the screen's size"
        );
        let mut slow = Canvas::new(22, 18);
        slow.fill_rect(slow.bounds(), bg);
        slow.blit_over(0, 0, &pic.resample_box(22, 18));
        assert_eq!(
            compose(&pic, 22, 18, Position::Stretch, bg, 1.0).pixels,
            slow.pixels,
            "an opaque picture stretched"
        );
        let mut glassy = pic.clone();
        glassy.pixels[5] = 0x8040_0000;
        let mut over = Canvas::new(11, 9);
        over.fill_rect(over.bounds(), bg);
        over.blit_over(0, 0, &glassy);
        let c = compose(&glassy, 11, 9, Position::Stretch, bg, 1.0);
        assert_eq!(c.pixels, over.pixels, "a translucent picture");
        assert_eq!(c.get(5, 0), 0xFF40_007F, "half red over blue");
        assert!(matches!(
            composed(&pic, 11, 9, Position::Stretch, bg, 1.0),
            Cow::Borrowed(_)
        ));
        assert_eq!(
            composed(&glassy, 11, 9, Position::Stretch, bg, 1.0).pixels,
            over.pixels
        );
    }

    #[test]
    fn a_picture_known_opaque_or_not_is_not_scanned_again() {
        let bg = Color::rgb(0, 0, 255);
        let mut glassy = numbered();
        glassy.pixels[5] = 0x8040_0000;
        let known = |c, o| composed_known(c, 11, 9, Position::Stretch, bg, 1.0, Some(o));
        assert!(
            matches!(known(&glassy, true), Cow::Borrowed(_)),
            "taken as opaque on the word of the caller"
        );
        assert!(
            matches!(known(&numbered(), false), Cow::Owned(_)),
            "blended over the colour on the word of the caller"
        );
    }

    /// A `w` x `h` picture of red with a green column at x 0 and a white one at the last x.
    fn edged(w: u32, h: u32) -> Canvas {
        let mut c = Canvas::new(w, h);
        c.fill_rect(c.bounds(), Color::rgb(255, 0, 0));
        c.fill_rect(Rect::new(0, 0, 1, h as i32), Color::rgb(0, 255, 0));
        c.fill_rect(
            Rect::new(w as i32 - 1, 0, 1, h as i32),
            Color::rgb(255, 255, 255),
        );
        c
    }

    #[test]
    fn fill_covers_the_screen_evenly_and_crops_the_overflow_on_both_sides() {
        let bg = Color::rgb(0, 0, 255);
        let red = Color::rgb(255, 0, 0).argb();
        let portrait = compose(&numbered(), 20, 10, Position::Fill, bg, 1.0);
        let middle = numbered();
        // 11x9 covering 20x10 shows the middle 11x6 of the source, rows 1 to 6.
        assert_eq!(portrait.get(0, 0), middle.get(0, 1), "the top row is cut");
        assert_eq!(portrait.get(19, 9), middle.get(10, 6), "and the bottom");
        let wide = compose(&edged(40, 10), 10, 10, Position::Fill, bg, 1.0);
        assert!(
            (0..10).all(|y| (0..10).all(|x| wide.get(x, y) == red)),
            "the green and white sides are cropped, nothing of the colour shows"
        );
        let tall = compose(&edged(10, 40), 20, 10, Position::Fill, bg, 1.0);
        assert_eq!(
            tall.get(0, 5),
            Color::rgb(0, 255, 0).argb(),
            "the sides stay"
        );
        assert_eq!(tall.get(19, 5), Color::rgb(255, 255, 255).argb());
        assert_eq!(tall.get(10, 0), red);
        let same = edged(20, 10);
        assert!(
            matches!(
                composed(&same, 20, 10, Position::Fill, bg, 1.0),
                Cow::Borrowed(_)
            ),
            "a picture of the screen's size is its own fill"
        );
    }

    #[test]
    fn fit_shows_the_whole_picture_evenly_on_the_colour() {
        let bg = Color::rgb(0, 0, 255).argb();
        let red = Color::rgb(255, 0, 0).argb();
        let portrait = compose(
            &edged(10, 20),
            40,
            20,
            Position::Fit,
            Color::rgb(0, 0, 255),
            1.0,
        );
        // 10x20 fits 40x20 as 10x20, bands of 15 each side.
        assert_eq!(portrait.get(14, 10), bg, "left band");
        assert_eq!(portrait.get(15, 10), Color::rgb(0, 255, 0).argb());
        assert_eq!(portrait.get(20, 0), red);
        assert_eq!(portrait.get(24, 19), Color::rgb(255, 255, 255).argb());
        assert_eq!(portrait.get(25, 10), bg, "right band");
        let wide = compose(
            &edged(40, 10),
            80,
            80,
            Position::Fit,
            Color::rgb(0, 0, 255),
            1.0,
        );
        // 40x10 fits 80x80 as 80x20, bands of 30 above and below.
        assert_eq!(wide.get(40, 29), bg, "band above");
        assert_eq!(wide.get(40, 30), red);
        assert_eq!(
            wide.get(1, 40),
            Color::rgb(0, 255, 0).argb(),
            "the sides stay"
        );
        assert_eq!(wide.get(78, 49), Color::rgb(255, 255, 255).argb());
        assert_eq!(wide.get(40, 50), bg, "band below");
    }

    #[test]
    fn a_cover_reaches_both_sides_of_the_screen_evenly() {
        assert_eq!(cover_size(400, 800, 1920, 1080), (1920, 3840));
        assert_eq!(cover_size(4000, 3000, 1920, 1080), (1920, 1440));
        assert_eq!(cover_size(30, 20, 30, 20), (30, 20));
        assert_eq!(cover_size(11, 9, 20, 10), (20, 16));
    }

    /// Two 200x100 screens side by side, and the box they make.
    fn pair() -> (Rect, Rect, Rect) {
        let (l, r) = (Rect::new(0, 0, 200, 100), Rect::new(200, 0, 200, 100));
        (l, r, l.union(&r))
    }

    #[test]
    fn span_crops_each_screen_its_part_of_one_fill_over_the_layout() {
        let (l, r, whole) = pair();
        let at = |x, y, w, h| RectF::from(Rect::new(x, y, w, h));
        assert_eq!(span_crop(400, 100, whole, l), at(0, 0, 200, 100));
        assert_eq!(span_crop(400, 100, whole, r), at(200, 0, 200, 100));
        // 300x300 covering 400x100 keeps the middle 300x75, rows 112 to 186.
        assert_eq!(span_crop(300, 300, whole, l), at(0, 112, 150, 75));
        assert_eq!(span_crop(300, 300, whole, r), at(150, 112, 150, 75));
        assert_eq!(
            span_crop(300, 300, whole, whole),
            at(0, 112, 300, 75),
            "the whole box is Fill's crop"
        );
    }

    #[test]
    fn span_parts_share_their_edges_at_any_origin() {
        let parts = [
            Rect::new(-1000, 40, 333, 50),
            Rect::new(-667, 40, 334, 50),
            Rect::new(-333, 40, 333, 50),
        ];
        let whole = parts[0].union(&parts[2]);
        let crops = parts.map(|p| span_crop(997, 50, whole, p));
        assert_eq!(crops[0].left, 0.0);
        assert_eq!(crops[0].right, crops[1].left);
        assert_eq!(crops[1].right, crops[2].left);
        assert_eq!(crops[2].right, 997.0);
    }

    #[test]
    fn span_takes_a_screen_below_and_one_shorter_by_their_place_in_the_box() {
        // A 100x100 screen over a 200x50 one, centred: the box is 200x150.
        let top = Rect::new(50, 0, 100, 100);
        let low = Rect::new(0, 100, 200, 50);
        let whole = top.union(&low);
        assert_eq!(
            span_crop(400, 300, whole, top),
            RectF::from(Rect::new(100, 0, 200, 200))
        );
        assert_eq!(
            span_crop(400, 300, whole, low),
            RectF::from(Rect::new(0, 200, 400, 100))
        );
    }

    #[test]
    fn span_samples_each_part_at_its_own_scale() {
        let bg = Color::rgb(0, 0, 255);
        let (black, white) = (0xFF00_0000, 0xFFFF_FFFF);
        let mut pic = Canvas::new(40, 10);
        for (i, p) in pic.pixels.iter_mut().enumerate() {
            *p = if i % 2 == 0 { black } else { white };
        }
        let (l, r) = (Rect::new(0, 0, 10, 5), Rect::new(10, 0, 10, 5));
        let whole = l.union(&r);
        let left = spanned(&pic, 10, 5, whole, l, bg);
        let right = spanned(&pic, 20, 10, whole, r, bg);
        assert!(
            left.pixels.iter().all(|&p| p == 0xFF80_8080),
            "scale 1 halves the stripes into grey"
        );
        assert_eq!(
            (right.width, right.height),
            (20, 10),
            "scale 2's device pixels"
        );
        for (y, row) in right.pixels.chunks_exact(right.width as usize).enumerate() {
            assert_eq!(row, &pic.pixels[y * 40 + 20..y * 40 + 40], "row {y}");
        }
    }

    #[test]
    fn span_parts_meet_at_the_seam_as_one_upscale_of_the_box() {
        // Each of 25 columns its own colour, spread 40 times over a 1000x200 box cut at 333.
        let mut pic = Canvas::new(25, 5);
        for (i, p) in pic.pixels.iter_mut().enumerate() {
            *p = 0xFF00_0000 | (((i as u32 % 25) * 10) << 16);
        }
        let bg = Color::rgb(0, 0, 255);
        let (l, r) = (Rect::new(0, 0, 333, 200), Rect::new(333, 0, 667, 200));
        let whole = l.union(&r);
        let one = spanned(&pic, 1000, 200, whole, whole, bg);
        let left = spanned(&pic, 333, 200, whole, l, bg);
        let right = spanned(&pic, 667, 200, whole, r, bg);
        for y in [0, 199] {
            let row = |c: &Canvas| c.pixels[y * c.width as usize..][..c.width as usize].to_vec();
            assert_eq!([row(&left), row(&right)].concat(), row(&one), "row {y}");
        }
        let col = |n: u32| 0xFF00_0000 | ((n * 10) << 16);
        assert_eq!(left.get(332, 0), col(8), "column 8 left of the seam");
        assert_eq!(right.get(0, 0), col(8), "and right of it");
        assert_eq!(right.get(26, 0), col(8), "up to x = 359");
        assert_eq!(right.get(27, 0), col(9), "column 9 from x = 360");
    }

    #[test]
    fn span_over_one_screen_is_fill() {
        let bg = Color::rgb(0, 0, 255);
        let one = Rect::new(30, 0, 20, 10);
        assert_eq!(
            spanned(&numbered(), 20, 10, one, one, bg).pixels,
            compose(&numbered(), 20, 10, Position::Fill, bg, 1.0).pixels
        );
        assert_eq!(
            compose(&numbered(), 20, 10, Position::Span, bg, 1.0).pixels,
            compose(&numbered(), 20, 10, Position::Fill, bg, 1.0).pixels,
            "composed without a layout, Span fills the screen"
        );
    }

    #[test]
    fn span_shows_the_colour_under_a_translucent_picture() {
        let bg = Color::rgb(0, 0, 255);
        let mut glassy = Canvas::new(4, 2);
        glassy.pixels.fill(0x8040_0000);
        let (l, r) = (Rect::new(0, 0, 2, 2), Rect::new(2, 0, 2, 2));
        let c = spanned(&glassy, 2, 2, l.union(&r), r, bg);
        assert_eq!(c.get(0, 0), 0xFF40_007F, "half red over blue");
    }

    #[test]
    fn span_pins_two_screens_at_scale_1_and_2() {
        let bg = Color::rgb(0, 128, 128);
        let mut pic = Canvas::new(96, 30);
        for (i, p) in pic.pixels.iter_mut().enumerate() {
            let (x, y) = ((i % 96) as u32, (i / 96) as u32);
            *p = 0xFF00_0000 | ((x * 2) << 16) | ((y * 8) << 8) | (((x + y) % 7) * 36);
        }
        let (l, r) = (Rect::new(0, 0, 32, 24), Rect::new(32, 0, 32, 24));
        let whole = l.union(&r);
        let mut got = Vec::new();
        for scale in [1, 2] {
            let (w, h) = (32 * scale, 24 * scale);
            let left = spanned(&pic, w, h, whole, l, bg);
            let right = spanned(&pic, w, h, whole, r, bg);
            assert_ne!(left.pixels, right.pixels, "@{scale}: the parts differ");
            got.push((format!("left {scale}"), crate::pins::hash(&left)));
            got.push((format!("right {scale}"), crate::pins::hash(&right)));
        }
        crate::pins::check("wallpaper_span", &got);
    }

    #[test]
    fn positions_place_the_image() {
        let bg = Color::rgb(0, 0, 255);
        let red = Color::rgb(255, 0, 0).argb();
        let s = compose(&img(), 8, 8, Position::Stretch, bg, 1.0);
        assert_eq!(s.get(0, 0), red);
        assert_eq!(s.get(7, 7), red);
        let c = compose(&img(), 8, 8, Position::Center, bg, 1.0);
        assert_eq!(c.get(0, 0), bg.argb());
        assert_eq!(c.get(2, 3), red);
        assert_eq!(c.get(6, 3), bg.argb());
        let t = compose(&img(), 8, 8, Position::Tile, bg, 1.0);
        assert_eq!(t.get(7, 7), red);
        let half = compose(&img(), 8, 8, Position::Center, bg, 0.5);
        assert_eq!(half.get(3, 3), red);
        assert_eq!(half.get(2, 3), bg.argb());
    }
}
