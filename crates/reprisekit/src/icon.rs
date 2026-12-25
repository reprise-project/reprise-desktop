//! Window and theme icons: pixel conversion, box resampling, inking on dark grounds and the
//! stand-in glyph. Reading pixels out of buffers is the compositor's job.

use crate::raster::{Canvas, Rect};
use crate::theme::{Color, ColorScheme, Theme, contrast_of};
use rustc_hash::{FxHashMap, FxHashSet};
use std::cell::RefCell;
use std::ops::Deref;
use std::rc::Rc;

/// Logical; [`Theme::icon_size`] gives the output's.
pub const ICON_SIZE: i32 = 16;

/// The size we ask clients for: a box filter from 32 to 16 looks better than 16 scaled up, and 32
/// covers scale 2 exactly.
pub const PREFERRED_SOURCE: i32 = 32;

// From <libdrm/drm_fourcc.h>, little-endian byte order.
pub const DRM_FORMAT_ARGB8888: u32 = 0x3432_5241;
pub const DRM_FORMAT_XRGB8888: u32 = 0x3432_5258;
pub const DRM_FORMAT_XBGR8888: u32 = 0x3432_4258;
pub const DRM_FORMAT_ABGR8888: u32 = 0x3432_4241;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconSource {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
}

impl From<Canvas> for IconSource {
    fn from(c: Canvas) -> IconSource {
        IconSource { width: c.width, height: c.height, pixels: c.pixels }
    }
}

impl IconSource {
    /// `size` square, shape kept.
    pub fn to_canvas(&self, size: i32) -> Canvas {
        let size = size.max(1) as u32;
        let sw = self.width as usize;
        let (w, h) = fitted(self.width, self.height, size);
        let scaled = Canvas::resample_box_from(self.width, self.height, w, h, |x, y| {
            self.pixels[y as usize * sw + x as usize]
        });
        centred(scaled, size)
    }
}

/// `w`x`h` with its longer side at `side`, the other in proportion.
pub(crate) fn fitted(w: u32, h: u32, side: u32) -> (u32, u32) {
    if w >= h {
        (side, ((h * side + w / 2) / w.max(1)).max(1))
    } else {
        (((w * side + h / 2) / h).max(1), side)
    }
}

/// `c` in the middle of a clear `side` square.
pub(crate) fn centred(c: Canvas, side: u32) -> Canvas {
    if (c.width, c.height) == (side, side) {
        return c;
    }
    let mut out = Canvas::new(side, side);
    let (x, y) = ((side - c.width) / 2, (side - c.height) / 2);
    out.blit_over(x as i32, y as i32, &c);
    out
}

/// Whether edge `w` lies nearer [`PREFERRED_SOURCE`] than the best so far. Ties keep the earlier
/// one.
pub fn closer_to_target(w: i32, best: Option<i32>) -> bool {
    match best {
        None => true,
        Some(b) => (w - PREFERRED_SOURCE).abs() < (b - PREFERRED_SOURCE).abs(),
    }
}

/// Largest side a client's icon is kept at: the client picks the size, and the copy runs on the
/// main loop.
pub const MAX_CLIENT_ICON: usize = 512;

/// A `w`x`h` buffer of `stride` byte rows as premultiplied ARGB. Past [`MAX_CLIENT_ICON`] a side it
/// takes every n-th pixel of every n-th row, so a huge icon costs no more than the largest one
/// kept. A channel above its alpha clamps to the alpha, so the blits' sums stay within 255. None
/// for an unsupported format or a buffer too short for its dimensions.
pub fn convert(
    pixels: &[u8],
    w: usize,
    h: usize,
    stride: usize,
    format: u32,
) -> Option<IconSource> {
    if w == 0 || h == 0 {
        return None;
    }
    let (bgr, has_alpha) = match format {
        DRM_FORMAT_ARGB8888 => (false, true),
        DRM_FORMAT_XRGB8888 => (false, false),
        DRM_FORMAT_ABGR8888 => (true, true),
        DRM_FORMAT_XBGR8888 => (true, false),
        _ => return None,
    };
    if stride < w.checked_mul(4)? || pixels.len() < stride.checked_mul(h)? {
        return None;
    }
    let step = w.max(h).div_ceil(MAX_CLIENT_ICON);
    let (across, down) = (w.div_ceil(step), h.div_ceil(step));
    let mut out = Vec::with_capacity(across * down);
    for y in (0..h).step_by(step) {
        let row = &pixels[y * stride..];
        for x in (0..w).step_by(step) {
            let o = x * 4;
            let (b0, b1, b2, b3) = (row[o], row[o + 1], row[o + 2], row[o + 3]);
            let a = if has_alpha { b3 } else { 0xFF };
            let (r, g, b) = if bgr { (b0, b1, b2) } else { (b2, b1, b0) };
            let (r, g, b) = (r.min(a), g.min(a), b.min(a));
            out.push((a as u32) << 24 | (r as u32) << 16 | (g as u32) << 8 | b as u32);
        }
    }
    Some(IconSource { width: across as u32, height: down as u32, pixels: out })
}

/// `_NET_WM_ICON` pixels are straight-alpha, native-endian ARGB.
pub fn premultiply(argb: u32) -> u32 {
    let a = (argb >> 24) & 0xFF;
    let r = (argb >> 16) & 0xFF;
    let g = (argb >> 8) & 0xFF;
    let b = argb & 0xFF;
    let mul = |c: u32| (c * a + 127) / 255;
    (a << 24) | (mul(r) << 16) | (mul(g) << 8) | mul(b)
}

/// A tray icon and its badge (a StatusNotifierItem's overlay), kept apart so the bar inks a
/// symbolic icon before the badge goes on in its own colours.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayIcon {
    pub icon: Canvas,
    pub badge: Option<Canvas>,
}

impl From<Canvas> for TrayIcon {
    fn from(icon: Canvas) -> TrayIcon {
        TrayIcon { icon, badge: None }
    }
}

impl From<Canvas> for std::sync::Arc<TrayIcon> {
    fn from(icon: Canvas) -> std::sync::Arc<TrayIcon> {
        std::sync::Arc::new(icon.into())
    }
}

/// Below this alpha premultiplied channels round too coarsely to tell a grey from a hue.
const SYMBOLIC_MIN_ALPHA: u32 = 0x40;
/// How far apart (0..255) the greys of a symbolic icon may be.
const SYMBOLIC_SPREAD: u32 = 24;

/// Whether every pixel with real coverage is the same grey, within [`SYMBOLIC_SPREAD`].
pub fn is_symbolic(icon: &Canvas) -> bool {
    symbolic_grey(icon).is_some()
}

/// 0..255; None when `icon` is not symbolic.
fn symbolic_grey(icon: &Canvas) -> Option<u32> {
    let mut range = (u32::MAX, 0);
    for &p in &icon.pixels {
        let a = p >> 24;
        if a < SYMBOLIC_MIN_ALPHA {
            continue;
        }
        let [r, g, b] = [16, 8, 0].map(|sh| ((p >> sh) & 0xFF) * 255 / a);
        let (lo, hi) = (r.min(g).min(b), r.max(g).max(b));
        if hi - lo > SYMBOLIC_SPREAD {
            return None;
        }
        range = (range.0.min(lo), range.1.max(hi));
    }
    (range.0 != u32::MAX && range.1 - range.0 <= SYMBOLIC_SPREAD).then(|| (range.0 + range.1) / 2)
}

/// How far apart (0..255) the channels of a pixel [`inked_greys`] counts as grey may be.
const GREY_SPREAD: u32 = 24;
/// The share of the coverage, of 255, that must be grey for [`inked_greys`].
const GREY_SHARE: u32 = 128;
/// Degrees a mark pixel's hue may lie from the mark's mean.
const MARK_HUES: f64 = 30.0;
/// A fainter edge's premultiplied channels round to an arbitrary hue.
const MARK_MIN_ALPHA: u32 = SYMBOLIC_MIN_ALPHA;

/// The saturation-weighted mean of `icon`'s saturated, mostly opaque pixels. None for a grey icon,
/// which lights a spot without a hue.
pub fn dominant_colour(icon: &Canvas) -> Option<Color> {
    let (mut sum, mut weight) = ([0.0f32; 3], 0.0f32);
    for &px in &icon.pixels {
        let a = px >> 24;
        if a < 200 {
            continue;
        }
        let rgb = [16, 8, 0].map(|sh| (((px >> sh) & 0xFF) * 255) as f32 / a as f32);
        let hi = rgb[0].max(rgb[1]).max(rgb[2]);
        let lo = rgb[0].min(rgb[1]).min(rgb[2]);
        if hi <= 0.0 || (hi - lo) / hi < 0.25 {
            continue;
        }
        let sat = (hi - lo) / hi;
        for (s, v) in sum.iter_mut().zip(rgb) {
            *s += v * sat;
        }
        weight += sat;
    }
    let ch = |i: usize| (sum[i] / weight).round().min(255.0) as u8;
    (weight > 0.0).then(|| Color::rgb(ch(0), ch(1), ch(2)))
}

/// [`inked`] for the greys of an icon at least half grey, apart from a mark of one hue (a red
/// slash, say) that keeps its colour; None for a colourful icon.
pub fn inked_greys(icon: &Canvas, ink: Color) -> Option<Canvas> {
    let grey = |p: u32| {
        let a = p >> 24;
        let [r, g, b] = [(p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF];
        a != 0 && (r.max(g).max(b) - r.min(g).min(b)) * 255 <= GREY_SPREAD * a
    };
    let marks = || (icon.pixels.iter()).filter(|&&p| p >> 24 >= MARK_MIN_ALPHA && !grey(p));
    let (all, greys) = (icon.pixels.iter()).fold((0u64, 0u64), |(all, greys), &p| {
        let a = u64::from(p >> 24);
        (all + a, greys + if grey(p) { a } else { 0 })
    });
    if all == 0 || greys * 255 < all * u64::from(GREY_SHARE) {
        return None;
    }
    let (x, y) = marks().fold((0.0, 0.0), |(x, y), &p| {
        let (h, a) = (hue(p).to_radians(), f64::from(p >> 24));
        (x + a * h.cos(), y + a * h.sin())
    });
    let mean = y.atan2(x).to_degrees();
    let off = |p: u32| (hue(p) - mean).rem_euclid(360.0);
    if marks().any(|&p| off(p).min(360.0 - off(p)) > MARK_HUES) {
        return None;
    }
    let mut out = icon.clone();
    for p in &mut out.pixels {
        if grey(*p) {
            *p = premultiply((*p & 0xFF00_0000) | (ink.argb() & 0x00FF_FFFF));
        }
    }
    Some(out)
}

/// Degrees; 0 for a grey.
fn hue(p: u32) -> f64 {
    let [r, g, b] = [16, 8, 0].map(|s| f64::from((p >> s) & 0xFF));
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    let d = hi - lo;
    let h = match () {
        _ if d == 0.0 => 0.0,
        _ if hi == r => (g - b) / d,
        _ if hi == g => 2.0 + (b - r) / d,
        _ => 4.0 + (r - g) / d,
    };
    (60.0 * h).rem_euclid(360.0)
}

pub fn inked(icon: &Canvas, ink: Color) -> Canvas {
    let mut out = icon.clone();
    for p in &mut out.pixels {
        *p = premultiply((*p & 0xFF00_0000) | (ink.argb() & 0x00FF_FFFF));
    }
    out
}

/// The most luminance of a dark ground, under a light scheme's mid-tone face.
const DARK_GROUND: f64 = 0.18;
/// A symbolic icon's grey under this contrast is inked.
const SYMBOLIC_MIN_CONTRAST: f64 = 3.0;
/// The least contrast at which an outline pixel reads on the ground.
const EDGE_MIN_CONTRAST: f64 = 2.0;
/// An icon gets a halo when less than this share of its outline (of 255) reads.
const EDGE_MIN_SHARE: u32 = 128;
/// The halo's way from the ground toward the ink, of 255.
const HALO_MIX: u8 = 0x99;

pub enum Grounded<'a> {
    Kept(&'a Canvas),
    Drawn(Rc<Canvas>),
}

impl Deref for Grounded<'_> {
    type Target = Canvas;
    fn deref(&self) -> &Canvas {
        match self {
            Grounded::Kept(icon) => icon,
            Grounded::Drawn(icon) => icon,
        }
    }
}

/// `icon` on a `ground` with labels in `ink`, at `s` device px per design px. On a dark ground a
/// symbolic icon too dark to read is drawn in `ink`, and one whose outline vanishes gets a halo one
/// design px wide. The outcome is kept per thread.
pub fn on_ground(icon: &Canvas, ground: Color, ink: Color, s: i32) -> Grounded<'_> {
    if ground.luminance() > DARK_GROUND {
        return Grounded::Kept(icon);
    }
    let key = (icon.pixels.as_ptr() as usize, ground, ink, s);
    let drawn = GROUNDED
        .with_borrow_mut(|kept| kept.get_or_insert(key, icon, || recoloured(icon, ground, ink, s)));
    match drawn {
        Some(drawn) => Grounded::Drawn(drawn),
        None => Grounded::Kept(icon),
    }
}

/// [`on_ground`] over the colour under the icon's middle on `canvas`; unchanged where that pixel is
/// not opaque, as on a glass caption. `s` is the paint's scale.
pub fn on_canvas<'a>(
    icon: &'a Canvas,
    canvas: &Canvas,
    at: (i32, i32),
    ink: Color,
    s: i32,
) -> Grounded<'a> {
    match ground_under(icon, canvas, at) {
        Some(ground) => on_ground(icon, ground, ink, s.max(1) * icon.scale()),
        None => Grounded::Kept(icon),
    }
}

/// For an icon built for this one draw, whose outcome is not worth keeping.
pub fn on_canvas_once<'a>(
    icon: &'a Canvas,
    canvas: &Canvas,
    at: (i32, i32),
    ink: Color,
    s: i32,
) -> Grounded<'a> {
    match ground_under(icon, canvas, at) {
        Some(ground) => on_ground_once(icon, ground, ink, s.max(1) * icon.scale()),
        None => Grounded::Kept(icon),
    }
}

/// None where the pixel under the icon's middle is not opaque.
fn ground_under(icon: &Canvas, canvas: &Canvas, (x, y): (i32, i32)) -> Option<Color> {
    let p = canvas.get(x + icon.width as i32 / 2, y + icon.height as i32 / 2);
    (p >> 24 == 0xFF).then(|| Color::rgb((p >> 16) as u8, (p >> 8) as u8, p as u8))
}

/// For an icon built for this one draw, whose outcome is not worth keeping.
pub fn on_ground_once(icon: &Canvas, ground: Color, ink: Color, s: i32) -> Grounded<'_> {
    if ground.luminance() > DARK_GROUND {
        return Grounded::Kept(icon);
    }
    match recoloured(icon, ground, ink, s) {
        Some(drawn) => Grounded::Drawn(Rc::new(drawn)),
        None => Grounded::Kept(icon),
    }
}

/// None when `icon` draws unchanged.
fn recoloured(icon: &Canvas, ground: Color, ink: Color, s: i32) -> Option<Canvas> {
    #[cfg(test)]
    tests::SCANS.with(|n| n.set(n.get() + 1));
    if let Some(grey) = symbolic_grey(icon) {
        let grey = grey as u8;
        return (Color::rgb(grey, grey, grey).contrast(ground) < SYMBOLIC_MIN_CONTRAST)
            .then(|| inked(icon, ink));
    }
    let (w, h) = device_size(icon);
    (outline_share(icon, w, h, ground) < EDGE_MIN_SHARE)
        .then(|| haloed(icon, w, h, ground.toward(ink, HALO_MIX), s.max(1) as usize))
}

/// Bytes a generation of [`GroundedIcons`] holds, while no icon it dropped is asked for again.
const GROUNDED_BYTES: usize = 16 << 20;
/// Bytes a generation grows to when dropped icons are asked for again.
const GROUNDED_MAX_BYTES: usize = 64 << 20;

thread_local! {
    static GROUNDED: RefCell<GroundedIcons> =
        RefCell::new(GroundedIcons::new(GROUNDED_BYTES, GROUNDED_MAX_BYTES));
}

type GroundedKey = (usize, Color, Color, i32);

/// [`on_ground`]'s outcomes, keyed by the icon's pixel buffer and checked against a copy of its
/// pixels, so a buffer that is reused or repainted in place is looked at afresh.
///
/// Two generations keep what the last repaint drew: a hit in the old one moves to the young one,
/// which becomes the old one past `cap`. An icon asked for after a rotation dropped it means a
/// repaint draws more than a generation holds, so `cap` grows, up to `max`, until a generation asks
/// for none.
struct GroundedIcons {
    young: FxHashMap<GroundedKey, GroundedIcon>,
    old: FxHashMap<GroundedKey, GroundedIcon>,
    dropped: FxHashSet<GroundedKey>,
    young_bytes: usize,
    cap: usize,
    base: usize,
    max: usize,
    grew: bool,
}

struct GroundedIcon {
    size: (u32, u32, i32),
    pixels: Box<[u32]>,
    drawn: Option<Rc<Canvas>>,
}

impl GroundedIcon {
    fn of(icon: &Canvas) -> (u32, u32, i32) {
        (icon.width, icon.height, icon.scale())
    }

    fn holds(&self, icon: &Canvas) -> bool {
        self.size == Self::of(icon) && *self.pixels == *icon.pixels
    }

    fn bytes(&self) -> usize {
        4 * (self.pixels.len() + self.drawn.as_ref().map_or(0, |d| d.pixels.len()))
    }
}

impl GroundedIcons {
    fn new(base: usize, max: usize) -> Self {
        Self {
            young: FxHashMap::default(),
            old: FxHashMap::default(),
            dropped: FxHashSet::default(),
            young_bytes: 0,
            cap: base,
            base,
            max,
            grew: false,
        }
    }

    fn get_or_insert(
        &mut self,
        key: GroundedKey,
        icon: &Canvas,
        draw: impl FnOnce() -> Option<Canvas>,
    ) -> Option<Rc<Canvas>> {
        if let Some(kept) = self.young.get(&key)
            && kept.holds(icon)
        {
            return kept.drawn.clone();
        }
        let kept = match self.old.remove(&key) {
            Some(kept) if kept.holds(icon) => kept,
            _ => {
                let fresh = GroundedIcon {
                    size: GroundedIcon::of(icon),
                    pixels: icon.pixels.as_slice().into(),
                    drawn: draw().map(Rc::new),
                };
                if self.dropped.remove(&key) {
                    self.cap = (self.cap + 2 * fresh.bytes()).min(self.max);
                    self.grew = true;
                }
                fresh
            }
        };
        let drawn = kept.drawn.clone();
        self.young_bytes += kept.bytes();
        if let Some(stale) = self.young.insert(key, kept) {
            self.young_bytes -= stale.bytes();
        }
        if self.young_bytes > self.cap {
            let old = std::mem::replace(&mut self.old, std::mem::take(&mut self.young));
            self.dropped = old.into_keys().collect();
            self.young_bytes = 0;
            if !std::mem::take(&mut self.grew) {
                self.cap = self.base;
            }
        }
        drawn
    }
}

fn device_size(icon: &Canvas) -> (usize, usize) {
    let s = icon.scale().max(1) as usize;
    (icon.width as usize * s, icon.height as usize * s)
}

/// How many of `icon`'s outline pixels (mostly covered, beside a clear one) read on `ground`, of
/// 255; 255 without an outline.
fn outline_share(icon: &Canvas, w: usize, h: usize, ground: Color) -> u32 {
    let alpha = |x: isize, y: isize| -> u32 {
        if x < 0 || y < 0 || x >= w as isize || y >= h as isize {
            0
        } else {
            icon.pixels[y as usize * w + x as usize] >> 24
        }
    };
    let ground_lum = ground.luminance();
    let (mut edge, mut seen) = (0u32, 0u32);
    for y in 0..h {
        for x in 0..w {
            let p = icon.pixels[y * w + x];
            let a = p >> 24;
            if a < 0x80 {
                continue;
            }
            let (xi, yi) = (x as isize, y as isize);
            let clear = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                .iter()
                .any(|(dx, dy)| alpha(xi + dx, yi + dy) < 0x40);
            if !clear {
                continue;
            }
            edge += 1;
            let over = |sh: u32, g: u8| {
                let c = (p >> sh) & 0xFF;
                (c + u32::from(g) * (255 - a) / 255).min(255) as u8
            };
            let shown = Color::rgb(over(16, ground.r), over(8, ground.g), over(0, ground.b));
            if contrast_of(shown.luminance(), ground_lum) >= EDGE_MIN_CONTRAST {
                seen += 1;
            }
        }
    }
    (seen * 255).checked_div(edge).unwrap_or(255)
}

/// `icon` over a `halo`-coloured copy of its shape grown by `r` px.
fn haloed(icon: &Canvas, w: usize, h: usize, halo: Color, r: usize) -> Canvas {
    let mut out = icon.clone();
    let rgb = halo.argb() & 0x00FF_FFFF;
    for y in 0..h {
        for x in 0..w {
            let mut a = 0;
            for ny in y.saturating_sub(r)..(y + r + 1).min(h) {
                for nx in x.saturating_sub(r)..(x + r + 1).min(w) {
                    a = a.max(icon.pixels[ny * w + nx] >> 24);
                }
            }
            let under = premultiply(a << 24 | rgb);
            let p = icon.pixels[y * w + x];
            let pa = p >> 24;
            let mix = |sh: u32| {
                let top = (p >> sh) & 0xFF;
                let bottom = (under >> sh) & 0xFF;
                (top + bottom * (255 - pa) / 255).min(255)
            };
            out.pixels[y * w + x] = mix(24) << 24 | mix(16) << 16 | mix(8) << 8 | mix(0);
        }
    }
    out
}

/// The window glyph for a client without an icon: a 16 px design scaled by nearest neighbour, so
/// its pixel art stays crisp.
pub fn fallback(theme: &Theme, size: i32) -> Canvas {
    fallback_in(&theme.colors, size)
}

/// [`fallback`] on the look's own chrome (taskbar, caption, Alt+Tab panel), which may keep a scheme
/// of its own ([`crate::style::Style::chrome_colors`]).
pub fn chrome_fallback(theme: &Theme, size: i32) -> Canvas {
    let cs = theme.look.style().and_then(|s| s.chrome_colors.as_ref());
    fallback_in(cs.unwrap_or(&theme.colors), size)
}

fn fallback_in(cs: &ColorScheme, size: i32) -> Canvas {
    let mut c = Canvas::new(ICON_SIZE as u32, ICON_SIZE as u32);
    let bounds = c.bounds();
    c.fill_rect(bounds, cs.button_dk_shadow);
    c.fill_rect(bounds.inset(1), cs.button_face);
    c.fill_rect(bounds.inset(2), cs.window);
    c.fill_rect(Rect::new(2, 2, 12, 3), cs.active_title);
    if size == ICON_SIZE {
        return c;
    }
    let size = size.max(1) as u32;
    c.resample_box(size, size)
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    pub(crate) const GLYPH_GREY: Color = Color::rgb(0x2E, 0x34, 0x36);

    /// A [`GLYPH_GREY`] square `px` device px a side with a clear border.
    pub(crate) fn dark_glyph(px: i32, scale: i32) -> Canvas {
        let side = (px / scale).max(1);
        let mut c = Canvas::with_scale(side as u32, side as u32, scale);
        let m = side / 8;
        c.fill_rect(Rect::new(m, m, side - 2 * m, side - 2 * m), GLYPH_GREY);
        c
    }

    /// A disc with a slightly lighter rim, every pixel too dark to read on a dark ground.
    pub(crate) fn dark_knob() -> Canvas {
        let mut c = Canvas::new(16, 16);
        for y in 0..16i32 {
            for x in 0..16i32 {
                let d = (x * 2 - 15).pow(2) + (y * 2 - 15).pow(2);
                if d <= 144 {
                    let shade = if d > 100 {
                        Color::rgb(0x3A, 0x40, 0x54)
                    } else {
                        Color::rgb(0x28, 0x30, 0x48)
                    };
                    c.put(x, y, shade);
                }
            }
        }
        c
    }

    /// Of a 16 px icon's 256 ([`readable_pixels`], [`haloed_pixels`]): enough to trace its shape.
    pub(crate) const READABLE_ICON_PIXELS: usize = 24;

    /// Device pixels of `after` at 3:1 or more against `before`.
    pub(crate) fn readable_pixels(before: &Canvas, after: &Canvas) -> usize {
        let colour = |p: u32| Color::rgb((p >> 16) as u8, (p >> 8) as u8, p as u8);
        (before.pixels.iter().zip(&after.pixels))
            .filter(|&(a, b)| colour(*b).contrast(colour(*a)) >= 3.0)
            .count()
    }

    /// Device pixels of `after` lighter than `before` by at least the outline contrast.
    pub(crate) fn haloed_pixels(before: &Canvas, after: &Canvas) -> usize {
        let colour = |p: u32| Color::rgb((p >> 16) as u8, (p >> 8) as u8, p as u8);
        (before.pixels.iter().zip(&after.pixels))
            .map(|(a, b)| (colour(*a), colour(*b)))
            .filter(|(a, b)| b.luminance() > a.luminance() && b.contrast(*a) >= EDGE_MIN_CONTRAST)
            .count()
    }

    pub(crate) fn dark_themes() -> [(&'static str, crate::theme::Theme); 3] {
        use crate::interface::Interface;
        let dark = crate::glass::Settings { mode: crate::glass::Mode::Dark, ..Default::default() };
        [
            ("blue dark", crate::interfaces::blue_theme_in(crate::blue::Variant::Blue, true)),
            (
                "glass dark",
                crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &dark),
            ),
            (
                "hc black",
                crate::theme::Theme {
                    colors: crate::schemes::scheme("High Contrast Black").unwrap(),
                    ..Default::default()
                },
            ),
        ]
    }

    /// The hash of what `drawn` makes of a [`dark_glyph`], once it is shown to read at 3:1.
    pub(crate) fn dark_glyph_hash(
        what: &str,
        px: i32,
        scale: i32,
        drawn: impl Fn(Canvas) -> Canvas,
    ) -> u64 {
        let side = (px / scale).max(1) as u32;
        let before = drawn(Canvas::with_scale(side, side, scale));
        let after = drawn(dark_glyph(px, scale));
        let k = drawn_contrast(&before, &after);
        assert!(k >= 3.0, "{what}: reads at {k:.2}:1");
        crate::pins::fnv(&after)
    }

    /// The contrast at the middle of what `after` drew over `before`; panics when the two are the
    /// same.
    pub(crate) fn drawn_contrast(before: &Canvas, after: &Canvas) -> f64 {
        let w = before.device_size().0 as usize;
        let (mut lo, mut hi) = ((usize::MAX, usize::MAX), (0, 0));
        for (i, (a, b)) in before.pixels.iter().zip(&after.pixels).enumerate() {
            if a != b {
                let (x, y) = (i % w, i / w);
                lo = (lo.0.min(x), lo.1.min(y));
                hi = (hi.0.max(x), hi.1.max(y));
            }
        }
        assert!(lo.0 != usize::MAX, "the icon drew nothing");
        let at = (lo.1 + hi.1) / 2 * w + (lo.0 + hi.0) / 2;
        let colour = |p: u32| Color::rgb((p >> 16) as u8, (p >> 8) as u8, p as u8);
        colour(after.pixels[at]).contrast(colour(before.pixels[at]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHARCOAL: Color = Color::rgb(0x2B, 0x2B, 0x2B);
    const LIGHT_INK: Color = Color::rgb(0xE6, 0xE6, 0xE6);

    thread_local! {
        /// How many times [`on_ground`] scanned an icon on this thread.
        pub(super) static SCANS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    #[test]
    fn an_icon_sent_as_pixels_keeps_its_shape_in_the_middle_of_its_square() {
        let wide = IconSource { width: 4, height: 2, pixels: vec![0xff20_a040; 8] };
        let c = wide.to_canvas(8);
        let rows: Vec<bool> = (0..8).map(|y| (0..8).all(|x| c.get(x, y) != 0)).collect();
        assert_eq!((c.width, c.height), (8, 8));
        assert_eq!(rows, [false, false, true, true, true, true, false, false]);
    }

    #[test]
    fn a_second_dark_draw_scans_no_icon() {
        let mut symbolic = Canvas::new(16, 16);
        symbolic.fill_rect(Rect::new(2, 7, 12, 2), Color::rgb(0x23, 0x26, 0x29));
        let mut gold = Canvas::new(16, 16);
        gold.fill_rect(Rect::new(4, 4, 8, 8), Color::rgb(0xF0, 0xC0, 0x40));
        let icons = [outlined(), symbolic, gold];
        GROUNDED
            .with_borrow_mut(|kept| *kept = GroundedIcons::new(GROUNDED_BYTES, GROUNDED_MAX_BYTES));
        let draw = |s| {
            let before = SCANS.with(|n| n.get());
            let shown: Vec<Vec<u32>> =
                icons.iter().map(|i| on_ground(i, CHARCOAL, LIGHT_INK, s).pixels.clone()).collect();
            (SCANS.with(|n| n.get()) - before, shown)
        };
        let (first, shown) = draw(2);
        assert_eq!(first, 3, "the first draw scans each icon");
        let (second, again) = draw(2);
        assert_eq!(second, 0, "the second draw scans no icon");
        assert!(again == shown, "the second draw shows what the first did");
        assert_eq!(draw(1).0, 3, "another scale scans each icon again");
    }

    #[test]
    fn a_repaint_larger_than_a_generation_stops_scanning() {
        let icons: Vec<Canvas> = (0..10).map(|_| outlined()).collect();
        let entry = 2 * 4 * 16 * 16;
        GROUNDED.with_borrow_mut(|kept| *kept = GroundedIcons::new(3 * entry, 1 << 20));
        let draw = || {
            let before = SCANS.with(|n| n.get());
            for icon in &icons {
                on_ground(icon, CHARCOAL, LIGHT_INK, 1);
            }
            SCANS.with(|n| n.get()) - before
        };
        assert_eq!(draw(), 10, "the first draw scans each icon");
        assert!(draw() < 10, "the second draw keeps what the first did not drop");
        assert_eq!(draw(), 0, "the third draw scans no icon");
        assert_eq!(draw(), 0, "the fourth draw scans no icon");
    }

    #[test]
    fn an_icon_repainted_in_place_is_grounded_afresh() {
        let mut icon = outlined();
        assert_ne!(on_ground(&icon, CHARCOAL, LIGHT_INK, 1).pixels, icon.pixels);
        icon.fill_rect(Rect::new(4, 4, 8, 8), Color::rgb(0xF0, 0xC0, 0x40));
        assert_eq!(
            on_ground(&icon, CHARCOAL, LIGHT_INK, 1).pixels,
            icon.pixels,
            "a gold square reads on charcoal and keeps no halo"
        );
    }

    /// 16 px: a white square with a one pixel black outline.
    fn outlined() -> Canvas {
        let mut c = Canvas::new(16, 16);
        c.fill_rect(Rect::new(4, 4, 8, 8), Color::rgb(0, 0, 0));
        c.fill_rect(Rect::new(5, 5, 6, 6), Color::rgb(0xFF, 0xFF, 0xFF));
        c
    }

    #[test]
    fn a_light_or_mid_tone_ground_leaves_every_icon_as_it_is() {
        let mut grey = Canvas::new(16, 16);
        grey.fill_rect(Rect::new(2, 7, 12, 2), Color::rgb(0x80, 0x80, 0x80));
        for ground in [Color::rgb(0xFF, 0xFF, 0xFF), Color::rgb(131, 153, 177)] {
            for icon in [outlined(), grey.clone()] {
                let got = on_ground(&icon, ground, Color::rgb(0, 0, 0), 1);
                assert!(matches!(got, Grounded::Kept(_)), "{ground:?}");
            }
        }
    }

    #[test]
    fn a_black_outline_on_charcoal_gets_a_halo_one_design_pixel_wide() {
        let icon = outlined();
        let halo = CHARCOAL.toward(LIGHT_INK, HALO_MIX).argb();
        for s in [1, 2] {
            let got = on_ground(&icon, CHARCOAL, LIGHT_INK, s);
            let at = |x: usize, y: usize| got.pixels[y * 16 + x];
            assert_eq!(at(4 - s as usize, 8), halo, "the halo at {s}");
            assert_eq!(at(3 - s as usize, 8), 0, "clear past the halo at {s}");
            assert_eq!(at(4, 8), 0xFF00_0000, "the outline stays black at {s}");
            assert_eq!(at(8, 8), 0xFFFF_FFFF, "the inside stays white at {s}");
        }
    }

    #[test]
    fn an_outline_that_reads_on_charcoal_gets_no_halo() {
        let mut icon = Canvas::new(16, 16);
        icon.fill_rect(Rect::new(4, 4, 8, 8), Color::rgb(0xF0, 0xC0, 0x40));
        assert!(matches!(on_ground(&icon, CHARCOAL, LIGHT_INK, 1), Grounded::Kept(_)));
    }

    #[test]
    fn a_dark_symbolic_icon_on_charcoal_takes_the_ink_and_a_light_one_stays() {
        let mut dark = Canvas::new(16, 16);
        dark.fill_rect(Rect::new(2, 7, 12, 2), Color::rgb(0x23, 0x26, 0x29));
        let got = on_ground(&dark, CHARCOAL, LIGHT_INK, 1);
        assert_eq!(got.pixels[7 * 16 + 5], LIGHT_INK.argb());
        assert_eq!(got.pixels[0], 0, "clear stays clear");
        let mut light = Canvas::new(16, 16);
        light.fill_rect(Rect::new(2, 7, 12, 2), Color::rgb(0xD0, 0xD0, 0xD0));
        assert!(matches!(on_ground(&light, CHARCOAL, LIGHT_INK, 1), Grounded::Kept(_)));
    }

    #[test]
    fn an_icon_over_the_largest_side_is_thinned_out_and_an_empty_one_refused() {
        let px = vec![0u8; 4 * 4 * 4];
        assert!(convert(&px, 4, 4, 16, DRM_FORMAT_ARGB8888).is_some());
        assert!(convert(&px, 0, 4, 16, DRM_FORMAT_ARGB8888).is_none());
        assert!(convert(&px, 1, 688, 4, DRM_FORMAT_ARGB8888).is_none());
        let huge = usize::MAX / 2;
        assert!(convert(&px, huge, 1, huge, DRM_FORMAT_ARGB8888).is_none());

        let (w, h) = (688, 344);
        let red = [0, 0, 0xff, 0xff].repeat(w * h);
        let icon = convert(&red, w, h, 4 * w, DRM_FORMAT_ARGB8888).unwrap();
        assert_eq!((icon.width, icon.height), (344, 172));
        assert_eq!(icon.pixels, vec![0xffff_0000; 344 * 172]);
    }
    use crate::theme::Theme;

    fn checkerboard(w: u32, h: u32) -> IconSource {
        let white = 0xFFFF_FFFFu32;
        let black = 0xFF00_0000u32;
        let pixels = (0..h)
            .flat_map(|y| (0..w).map(move |x| if (x + y) % 2 == 0 { white } else { black }))
            .collect();
        IconSource { width: w, height: h, pixels }
    }

    #[test]
    fn to_canvas_box_filters_down_to_the_requested_size() {
        let c = checkerboard(32, 32).to_canvas(16);
        assert_eq!((c.width, c.height), (16, 16));
        assert!(c.pixels.iter().all(|&p| p == 0xFF80_8080));
        let c = checkerboard(32, 32).to_canvas(32);
        assert_eq!(c.get(0, 0), 0xFFFF_FFFF);
        assert_eq!(c.get(1, 0), 0xFF00_0000);
    }

    #[test]
    fn to_canvas_handles_empty_source() {
        let s = IconSource { width: 0, height: 0, pixels: Vec::new() };
        let c = s.to_canvas(16);
        assert_eq!((c.width, c.height), (16, 16));
        assert!(c.pixels.iter().all(|&p| p == 0));
    }

    #[test]
    fn convert_forces_xrgb_opaque_and_swaps_red_and_blue_of_abgr() {
        for (format, want) in
            [(DRM_FORMAT_XRGB8888, 0xFF30_2010), (DRM_FORMAT_ABGR8888, 0x4010_2030)]
        {
            let px = convert(&[0x10, 0x20, 0x30, 0x40], 1, 1, 4, format).unwrap().pixels;
            assert_eq!(px, [want], "{format:?}");
        }
    }

    #[test]
    fn convert_clamps_colour_channels_to_alpha() {
        // Not premultiplied: each channel clamps to the alpha.
        let bytes = [0xFF, 0x08, 0xFF, 0x10];
        let px = convert(&bytes, 1, 1, 4, DRM_FORMAT_ARGB8888).unwrap().pixels;
        assert_eq!(px, vec![0x1010_0810]);
        // Over opaque white no channel carries into the next.
        let mut c = Canvas::new(1, 1);
        c.pixels[0] = 0xFFFF_FFFF;
        let src = Canvas::from_pixels(1, 1, px);
        c.blit_canvas(0, 0, &src);
        assert_eq!(c.pixels[0], 0xFFFF_F7FF);
    }

    #[test]
    fn convert_rejects_unknown_format_and_short_buffer() {
        assert!(convert(&[0; 4], 1, 1, 4, 0xDEAD_BEEF).is_none());
        assert!(convert(&[0; 2], 1, 1, 4, DRM_FORMAT_ARGB8888).is_none());
    }

    #[test]
    fn premultiply_scales_by_alpha() {
        assert_eq!(premultiply(0x80FF_0000), 0x8080_0000);
        assert_eq!(premultiply(0xFF10_2030), 0xFF10_2030);
        assert_eq!(premultiply(0x0012_3456), 0x0000_0000);
    }

    #[test]
    fn fallback_glyph_pixels_at_16() {
        let theme = Theme::default();
        let c = fallback(&theme, 16);
        assert_eq!((c.width, c.height), (16, 16));
        assert_eq!(c.get(0, 0), theme.colors.button_dk_shadow.argb());
        assert_eq!(c.get(8, 3), theme.colors.active_title.argb());
        assert_eq!(c.get(1, 1), theme.colors.button_face.argb());
        assert_eq!(c.get(8, 8), theme.colors.window.argb());
    }

    #[test]
    fn fallback_glyph_scales_by_nearest() {
        let theme = Theme::default();
        let c = fallback(&theme, 32);
        assert_eq!((c.width, c.height), (32, 32));
        assert_eq!(c.get(1, 1), theme.colors.button_dk_shadow.argb());
        assert_eq!(c.get(2, 2), theme.colors.button_face.argb());
        assert_eq!(c.get(16, 4), theme.colors.active_title.argb());
        assert_eq!(c.get(16, 9), theme.colors.active_title.argb());
        assert_eq!(c.get(16, 10), theme.colors.window.argb());
    }

    #[test]
    fn closest_size_prefers_32() {
        assert!(closer_to_target(32, None));
        assert!(!closer_to_target(16, Some(48))); // |16-32| == |48-32|: keep first
        assert!(closer_to_target(24, Some(48)));
        assert!(!closer_to_target(64, Some(16)));
    }

    /// 16x16; `alpha` is the left half's.
    fn two_halves(left: Color, alpha: u8, right: Color) -> Canvas {
        let mut c = Canvas::new(16, 16);
        let pre = |v: u8| (u32::from(v) * u32::from(alpha) + 127) / 255;
        let l = u32::from(alpha) << 24 | pre(left.r) << 16 | pre(left.g) << 8 | pre(left.b);
        for y in 0..16 {
            for x in 0..8 {
                c.put_raw(x, y, l);
            }
        }
        c.fill_rect(Rect::new(8, 0, 8, 16), right);
        c
    }

    #[test]
    fn an_icons_colour_is_the_mean_of_its_saturated_opaque_pixels() {
        let grey = Color::rgb(0x80, 0x80, 0x80);
        let red = Color::rgb(0xFF, 0, 0);
        assert_eq!(dominant_colour(&two_halves(grey, 255, grey)), None);
        assert_eq!(
            dominant_colour(&two_halves(Color::rgb(0xC0, 0xA0, 0xA0), 255, grey)),
            None,
            "a pink under 0.25 saturation counts as grey"
        );
        assert_eq!(dominant_colour(&two_halves(red, 255, grey)), Some(red), "half red, half grey");
        assert_eq!(
            dominant_colour(&two_halves(red, 199, grey)),
            None,
            "a red under alpha 200 does not count"
        );
        assert_eq!(
            dominant_colour(&two_halves(red, 220, grey)),
            Some(red),
            "a mostly opaque red counts at its own colour"
        );
        // Saturation 1 against about 0.5: the mean leans two to one toward the red.
        let pale = Color::rgb(0xFF, 0x80, 0x80);
        assert_eq!(
            dominant_colour(&two_halves(red, 255, pale)),
            Some(Color::rgb(0xFF, 0x2B, 0x2B))
        );
    }
}
