use super::{Canvas, Lcd, Rect, RectF, fade_px, grey_px, over_px, screen_px};
use crate::theme::Color;

/// Lifts a box edge computed a hair under a whole source px onto it; a real fractional edge misses
/// by far more.
const EDGE_SLACK: f64 = 1e-9;

/// The map that takes coverage as it is.
pub(crate) const LINEAR: [u8; 256] = {
    let mut t = [0; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = i as u8;
        i += 1;
    }
    t
};

impl Canvas {
    /// To `w` x `h` logical px at the same scale: down by box average, up by nearest neighbour. An
    /// empty source or target gives a transparent canvas.
    pub fn resample_box(&self, w: u32, h: u32) -> Canvas {
        if (w, h) == (self.width, self.height) {
            return self.clone();
        }
        let (sw, sh) = self.device_size();
        let s = self.scale as u32;
        let mut out = Canvas::resample_box_from(sw, sh, w * s, h * s, |x, y| {
            self.pixels[y as usize * sw as usize + x as usize]
        });
        (out.width, out.height, out.scale) = (w, h, self.scale);
        out
    }

    /// `px(x, y)` returns premultiplied ARGB, so a decoder resamples its own buffer without a
    /// full-size copy.
    pub fn resample_box_from(
        sw: u32,
        sh: u32,
        w: u32,
        h: u32,
        px: impl Fn(u32, u32) -> u32,
    ) -> Canvas {
        let all = Rect::new(0, 0, sw as i32, sh as i32);
        Canvas::resample_area_from(sw, sh, all.into(), w, h, px)
    }

    /// Over `from`, in fractional source px: areas cut side by side from one picture meet as one
    /// resample of both would.
    pub fn resample_area_from(
        sw: u32,
        sh: u32,
        from: RectF,
        w: u32,
        h: u32,
        px: impl Fn(u32, u32) -> u32,
    ) -> Canvas {
        let mut out = Canvas::new(w, h);
        if sw == 0 || sh == 0 || w == 0 || h == 0 {
            return out;
        }
        let boxes = |from: f64, to: f64, n: u32, s: u32| -> Vec<(u32, u32)> {
            // `to` itself, so an area ending where the next starts meets it there.
            let edge = |i: u32| match i == n {
                true => (to + EDGE_SLACK).floor(),
                false => (from + f64::from(i) * (to - from) / f64::from(n) + EDGE_SLACK).floor(),
            };
            (0..n)
                .map(|i| {
                    let a = (edge(i) as u32).min(s - 1);
                    let b = (edge(i + 1) as u32).clamp(a + 1, s);
                    (a, b)
                })
                .collect()
        };
        let xs = boxes(from.left, from.right, w, sw);
        let ys = boxes(from.top, from.bottom, h, sh);
        for (row, &(y0, y1)) in out.pixels.chunks_exact_mut(w as usize).zip(&ys) {
            for (o, &(x0, x1)) in row.iter_mut().zip(&xs) {
                if (x1 - x0, y1 - y0) == (1, 1) {
                    *o = px(x0, y0);
                    continue;
                }
                let (mut a, mut r, mut g, mut b) = (0u32, 0u32, 0u32, 0u32);
                for sy in y0..y1 {
                    for sx in x0..x1 {
                        let p = px(sx, sy);
                        a += (p >> 24) & 0xFF;
                        r += (p >> 16) & 0xFF;
                        g += (p >> 8) & 0xFF;
                        b += p & 0xFF;
                    }
                }
                let n = (y1 - y0) * (x1 - x0);
                let avg = |v: u32| (v + n / 2) / n;
                *o = avg(a) << 24 | avg(r) << 16 | avg(g) << 8 | avg(b);
            }
        }
        out
    }

    /// Source-over at logical (x, y), forcing the destination's alpha to 0xFF (opaque chrome).
    pub fn blit_canvas(&mut self, x: i32, y: i32, src: &Canvas) {
        let clip = self.area();
        self.blit_rows(x, y, src, clip, opaque_over);
    }

    /// `px(x, y)` gives premultiplied ARGB for each device px of `to` in the clip, the result
    /// opaque as [`Canvas::blit_canvas`]'s. A zoomed picture samples only what it covers.
    pub fn compose_device(&mut self, to: Rect, px: impl Fn(i32, i32) -> u32) {
        let to = to.intersect(&self.area().scaled(self.scale));
        let dw = self.device_size().0 as usize;
        for y in to.y..to.bottom() {
            let row = y as usize * dw;
            for x in to.x..to.right() {
                let s = px(x, y);
                if s >> 24 != 0 {
                    let d = &mut self.pixels[row + x as usize];
                    *d = opaque_over(s, *d);
                }
            }
        }
    }

    /// `src`'s device px, its (0, 0) at device px `(ox, oy)`, on those of `to` in the clip, over
    /// the opaque `under(x, y)`. An opaque row is copied, so `under` costs nothing there.
    pub fn compose_canvas(
        &mut self,
        to: Rect,
        src: &Canvas,
        (ox, oy): (i32, i32),
        under: impl Fn(i32, i32) -> u32,
    ) {
        let to = to.intersect(&self.area().scaled(self.scale));
        if to.is_empty() {
            return;
        }
        let (dw, sw) = (self.device_size().0 as usize, src.device_size().0 as usize);
        let n = to.width as usize;
        for y in to.y..to.bottom() {
            let d0 = y as usize * dw + to.x as usize;
            let s0 = (y - oy) as usize * sw + (to.x - ox) as usize;
            let (out, row) = (&mut self.pixels[d0..d0 + n], &src.pixels[s0..s0 + n]);
            if row.iter().fold(!0, |all, px| all & px) >> 24 == 0xFF {
                out.copy_from_slice(row);
                continue;
            }
            for ((d, &s), x) in out.iter_mut().zip(row).zip(to.x..) {
                *d = opaque_over(s, under(x, y));
            }
        }
    }

    /// [`Canvas::compose_device`] for colours that change only down `to`.
    pub fn compose_rows(&mut self, to: Rect, px: impl Fn(i32) -> u32) {
        let to = to.intersect(&self.area().scaled(self.scale));
        if to.is_empty() {
            return;
        }
        let dw = self.device_size().0 as usize;
        for y in to.y..to.bottom() {
            let row = y as usize * dw;
            let row = &mut self.pixels[row + to.x as usize..row + to.right() as usize];
            match px(y) {
                s if s >> 24 == 0xFF => row.fill(s),
                s if s >> 24 == 0 => {}
                s => row.iter_mut().for_each(|d| *d = opaque_over(s, *d)),
            }
        }
    }

    /// `blend(source, dest)` per device px with non-zero source alpha. A source at another scale is
    /// point-sampled.
    fn blit_rows(
        &mut self,
        x: i32,
        y: i32,
        src: &Canvas,
        clip: Rect,
        blend: impl Fn(u32, u32) -> u32,
    ) {
        // An edit or moving part drawn on a scratch canvas reports through its blit.
        if let Some(spot) = &src.spot {
            self.spot = Some(Box::new((**spot).clone().offset(x, y)));
        }
        if let Some(r) = src.told.as_ref().and_then(|t| t.caret) {
            self.report_caret(Rect::new(r.x + x, r.y + y, r.width, r.height));
        }
        if let Some(ask) = src.motion.as_ref().and_then(|m| m.asked.as_ref()) {
            for r in &ask.rects {
                self.ask_frame(ask.after, Rect::new(r.x + x, r.y + y, r.width, r.height));
            }
        }
        let dst = Rect::new(x, y, src.width as i32, src.height as i32)
            .intersect(&clip)
            .intersect(&self.area())
            .scaled(self.scale);
        if dst.is_empty() {
            return;
        }
        let (ds, ss) = (self.scale, src.scale);
        let (dw, sw) = (self.device_size().0 as usize, src.device_size().0 as usize);
        // The source's device column or row under device `p`, its origin at device `o`.
        let at = |p: i32, o: i32| ((p - o) * ss / ds) as usize;
        let (ox, oy) = (x * ds, y * ds);
        let n = dst.width as usize;
        for py in dst.y..dst.bottom() {
            let d0 = py as usize * dw + dst.x as usize;
            let s0 = at(py, oy) * sw;
            let drow = &mut self.pixels[d0..d0 + n];
            if ss == ds {
                let s0 = s0 + at(dst.x, ox);
                for (d, &s) in drow.iter_mut().zip(&src.pixels[s0..s0 + n]) {
                    if s >> 24 != 0 {
                        *d = blend(s, *d);
                    }
                }
            } else {
                for (d, px) in drow.iter_mut().zip(dst.x..) {
                    let s = src.pixels[s0 + at(px, ox)];
                    if s >> 24 != 0 {
                        *d = blend(s, *d);
                    }
                }
            }
        }
    }

    /// [`Canvas::blit_canvas`] for a translucent destination: composes alpha too.
    pub fn blit_over(&mut self, x: i32, y: i32, src: &Canvas) {
        let clip = self.area();
        self.blit_over_clipped(x, y, src, clip);
    }

    /// For an icon half scrolled out of a list's rows, say.
    pub fn blit_over_clipped(&mut self, x: i32, y: i32, src: &Canvas, clip: Rect) {
        self.blit_rows(x, y, src, clip, over_px);
    }

    /// Adds light without darkening: `d = s + d - s * d / 255` per premultiplied channel.
    pub fn blit_screen_clipped(&mut self, x: i32, y: i32, src: &Canvas, clip: Rect) {
        self.blit_rows(x, y, src, clip, screen_px);
    }

    /// `src` faded by `num / den` without a faded copy: a disabled icon drawn on every repaint.
    pub fn blit_over_faded(&mut self, x: i32, y: i32, src: &Canvas, num: u32, den: u32) {
        let clip = self.bounds();
        self.blit_rows(x, y, src, clip, |s, d| over_px(fade_px(s, num, den), d));
    }

    /// [`Canvas::blit_over_faded`] in greys: a disabled toolbar button's icon.
    pub fn blit_over_greyed(&mut self, x: i32, y: i32, src: &Canvas, num: u32, den: u32) {
        let clip = self.bounds();
        self.blit_rows(x, y, src, clip, |s, d| over_px(fade_px(grey_px(s), num, den), d));
    }

    /// `mask` is row-major coverage, `w * h` bytes (else a panic), laid from device px (x, y);
    /// `clip` is logical. Without `antialias` it is thresholded. Alpha rises with the coverage too,
    /// so clear px take partial ink.
    #[expect(clippy::too_many_arguments)]
    pub fn blit_mask(
        &mut self,
        x: i32,
        y: i32,
        w: usize,
        h: usize,
        mask: &[u8],
        color: Color,
        antialias: bool,
        clip: Rect,
    ) {
        assert!(
            mask.len() >= w * h,
            "blit_mask: {}x{} mask needs {} bytes, got {}",
            w,
            h,
            w * h,
            mask.len()
        );
        if antialias {
            return self.blit_mask_mapped(x, y, w, h, mask, color, &LINEAR, clip);
        }
        let solid = color.argb();
        self.mask_pixels(x, y, w, h, mask, clip, |d, cov| {
            if cov >= 0x60 {
                *d = solid;
            }
        });
    }

    /// [`Canvas::blit_mask`] with coverage read through `map` over px that have alpha; a clear px
    /// takes it as it is, for [`Canvas::ink_coverage`].
    #[expect(clippy::too_many_arguments)]
    pub fn blit_mask_mapped(
        &mut self,
        x: i32,
        y: i32,
        w: usize,
        h: usize,
        mask: &[u8],
        color: Color,
        map: &[u8; 256],
        clip: Rect,
    ) {
        assert!(
            mask.len() >= w * h,
            "blit_mask_mapped: {w}x{h} mask needs {} bytes, got {}",
            w * h,
            mask.len()
        );
        self.mask_pixels(x, y, w, h, mask, clip, |d, cov| {
            let dst = *d;
            let cov =
                if dst >> 24 == 0 { u32::from(cov) } else { u32::from(map[usize::from(cov)]) };
            let lerp =
                |dc: u32, s: u8| -> u32 { ((dc * (255 - cov) + s as u32 * cov) / 255) & 0xFF };
            let r = lerp((dst >> 16) & 0xFF, color.r);
            let g = lerp((dst >> 8) & 0xFF, color.g);
            let b = lerp(dst & 0xFF, color.b);
            let a = lerp(dst >> 24, 0xFF);
            *d = a << 24 | r << 16 | g << 8 | b;
        });
    }

    /// `plane` holds `w * h` px of red, green and blue coverage, which `lcd` lays across the px;
    /// `clip` is logical. The caller checks the px under it are opaque ([`Canvas::opaque_under`]).
    #[expect(clippy::too_many_arguments)]
    pub fn blit_mask_lcd(
        &mut self,
        x: i32,
        y: i32,
        w: usize,
        h: usize,
        plane: &[u8],
        lcd: Lcd,
        color: Color,
        map: &[u8; 256],
        clip: Rect,
    ) {
        assert!(
            plane.len() >= w * h * 3,
            "blit_mask_lcd: {w}x{h} plane needs {} bytes, got {}",
            w * h * 3,
            plane.len()
        );
        let dst = Rect::new(x, y, w as i32, h as i32).intersect(&self.device_area(clip));
        if dst.is_empty() {
            return;
        }
        let (ox, oy) = ((dst.x - x) as usize, (dst.y - y) as usize);
        let dw = self.device_size().0 as usize;
        let n = dst.width as usize;
        let lerp = |dc: u32, s: u8, cov: u8| -> u32 {
            let cov = u32::from(map[usize::from(cov)]);
            (dc * (255 - cov) + u32::from(s) * cov) / 255
        };
        for row in 0..dst.height as usize {
            let d0 = (dst.y as usize + row) * dw + dst.x as usize;
            let p0 = ((oy + row) * w + ox) * 3;
            let drow = &mut self.pixels[d0..d0 + n];
            for (d, c) in drow.iter_mut().zip(plane[p0..p0 + n * 3].as_chunks::<3>().0) {
                let (cr, cg, cb) = match lcd {
                    Lcd::Rgb => (c[0], c[1], c[2]),
                    Lcd::Bgr => (c[2], c[1], c[0]),
                };
                if (cr, cg, cb) == (0, 0, 0) {
                    continue;
                }
                let r = lerp((*d >> 16) & 0xFF, color.r, cr);
                let g = lerp((*d >> 8) & 0xFF, color.g, cg);
                let b = lerp(*d & 0xFF, color.b, cb);
                *d = 0xFF00_0000 | r << 16 | g << 8 | b;
            }
        }
    }

    /// `color` at `src`'s alpha, laid 1:1 from device px (x, y): a glyph drawn white, inked in any
    /// colour.
    pub fn blit_alpha(&mut self, x: i32, y: i32, src: &Canvas, color: Color) {
        let (w, h) = src.device_size();
        let mask: Vec<u8> = src.pixels.iter().map(|p| (p >> 24) as u8).collect();
        let clip = self.area();
        self.blit_mask(x, y, w as usize, h as usize, &mask, color, true, clip);
    }

    /// A colour glyph: premultiplied `src`, `w` x `h` device px, from device px (x, y) inside
    /// logical `clip`.
    pub fn blit_pixels_over(
        &mut self,
        x: i32,
        y: i32,
        w: usize,
        h: usize,
        src: &[u32],
        clip: Rect,
    ) {
        assert!(src.len() >= w * h, "blit_pixels_over: {w}x{h} pixels are short");
        let dst = Rect::new(x, y, w as i32, h as i32).intersect(&self.device_area(clip));
        if dst.is_empty() {
            return;
        }
        let (ox, oy) = ((dst.x - x) as usize, (dst.y - y) as usize);
        let dw = self.device_size().0 as usize;
        let n = dst.width as usize;
        for row in 0..dst.height as usize {
            let d0 = (dst.y as usize + row) * dw + dst.x as usize;
            let s0 = (oy + row) * w + ox;
            for (d, &s) in self.pixels[d0..d0 + n].iter_mut().zip(&src[s0..s0 + n]) {
                if s >> 24 != 0 {
                    *d = over_px(s, *d);
                }
            }
        }
    }

    /// Runs `f` on each device px of a `w` x `h` mask at device (x, y), inside logical `clip`, with
    /// coverage.
    #[expect(clippy::too_many_arguments)]
    fn mask_pixels(
        &mut self,
        x: i32,
        y: i32,
        w: usize,
        h: usize,
        mask: &[u8],
        clip: Rect,
        mut f: impl FnMut(&mut u32, u8),
    ) {
        let dst = Rect::new(x, y, w as i32, h as i32).intersect(&self.device_area(clip));
        if dst.is_empty() {
            return;
        }
        let (ox, oy) = ((dst.x - x) as usize, (dst.y - y) as usize);
        let dw = self.device_size().0 as usize;
        for row in 0..dst.height as usize {
            let d0 = (dst.y as usize + row) * dw + dst.x as usize;
            let m0 = (oy + row) * w + ox;
            let n = dst.width as usize;
            let (drow, mrow) = (&mut self.pixels[d0..d0 + n], &mask[m0..m0 + n]);
            for (d, &cov) in drow.iter_mut().zip(mrow) {
                if cov != 0 {
                    f(d, cov);
                }
            }
        }
    }
}

/// Premultiplied `s` over `d`, the result opaque.
fn opaque_over(s: u32, d: u32) -> u32 {
    let a = (s >> 24) & 0xFF;
    if a == 0xFF {
        return s;
    }
    let blend = |sc: u32, dc: u32| -> u32 { sc + dc * (255 - a) / 255 };
    let r = blend((s >> 16) & 0xFF, (d >> 16) & 0xFF);
    let g = blend((s >> 8) & 0xFF, (d >> 8) & 0xFF);
    let b = blend(s & 0xFF, d & 0xFF);
    0xFF00_0000 | r << 16 | g << 8 | b
}
