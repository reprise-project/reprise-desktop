use super::{Canvas, Lcd, Rect, RectF, fade_px, grey_px, over_px, screen_px};
use crate::theme::Color;

/// Lifts a box edge computed a hair under a whole source pixel onto it. An edge off a whole pixel
/// misses it by at least one over the width of the area it spans, far more than this.
const EDGE_SLACK: f64 = 1e-9;

impl Canvas {
    /// Resample to `w` x `h` logical pixels at the same scale: downscaling
    /// averages the covered source box, upscaling is nearest neighbour. An
    /// empty source or destination yields a transparent canvas.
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

    /// [`Canvas::resample_box`] over a `sw` x `sh` source read through
    /// `px(x, y)`, which returns premultiplied ARGB. A decoder resamples its
    /// own buffer this way without first copying it into a full-size canvas.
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

    /// [`Canvas::resample_box_from`] over `from`, in fractional source pixels: areas cut side by
    /// side from one picture meet as one resample of both would.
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
            // The far edge is `to` itself, so an area ending where the next starts meets it there.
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

    /// Composite premultiplied `src` onto this canvas at logical (x, y),
    /// source-over, forcing the destination alpha to 0xFF (the canvas is
    /// opaque chrome).
    pub fn blit_canvas(&mut self, x: i32, y: i32, src: &Canvas) {
        let clip = self.area();
        self.blit_rows(x, y, src, clip, opaque_over);
    }

    /// Paint device rect `to`, cut to the clip, with `px(x, y)` for each device pixel in it:
    /// premultiplied ARGB over what is there, the alpha forced opaque as [`Canvas::blit_canvas`]
    /// does. A zoomed picture samples only the pixels it covers this way.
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

    /// [`Canvas::compose_device`] in colours that change only down `to`: asks `px(y)` once a row.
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

    /// Compose `src` over this canvas at logical (x, y) inside `clip`:
    /// `blend(source, dest)` per device pixel with non-zero source alpha. A
    /// source at another scale is point-sampled.
    fn blit_rows(
        &mut self,
        x: i32,
        y: i32,
        src: &Canvas,
        clip: Rect,
        blend: impl Fn(u32, u32) -> u32,
    ) {
        // An edit drawn on a scratch canvas reports through its blit, and so does a moving part.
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
        // The source device column or row under device `p` of this canvas,
        // for a source whose origin sits at device `o`.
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

    /// Like `blit_canvas`, but composes the alpha channel too, for a
    /// translucent destination.
    pub fn blit_over(&mut self, x: i32, y: i32, src: &Canvas) {
        let clip = self.area();
        self.blit_over_clipped(x, y, src, clip);
    }

    /// `blit_over` with only the pixels inside `clip` touched: an icon
    /// half scrolled out of a list's rows, say.
    pub fn blit_over_clipped(&mut self, x: i32, y: i32, src: &Canvas, clip: Rect) {
        self.blit_rows(x, y, src, clip, over_px);
    }

    /// Screen `src` onto this canvas at logical (x, y) inside `clip`:
    /// `d = s + d - s * d / 255` per premultiplied channel, so light adds
    /// without darkening.
    pub fn blit_screen_clipped(&mut self, x: i32, y: i32, src: &Canvas, clip: Rect) {
        self.blit_rows(x, y, src, clip, screen_px);
    }

    /// `blit_over` of `src` faded by `num / den` as `fade` would, without
    /// the faded copy: a disabled icon drawn on every repaint.
    pub fn blit_over_faded(&mut self, x: i32, y: i32, src: &Canvas, num: u32, den: u32) {
        let clip = self.bounds();
        self.blit_rows(x, y, src, clip, |s, d| over_px(fade_px(s, num, den), d));
    }

    /// [`Canvas::blit_over_faded`] of `src` in greys: a disabled toolbar button's icon.
    pub fn blit_over_greyed(&mut self, x: i32, y: i32, src: &Canvas, num: u32, den: u32) {
        let clip = self.bounds();
        self.blit_rows(x, y, src, clip, |s, d| {
            over_px(fade_px(grey_px(s), num, den), d)
        });
    }

    /// Blend a coverage mask in `color` at device pixel (x, y); `clip` is
    /// logical. `mask` is row-major and must hold `w * h` bytes (panics
    /// otherwise). With `antialias` false the mask is thresholded. Each
    /// premultiplied channel, alpha included, moves toward the opaque ink by
    /// the coverage, rounded down, so a clear or translucent pixel takes
    /// partial ink. Alpha moves toward 255, so an opaque pixel stays opaque.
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
        let solid = color.argb();
        self.mask_pixels(x, y, w, h, mask, clip, |d, cov| {
            if !antialias {
                if cov >= 0x60 {
                    *d = solid;
                }
                return;
            }
            let dst = *d;
            let lerp = |dc: u32, s: u8| -> u32 {
                ((dc * (255 - cov as u32) + s as u32 * cov as u32) / 255) & 0xFF
            };
            let r = lerp((dst >> 16) & 0xFF, color.r);
            let g = lerp((dst >> 8) & 0xFF, color.g);
            let b = lerp(dst & 0xFF, color.b);
            let a = lerp(dst >> 24, 0xFF);
            *d = a << 24 | r << 16 | g << 8 | b;
        });
    }

    /// [`Canvas::blit_mask`]'s antialiased path with coverage read through `map` where the
    /// pixel under it has alpha. A clear pixel takes coverage as it is, so a mask drawn on a clear
    /// canvas ([`Canvas::ink_coverage`]) reads plain coverage.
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
            let cov = if dst >> 24 == 0 {
                u32::from(cov)
            } else {
                u32::from(map[usize::from(cov)])
            };
            let lerp =
                |dc: u32, s: u8| -> u32 { ((dc * (255 - cov) + s as u32 * cov) / 255) & 0xFF };
            let r = lerp((dst >> 16) & 0xFF, color.r);
            let g = lerp((dst >> 8) & 0xFF, color.g);
            let b = lerp(dst & 0xFF, color.b);
            let a = lerp(dst >> 24, 0xFF);
            *d = a << 24 | r << 16 | g << 8 | b;
        });
    }

    /// Blend a subpixel coverage plane in `color` at device pixel (x, y) onto opaque pixels;
    /// `clip` is logical. `plane` holds `w * h` pixels of three coverages in red, green, blue
    /// order, which `lcd` lays across the pixel. Each channel moves toward the ink by its
    /// coverage read through `map`, rounded down. The caller checks the pixels are opaque
    /// ([`Canvas::opaque_under`]).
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
            for (d, c) in drow
                .iter_mut()
                .zip(plane[p0..p0 + n * 3].as_chunks::<3>().0)
            {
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

    /// `color` at `src`'s alpha, `src`'s device pixels laid 1:1 from device pixel (x, y): a glyph
    /// drawn white at the output scale, inked in any colour.
    pub fn blit_alpha(&mut self, x: i32, y: i32, src: &Canvas, color: Color) {
        let (w, h) = src.device_size();
        let mask: Vec<u8> = src.pixels.iter().map(|p| (p >> 24) as u8).collect();
        let clip = self.area();
        self.blit_mask(x, y, w as usize, h as usize, &mask, color, true, clip);
    }

    /// Compose premultiplied `src`, `w` x `h` device pixels, over this canvas from device pixel
    /// (x, y) inside logical `clip`, alpha included: a colour glyph.
    pub fn blit_pixels_over(
        &mut self,
        x: i32,
        y: i32,
        w: usize,
        h: usize,
        src: &[u32],
        clip: Rect,
    ) {
        assert!(
            src.len() >= w * h,
            "blit_pixels_over: {w}x{h} pixels are short"
        );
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

    /// Run `f` on each device pixel under a `w` x `h` mask at device (x, y)
    /// inside logical `clip` whose coverage is non-zero.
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

/// Premultiplied `s` over `d` with the result opaque.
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
