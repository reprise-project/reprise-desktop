//! The picture: 0xAARRGGBB pixels with straight alpha. Every fully transparent pixel is
//! [`TRANSPARENT`], so a fill takes them as one colour.

use image::RgbaImage;
use repriseapp::picture::{self, Effect, Filter};
use reprisekit::raster::{Canvas, Rect};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bitmap {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
}

pub const WHITE: u32 = 0xFFFF_FFFF;
pub const BLACK: u32 = 0xFF00_0000;
pub const TRANSPARENT: u32 = 0x00FF_FFFF;

/// Straight alpha over straight alpha.
pub fn over(p: u32, under: u32) -> u32 {
    let a = p >> 24;
    match a {
        0xFF => return p,
        0 => return under,
        _ => {}
    }
    // Weights scaled by 255; their sum is the result's alpha times 255.
    let (wp, wu) = (a * 255, (under >> 24) * (255 - a));
    let out = wp + wu;
    let ch = |k: u32| (((p >> k) & 0xFF) * wp + ((under >> k) & 0xFF) * wu + out / 2) / out;
    ((out + 127) / 255) << 24 | ch(16) << 16 | ch(8) << 8 | ch(0)
}

/// `p` with one value for every fully transparent pixel.
fn normal(p: u32) -> u32 {
    if p >> 24 == 0 { TRANSPARENT } else { p }
}

/// The columns slant over the width the slanted rows grew to. In `i64`, so a steep angle cannot
/// wrap.
pub fn skewed_size(w: i32, h: i32, h_deg: i32, v_deg: i32) -> (i64, i64) {
    let grow = |side: i64, deg: i32| {
        (side as f64 * f64::from(deg).to_radians().tan().abs()).round() as i64
    };
    let w = i64::from(w) + grow(h.into(), h_deg);
    (w, i64::from(h) + grow(w, v_deg))
}

/// How far line `i` of `lines` moves when they slant by `deg`, all of them forward.
fn shift(i: i32, lines: i32, deg: i32) -> i32 {
    let tan = f64::from(deg).to_radians().tan();
    let from = if tan >= 0.0 { i } else { lines - 1 - i };
    (f64::from(from) * tan.abs()).round() as i32
}

impl Bitmap {
    pub fn new(w: i32, h: i32, fill: u32) -> Bitmap {
        let (w, h) = (w.max(1), h.max(1));
        Bitmap {
            w,
            h,
            px: vec![fill; w as usize * h as usize],
        }
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.w, self.h)
    }

    fn at(&self, x: i32, y: i32) -> Option<usize> {
        (x >= 0 && y >= 0 && x < self.w && y < self.h).then(|| (y * self.w + x) as usize)
    }

    pub fn get(&self, x: i32, y: i32) -> Option<u32> {
        self.at(x, y).map(|i| self.px[i])
    }

    /// Points off the picture are dropped.
    pub fn set(&mut self, x: i32, y: i32, c: u32) {
        if let Some(i) = self.at(x, y) {
            self.px[i] = c;
        }
    }

    pub fn plot(&mut self, pts: &[(i32, i32)], c: u32) {
        for &(x, y) in pts {
            self.set(x, y, c);
        }
    }

    pub fn fill_rect(&mut self, r: Rect, c: u32) {
        let r = r.intersect(&self.bounds());
        if r.is_empty() {
            return;
        }
        for y in r.y..r.bottom() {
            let row = (y * self.w) as usize;
            self.px[row + r.x as usize..row + r.right() as usize].fill(c);
        }
    }

    /// `outside` fills where `r` leaves the picture.
    pub fn copy(&self, r: Rect, outside: u32) -> Bitmap {
        let mut out = Bitmap::new(r.width, r.height, outside);
        let on = r.intersect(&self.bounds());
        out.put_rows((on.x - r.x, on.y - r.y), self, on);
        out
    }

    /// `part` of `src` with its top-left at `(x, y)`, all of it on both pictures.
    fn put_rows(&mut self, (x, y): (i32, i32), src: &Bitmap, part: Rect) {
        if part.is_empty() {
            return;
        }
        let width = part.width as usize;
        for row in 0..part.height {
            let from = ((part.y + row) * src.w + part.x) as usize;
            let to = ((y + row) * self.w + x) as usize;
            self.px[to..to + width].copy_from_slice(&src.px[from..from + width]);
        }
    }

    /// With [`over`].
    pub fn blend(&mut self, x: i32, y: i32, c: u32) {
        if let Some(d) = self.get(x, y) {
            self.set(x, y, over(c, d));
        }
    }

    /// `(x, y)` is the top-left; `skip` takes a pixel's index and colour.
    pub fn lay_over(&mut self, x: i32, y: i32, src: &Bitmap, skip: impl Fn(usize, u32) -> bool) {
        for sy in 0..src.h {
            for sx in 0..src.w {
                let i = (sy * src.w + sx) as usize;
                if !skip(i, src.px[i]) {
                    self.blend(x + sx, y + sy, src.px[i]);
                }
            }
        }
    }

    /// Puts `src` in place of the pixels under it, with its top-left at `(x, y)`.
    pub fn paste(&mut self, x: i32, y: i32, src: &Bitmap) {
        let on = Rect::new(x, y, src.w, src.h).intersect(&self.bounds());
        let part = Rect::new(on.x - x, on.y - y, on.width, on.height);
        self.put_rows((on.x, on.y), src, part);
    }

    /// 4-connected; returns the changed bounds, None when nothing changed.
    pub fn flood(&mut self, x: i32, y: i32, c: u32) -> Option<Rect> {
        let target = self.get(x, y)?;
        if target == c {
            return None;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (x, y, x, y);
        let mut stack = vec![(x, y)];
        while let Some((sx, sy)) = stack.pop() {
            if self.get(sx, sy) != Some(target) {
                continue;
            }
            let mut l = sx;
            while self.get(l - 1, sy) == Some(target) {
                l -= 1;
            }
            let mut r = sx;
            while self.get(r + 1, sy) == Some(target) {
                r += 1;
            }
            for px in l..=r {
                self.set(px, sy, c);
                for ny in [sy - 1, sy + 1] {
                    if self.get(px, ny) == Some(target) {
                        stack.push((px, ny));
                    }
                }
            }
            (x0, x1, y0, y1) = (x0.min(l), x1.max(r), y0.min(sy), y1.max(sy));
        }
        Some(Rect::new(x0, y0, x1 - x0 + 1, y1 - y0 + 1))
    }

    fn mapped(&self, w: i32, h: i32, from: impl Fn(i32, i32) -> (i32, i32)) -> Bitmap {
        let mut out = Bitmap::new(w, h, WHITE);
        for y in 0..h {
            for x in 0..w {
                let (sx, sy) = from(x, y);
                out.px[(y * w + x) as usize] = self.get(sx, sy).unwrap_or(WHITE);
            }
        }
        out
    }

    pub fn flipped_h(&self) -> Bitmap {
        self.mapped(self.w, self.h, |x, y| (self.w - 1 - x, y))
    }

    pub fn flipped_v(&self) -> Bitmap {
        self.mapped(self.w, self.h, |x, y| (x, self.h - 1 - y))
    }

    /// Turned clockwise by `quarters` right angles.
    pub fn rotated(&self, quarters: u32) -> Bitmap {
        let (w, h) = (self.w, self.h);
        match quarters % 4 {
            1 => self.mapped(h, w, |x, y| (y, h - 1 - x)),
            2 => self.mapped(w, h, |x, y| (w - 1 - x, h - 1 - y)),
            3 => self.mapped(h, w, |x, y| (w - 1 - y, x)),
            _ => self.clone(),
        }
    }

    pub fn resized(&self, w: i32, h: i32, filter: Filter) -> Bitmap {
        Bitmap::from_rgba(&picture::resize(
            &self.to_rgba(),
            w.max(1) as u32,
            h.max(1) as u32,
            filter,
        ))
    }

    /// Slants the rows right by `h_deg`, then the columns of that down by `v_deg`, so no two pixels
    /// land on one. Grown to hold the result; uncovered pixels are `bg`.
    pub fn skewed(&self, h_deg: i32, v_deg: i32, bg: u32) -> Bitmap {
        if h_deg != 0 && v_deg != 0 {
            return self.skewed(h_deg, 0, bg).skewed(0, v_deg, bg);
        }
        let (w, h) = skewed_size(self.w, self.h, h_deg, v_deg);
        let mut out = Bitmap::new(w as i32, h as i32, bg);
        for y in 0..self.h {
            let ox = shift(y, self.h, h_deg);
            for x in 0..self.w {
                let oy = shift(x, self.w, v_deg);
                out.set(x + ox, y + oy, self.px[(y * self.w + x) as usize]);
            }
        }
        out
    }

    pub fn with_effect(&self, effect: Effect) -> Bitmap {
        let mut rgba = self.to_rgba();
        effect.apply(&mut rgba);
        Bitmap::from_rgba(&rgba)
    }

    /// Opaque, so it shows on clear pixels too.
    pub fn invert_rect(&mut self, r: Rect) {
        let r = r.intersect(&self.bounds());
        if r.is_empty() {
            return;
        }
        for y in r.y..r.bottom() {
            let row = (y * self.w) as usize;
            for p in &mut self.px[row + r.x as usize..row + r.right() as usize] {
                *p = (*p ^ 0x00FF_FFFF) | 0xFF00_0000;
            }
        }
    }

    /// Kept at the top-left; new area is `bg`.
    pub fn with_size(&self, w: i32, h: i32, bg: u32) -> Bitmap {
        self.copy(Rect::new(0, 0, w.max(1), h.max(1)), bg)
    }

    /// The bounds of the pixels that differ from `other`, a picture the same size.
    pub fn differing(&self, other: &Bitmap) -> Option<Rect> {
        if (self.w, self.h) != (other.w, other.h) {
            return Some(self.bounds());
        }
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, -1, -1);
        for y in 0..self.h {
            let row = (y * self.w) as usize..((y + 1) * self.w) as usize;
            let (a, b) = (&self.px[row.clone()], &other.px[row]);
            if a == b {
                continue;
            }
            let first = a.iter().zip(b).position(|(p, q)| p != q).unwrap_or(0) as i32;
            let last = a.iter().zip(b).rposition(|(p, q)| p != q).unwrap_or(0) as i32;
            (x0, x1, y0, y1) = (x0.min(first), x1.max(last), y0.min(y), y1.max(y));
        }
        (x1 >= 0).then(|| Rect::new(x0, y0, x1 - x0 + 1, y1 - y0 + 1))
    }

    /// `c`'s premultiplied pixels, alpha kept.
    pub fn from_canvas(c: &Canvas) -> Bitmap {
        let px = c
            .pixels
            .iter()
            .map(|&p| {
                let a = p >> 24;
                if a == 0 {
                    return TRANSPARENT;
                }
                let ch = |k: u32| ((((p >> k) & 0xFF) * 255 + a / 2) / a).min(255) << k;
                a << 24 | ch(16) | ch(8) | ch(0)
            })
            .collect();
        Bitmap {
            w: c.width as i32,
            h: c.height as i32,
            px,
        }
    }

    pub fn to_rgba(&self) -> RgbaImage {
        let bytes = self
            .px
            .iter()
            .flat_map(|p| p.rotate_left(8).to_be_bytes())
            .collect();
        RgbaImage::from_raw(self.w as u32, self.h as u32, bytes).expect("w*h pixels")
    }

    pub fn from_rgba(img: &RgbaImage) -> Bitmap {
        Bitmap {
            w: img.width() as i32,
            h: img.height() as i32,
            px: img
                .pixels()
                .map(|p| normal(u32::from_be_bytes(p.0).rotate_right(8)))
                .collect(),
        }
    }

    pub fn opaque(&self) -> bool {
        self.px.iter().all(|p| p >> 24 == 0xFF)
    }

    pub fn to_rgb(&self) -> Vec<u8> {
        self.px
            .iter()
            .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8])
            .collect()
    }

    /// Over `under`, as premultiplied canvas pixels.
    pub fn on(&self, under: u32) -> Vec<u32> {
        self.px.iter().map(|&p| over(p, under)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: u32 = 0xFFFF_0000;

    fn from_rows(rows: &[&str]) -> Bitmap {
        let h = rows.len() as i32;
        let w = rows[0].len() as i32;
        let px = rows
            .iter()
            .flat_map(|r| r.chars().map(|c| if c == '#' { BLACK } else { WHITE }))
            .collect();
        Bitmap { w, h, px }
    }

    fn rows(b: &Bitmap) -> Vec<String> {
        (0..b.h)
            .map(|y| {
                (0..b.w)
                    .map(|x| match b.get(x, y) {
                        Some(BLACK) => '#',
                        Some(WHITE) => '.',
                        Some(R) => 'r',
                        _ => '?',
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn fill_and_invert_outside_the_bitmap_change_nothing() {
        let mut b = Bitmap::new(4, 4, WHITE);
        for r in [Rect::new(6, 0, 2, 4), Rect::new(0, 6, 4, 2)] {
            b.fill_rect(r, R);
            b.invert_rect(r);
        }
        assert_eq!(b, Bitmap::new(4, 4, WHITE));
    }

    #[test]
    fn copy_and_paste_past_every_side_keep_to_the_pictures() {
        let b = from_rows(&["#.", ".#"]);
        let big = b.copy(Rect::new(-1, -1, 4, 4), R);
        assert_eq!(rows(&big), ["rrrr", "r#.r", "r.#r", "rrrr"]);
        assert_eq!(rows(&b.copy(Rect::new(5, 0, 2, 1), R)), ["rr"]);
        let mut on = b.clone();
        on.paste(-1, -1, &big);
        assert_eq!(on, b);
        on.paste(1, 1, &big);
        assert_eq!(rows(&on), ["#.", ".r"]);
        on.paste(2, 0, &big);
        assert_eq!(rows(&on), ["#.", ".r"]);
    }

    #[test]
    fn flood_fills_the_enclosed_run_only() {
        let mut b = from_rows(&[".#...", "#.#..", ".#..."]);
        let r = b.flood(1, 1, R);
        assert_eq!(
            rows(&b),
            [".#...", "#r#..", ".#..."],
            "the fill does not leak through the corners"
        );
        assert_eq!(r, Some(Rect::new(1, 1, 1, 1)));
        assert_eq!(
            b.flood(1, 1, R),
            None,
            "filling a colour with itself changes nothing"
        );
    }

    #[test]
    fn flood_wraps_around_an_obstacle() {
        let mut b = from_rows(&["......", ".####.", ".#..#.", "......"]);
        b.flood(0, 0, R);
        assert_eq!(rows(&b), ["rrrrrr", "r####r", "r#rr#r", "rrrrrr"]);
    }

    #[test]
    fn flips_and_turns_move_each_pixel() {
        let b = from_rows(&["#..", "..."]);
        assert_eq!(rows(&b.flipped_h()), ["..#", "..."]);
        assert_eq!(rows(&b.flipped_v()), ["...", "#.."]);
        assert_eq!(rows(&b.rotated(1)), [".#", "..", ".."]);
        assert_eq!(rows(&b.rotated(2)), ["...", "..#"]);
        assert_eq!(rows(&b.rotated(3)), ["..", "..", "#."]);
    }

    #[test]
    fn resize_doubles_and_halves_by_nearest_pixel() {
        let b = from_rows(&["#.", ".#"]);
        assert_eq!(rows(&b.resized(4, 2, Filter::Nearest)), ["##..", "..##"]);
        let big = from_rows(&["##..", "##..", "..##", "..##"]);
        assert_eq!(rows(&big.resized(2, 2, Filter::Nearest)), ["#.", ".#"]);
    }

    #[test]
    fn a_skew_by_two_angles_keeps_every_pixel_without_holes() {
        let b = Bitmap::new(40, 30, R);
        for (h_deg, v_deg) in [(45, 45), (30, -30), (30, 30), (-45, 45)] {
            let out = b.skewed(h_deg, v_deg, WHITE);
            let size = (i64::from(out.w), i64::from(out.h));
            assert_eq!(size, skewed_size(40, 30, h_deg, v_deg));
            let kept = out.px.iter().filter(|&&p| p == R).count();
            assert_eq!(kept, 40 * 30, "{h_deg}, {v_deg}");
            let holes = (0..out.w).any(|x| {
                let column: Vec<u32> = (0..out.h).filter_map(|y| out.get(x, y)).collect();
                let runs = column.chunk_by(|a, b| a == b).filter(|r| r[0] == R);
                runs.count() > 1
            });
            assert!(!holes, "{h_deg}, {v_deg}");
        }
    }

    #[test]
    fn skew_shifts_rows_and_grows_the_sheet() {
        let b = from_rows(&["##", "##", "##"]);
        let s = b.skewed(45, 0, WHITE);
        assert_eq!(rows(&s), ["##...", ".##..", "..##."]);
    }

    #[test]
    fn invert_and_attributes_keep_the_corner() {
        let b = from_rows(&["#."]);
        let b = b.with_effect(Effect::Invert);
        assert_eq!(rows(&b), [".#"]);
        assert_eq!(rows(&b.with_size(3, 2, R)), [".#r", "rrr"]);
        assert_eq!(rows(&b.with_size(1, 1, R)), ["."]);
    }

    #[test]
    fn differing_bounds_the_changed_pixels() {
        let a = Bitmap::new(5, 5, WHITE);
        let mut b = a.clone();
        assert_eq!(a.differing(&b), None);
        b.set(1, 3, BLACK);
        b.set(3, 1, BLACK);
        assert_eq!(a.differing(&b), Some(Rect::new(1, 1, 3, 3)));
    }

    #[test]
    fn a_decoded_picture_keeps_its_alpha_straight() {
        let mut c = Canvas::new(4, 1);
        c.pixels = vec![0xFFFF_0000, 0, 0x8000_4080, 0x0012_3456];
        let b = Bitmap::from_canvas(&c);
        assert_eq!(b.px, [R, TRANSPARENT, 0x8000_80FF, TRANSPARENT]);
        assert_eq!(Bitmap::from_rgba(&b.to_rgba()), b, "RGBA round trips");
        assert!(!b.opaque() && Bitmap::new(2, 2, WHITE).opaque());
    }

    #[test]
    fn over_mixes_by_alpha_and_leaves_opaque_pixels() {
        assert_eq!(over(R, WHITE), R);
        assert_eq!(over(TRANSPARENT, 0xFF11_2233), 0xFF11_2233);
        assert_eq!(over(0x8000_0000, WHITE), 0xFF7F_7F7F);
        assert_eq!(
            over(0x8000_0000, TRANSPARENT),
            0x8000_0000,
            "no halo over clear"
        );
        assert_eq!(over(TRANSPARENT, 0x8011_2233), 0x8011_2233);
        assert_eq!(over(0x80FF_0000, 0x8000_00FF), 0xC0AA_0055);
    }

    #[test]
    fn a_fill_takes_every_clear_pixel_as_one_colour() {
        let mut c = Canvas::new(3, 1);
        c.pixels = vec![0, 0x0012_3456, 0xFF00_0000];
        let mut b = Bitmap::from_canvas(&c);
        assert_eq!(b.flood(0, 0, R), Some(Rect::new(0, 0, 2, 1)));
        assert_eq!(b.px, [R, R, BLACK]);
    }
}
