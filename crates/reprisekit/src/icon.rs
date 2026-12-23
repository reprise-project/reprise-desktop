//! Window icons: conversion of 32 bpp DRM-format pixel data into an `IconSource` kept at its native size, box resampling to the pixel size the chrome needs, and the window glyph shown when a client provides no icon. Reading pixels out of buffers is the compositor's job.

use crate::raster::{Canvas, Rect};
use crate::theme::{Color, ColorScheme, Theme, contrast_of};
use rustc_hash::{FxHashMap, FxHashSet};
use std::cell::RefCell;
use std::ops::Deref;
use std::rc::Rc;

/// Logical icon edge; multiplied by the output scale through
/// `Theme::icon_size`.
pub const ICON_SIZE: i32 = 16;

/// Source size we ask clients for and prefer when several are offered:
/// downscaling 32 to 16 with a box filter looks better than upscaling 16,
/// and 32 covers scale 2 exactly.
pub const PREFERRED_SOURCE: i32 = 32;

// `DRM_FORMAT_*` values from <libdrm/drm_fourcc.h> (little-endian byte
// order); libdrm defines them through the function-like `fourcc_code()`
// macro, so bindgen never emits them as constants.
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
        IconSource {
            width: c.width,
            height: c.height,
            pixels: c.pixels,
        }
    }
}

impl IconSource {
    pub fn to_canvas(&self, size: i32) -> Canvas {
        let size = size.max(1) as u32;
        let sw = self.width as usize;
        Canvas::resample_box_from(self.width, self.height, size, size, |x, y| {
            self.pixels[y as usize * sw + x as usize]
        })
    }
}

/// Whether a candidate of edge `w` beats the best edge seen so far when
/// hunting for `PREFERRED_SOURCE`. Ties keep the earlier candidate.
pub fn closer_to_target(w: i32, best: Option<i32>) -> bool {
    match best {
        None => true,
        Some(b) => (w - PREFERRED_SOURCE).abs() < (b - PREFERRED_SOURCE).abs(),
    }
}

/// Largest side a client-supplied icon (xdg-toplevel-icon, _NET_WM_ICON)
/// is kept at: a client picks the size, and the copy runs on the main loop.
pub const MAX_CLIENT_ICON: usize = 512;

/// Convert a raw `w`x`h` pixel buffer (row pitch `stride` bytes) in one of
/// the four DRM_FORMAT_* 32 bpp layouts into premultiplied ARGB u32s. Past
/// `MAX_CLIENT_ICON` a side it takes every n-th pixel of every n-th row, so a client that claims a
/// huge icon costs no more than the largest one kept.
/// X formats (no alpha channel) get alpha 0xFF; BGR variants swap R and B.
/// A colour channel above its alpha clamps to the alpha, so the blits'
/// source-over sums stay within 255.
/// Returns `None` for an unsupported format or a buffer too short for the
/// claimed dimensions.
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
    Some(IconSource {
        width: across as u32,
        height: down as u32,
        pixels: out,
    })
}

/// Premultiply one straight-alpha ARGB8888 pixel, the `_NET_WM_ICON`
/// convention (native-endian ARGB, non-premultiplied).
pub fn premultiply(argb: u32) -> u32 {
    let a = (argb >> 24) & 0xFF;
    let r = (argb >> 16) & 0xFF;
    let g = (argb >> 8) & 0xFF;
    let b = argb & 0xFF;
    let mul = |c: u32| (c * a + 127) / 255;
    (a << 24) | (mul(r) << 16) | (mul(g) << 8) | mul(b)
}

pub const HOT_LIFT: u32 = 118;

/// `icon` as a hot icon button draws it: every colour scaled by [`HOT_LIFT`], clamped per pixel at full with the other channels scaled by the same factor. Alpha is kept.
pub fn hot(icon: &Canvas) -> Canvas {
    let mut out = icon.clone();
    for p in &mut out.pixels {
        let a = *p >> 24;
        let (r, g, b) = ((*p >> 16) & 0xFF, (*p >> 8) & 0xFF, *p & 0xFF);
        let top = r.max(g).max(b);
        if top == 0 {
            continue;
        }
        // Premultiplied: a channel's full is the pixel's alpha.
        let (num, den) = if top * HOT_LIFT > a * 100 {
            (a, top)
        } else {
            (HOT_LIFT, 100)
        };
        let lift = |c: u32| ((c * num + den / 2) / den).min(a);
        *p = a << 24 | lift(r) << 16 | lift(g) << 8 | lift(b);
    }
    out
}

/// A tray icon and the badge over its bottom right (a StatusNotifierItem's overlay), kept apart
/// so the bar inks a symbolic icon before the badge goes on in its own colours.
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

/// Coverage below this alpha is left out of [`is_symbolic`]'s test: its premultiplied channels
/// round too coarsely to tell a grey from a hue.
const SYMBOLIC_MIN_ALPHA: u32 = 0x40;
/// How far apart (per channel, 0..255) the greys of a symbolic icon may be.
const SYMBOLIC_SPREAD: u32 = 24;

/// Whether every pixel of `icon` with real coverage is the same grey, within [`SYMBOLIC_SPREAD`].
pub fn is_symbolic(icon: &Canvas) -> bool {
    symbolic_grey(icon).is_some()
}

/// The grey of a symbolic `icon` (see [`is_symbolic`]), 0..255.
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

/// How far apart, out of 255, a pixel's channels may be for [`inked_greys`] to count it grey.
const GREY_SPREAD: u32 = 24;
/// The share of an icon's coverage, out of 255, that must be grey for [`inked_greys`] to ink it.
const GREY_SHARE: u32 = 128;
/// How far, in degrees, a mark pixel's hue may lie from the mark's mean hue.
const MARK_HUES: f64 = 30.0;
/// The least alpha of a pixel whose hue counts for the mark: a fainter edge's premultiplied
/// channels round to an arbitrary hue.
const MARK_MIN_ALPHA: u32 = SYMBOLIC_MIN_ALPHA;

/// [`inked`] for the grey pixels of an icon drawn at least half in grey apart from a mark of one
/// hue (a red slash, say), which keeps its colour; None for a colourful icon, which is drawn as it
/// is.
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

/// The hue of premultiplied pixel `p`, in degrees; 0 for a grey.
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

/// `icon` with every pixel's colour replaced by `ink`, its coverage kept.
pub fn inked(icon: &Canvas, ink: Color) -> Canvas {
    let mut out = icon.clone();
    for p in &mut out.pixels {
        *p = premultiply((*p & 0xFF00_0000) | (ink.argb() & 0x00FF_FFFF));
    }
    out
}

/// A ground at most this luminance is dark: a dark scheme's window, menu or face, not a light
/// scheme's mid-tone face.
const DARK_GROUND: f64 = 0.18;
/// A symbolic icon's grey reads on a ground at this contrast; a darker one is inked.
const SYMBOLIC_MIN_CONTRAST: f64 = 3.0;
/// An outline pixel reads on the ground at this contrast.
const EDGE_MIN_CONTRAST: f64 = 2.0;
/// An icon whose outline reads in less than this share of its pixels (out of 255) gets a halo.
const EDGE_MIN_SHARE: u32 = 128;
/// How far a halo's colour goes from the ground toward the ink, out of 255.
const HALO_MIX: u8 = 0x99;

/// What [`on_ground`] draws: the icon itself, or its recoloured copy.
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

/// `icon` as it is drawn on a `ground` with labels in `ink`, at `s` device pixels per design
/// pixel. On a light or mid-tone ground it is unchanged. On a dark one a symbolic icon too dark to read is
/// drawn in `ink`, and an icon whose outline vanishes into the ground gets a one design pixel
/// halo of the ground mixed toward `ink` around its shape. The outcome is kept per thread, so
/// the next draw of the same pixels on the same ground does not look at them again.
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

/// [`on_ground`] for `icon` about to be blitted at logical (`x`, `y`) on `canvas`, over the
/// colour under its middle; unchanged where that pixel is not opaque, as on a glass caption.
/// `s` is the paint's scale: the halo is `s` of the icon's own pixels wide.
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

/// [`on_canvas`] for an icon built for this one draw, whose outcome is not worth keeping.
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

/// The opaque colour of `canvas` under the middle of `icon` blitted at (`x`, `y`).
fn ground_under(icon: &Canvas, canvas: &Canvas, (x, y): (i32, i32)) -> Option<Color> {
    let p = canvas.get(x + icon.width as i32 / 2, y + icon.height as i32 / 2);
    (p >> 24 == 0xFF).then(|| Color::rgb((p >> 16) as u8, (p >> 8) as u8, p as u8))
}

/// [`on_ground`] for an icon built for this one draw, whose outcome is not worth keeping.
pub fn on_ground_once(icon: &Canvas, ground: Color, ink: Color, s: i32) -> Grounded<'_> {
    if ground.luminance() > DARK_GROUND {
        return Grounded::Kept(icon);
    }
    match recoloured(icon, ground, ink, s) {
        Some(drawn) => Grounded::Drawn(Rc::new(drawn)),
        None => Grounded::Kept(icon),
    }
}

/// [`on_ground`]'s copy of `icon` on a dark `ground`, or `None` when it draws unchanged.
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

/// Bytes of icons (and their copies) a generation of [`GroundedIcons`] holds before it
/// replaces the older one, while no icon it dropped is asked for again.
const GROUNDED_BYTES: usize = 16 << 20;
/// Bytes a generation grows to at most when icons it dropped are asked for again.
const GROUNDED_MAX_BYTES: usize = 64 << 20;

thread_local! {
    static GROUNDED: RefCell<GroundedIcons> =
        RefCell::new(GroundedIcons::new(GROUNDED_BYTES, GROUNDED_MAX_BYTES));
}

type GroundedKey = (usize, Color, Color, i32);

/// [`on_ground`]'s outcomes, keyed by the icon's pixel buffer and checked against a copy of its
/// pixels, so a buffer that is freed and reused or repainted in place is looked at afresh.
///
/// Two generations bound the memory and keep what the last repaint drew: the young one fills,
/// a hit in the old one moves back to it, and when the young one passes `cap` it becomes the
/// old one. The keys a rotation drops are remembered; asking for one again means a repaint
/// draws more than a generation holds, so `cap` grows by twice its bytes, up to `max`, and
/// goes back to `base` after a generation that asked for none. A thread keeps at most two
/// generations of `max` bytes until its later draws rotate them out.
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

/// Out of 255, how many of `icon`'s outline pixels (mostly covered, beside a clear one) read on
/// `ground`; 255 for an icon with no outline.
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

/// `icon` over a `halo`-coloured copy of its shape grown by `r` pixels each way.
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

/// Classic window glyph drawn when a client has no icon: a dark outline, a
/// button-face frame, a 3 px active-title caption band and a white body at
/// 16 px, scaled to `size` by nearest neighbour so the pixel art stays crisp.
pub fn fallback(theme: &Theme, size: i32) -> Canvas {
    fallback_in(&theme.colors, size)
}

/// [`fallback`] on the look's own chrome (taskbar, caption, Alt+Tab panel): in the scheme that chrome keeps ([`crate::style::Style::chrome_colors`]) when it has one, else in `theme`'s.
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

/// Test helpers for a part that draws a theme's symbolic icon on its ground.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// The grey a symbolic theme icon is drawn in.
    pub(crate) const GLYPH_GREY: Color = Color::rgb(0x2E, 0x34, 0x36);

    /// A symbolic icon `px` device px square on a canvas of `scale`: a [`GLYPH_GREY`] square with
    /// a clear border an eighth of its side wide.
    pub(crate) fn dark_glyph(px: i32, scale: i32) -> Canvas {
        let side = (px / scale).max(1);
        let mut c = Canvas::with_scale(side as u32, side as u32, scale);
        let m = side / 8;
        c.fill_rect(Rect::new(m, m, side - 2 * m, side - 2 * m), GLYPH_GREY);
        c
    }

    /// A shaded dark knob 16 px square: a 12 px blue-grey disc with a slightly lighter rim, every
    /// pixel too dark to read on a dark ground.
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

    /// How many of the 256 pixels of a 16 px icon must stand out from the ground it is drawn on,
    /// counted by [`readable_pixels`] or [`haloed_pixels`]: enough to trace its shape.
    pub(crate) const READABLE_ICON_PIXELS: usize = 24;

    /// How many device pixels of `after` reach a 3:1 contrast with what `before` has there.
    pub(crate) fn readable_pixels(before: &Canvas, after: &Canvas) -> usize {
        let colour = |p: u32| Color::rgb((p >> 16) as u8, (p >> 8) as u8, p as u8);
        (before.pixels.iter().zip(&after.pixels))
            .filter(|&(a, b)| colour(*b).contrast(colour(*a)) >= 3.0)
            .count()
    }

    /// How many device pixels of `after` are lighter than what `before` has there by at least
    /// the outline contrast: the halo round a dark icon on a dark ground.
    pub(crate) fn haloed_pixels(before: &Canvas, after: &Canvas) -> usize {
        let colour = |p: u32| Color::rgb((p >> 16) as u8, (p >> 8) as u8, p as u8);
        (before.pixels.iter().zip(&after.pixels))
            .map(|(a, b)| (colour(*a), colour(*b)))
            .filter(|(a, b)| b.luminance() > a.luminance() && b.contrast(*a) >= EDGE_MIN_CONTRAST)
            .count()
    }

    /// Dark Blue, dark Glass and High Contrast Black: the dark grounds a symbolic icon must read on.
    pub(crate) fn dark_themes() -> [(&'static str, crate::theme::Theme); 3] {
        use crate::interface::Interface;
        let dark = crate::glass::Settings {
            mode: crate::glass::Mode::Dark,
            ..Default::default()
        };
        [
            (
                "blue dark",
                crate::interfaces::blue_theme_in(crate::blue::Variant::Blue, true),
            ),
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

    /// The hash of what `drawn` makes of a [`dark_glyph`] `px` device px square on a canvas of
    /// `scale`, once it is shown to read at 3:1 on the ground an empty icon leaves there.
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

    /// The contrast between the middle of what `after` drew over `before` and the ground
    /// `before` has there, in device pixels; panics when the two are the same.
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
        /// How many times [`on_ground`] scanned an icon's pixels on this thread.
        pub(super) static SCANS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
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
            let shown: Vec<Vec<u32>> = icons
                .iter()
                .map(|i| on_ground(i, CHARCOAL, LIGHT_INK, s).pixels.clone())
                .collect();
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
        assert!(
            draw() < 10,
            "the second draw keeps what the first did not drop"
        );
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

    /// A 16 px icon: a white 8x8 square with a one pixel black outline, at (4, 4).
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
        assert!(matches!(
            on_ground(&icon, CHARCOAL, LIGHT_INK, 1),
            Grounded::Kept(_)
        ));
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
        assert!(matches!(
            on_ground(&light, CHARCOAL, LIGHT_INK, 1),
            Grounded::Kept(_)
        ));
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
        IconSource {
            width: w,
            height: h,
            pixels,
        }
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
        let s = IconSource {
            width: 0,
            height: 0,
            pixels: Vec::new(),
        };
        let c = s.to_canvas(16);
        assert_eq!((c.width, c.height), (16, 16));
        assert!(c.pixels.iter().all(|&p| p == 0));
    }

    #[test]
    fn convert_xrgb_forces_opaque() {
        let bytes = [0x10, 0x20, 0x30, 0xAA];
        let px = convert(&bytes, 1, 1, 4, DRM_FORMAT_XRGB8888)
            .unwrap()
            .pixels;
        assert_eq!(px, vec![0xFF30_2010]);
    }

    #[test]
    fn convert_abgr_swaps_red_and_blue() {
        let bytes = [0x10, 0x20, 0x30, 0x40];
        let px = convert(&bytes, 1, 1, 4, DRM_FORMAT_ABGR8888)
            .unwrap()
            .pixels;
        assert_eq!(px, vec![0x4010_2030]);
    }

    #[test]
    fn convert_clamps_colour_channels_to_alpha() {
        // Alpha 0x10 with 0xFF channels is not premultiplied: each clamps to 0x10.
        let bytes = [0xFF, 0x08, 0xFF, 0x10];
        let px = convert(&bytes, 1, 1, 4, DRM_FORMAT_ARGB8888)
            .unwrap()
            .pixels;
        assert_eq!(px, vec![0x1010_0810]);
        // Composited over opaque white, no channel carries into the next.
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
        // 1 px outline becomes 2 px, the caption band (rows 2..5) becomes rows 4..10
        assert_eq!(c.get(1, 1), theme.colors.button_dk_shadow.argb());
        assert_eq!(c.get(2, 2), theme.colors.button_face.argb());
        assert_eq!(c.get(16, 4), theme.colors.active_title.argb());
        assert_eq!(c.get(16, 9), theme.colors.active_title.argb());
        assert_eq!(c.get(16, 10), theme.colors.window.argb());
    }

    #[test]
    fn a_hot_icon_draws_its_colours_18_percent_brighter() {
        let px = [
            0xFF8A_5202, // dark orange: every channel lifts
            0xFFE4_B36B, // light orange: red stops at full
            0x8040_2000, // half-transparent: full is the alpha
            0x0000_0000, // transparent stays so
            0xFFFF_FFFF, // white stays white
        ];
        let hot = hot(&Canvas::from_pixels(5, 1, px.to_vec()));
        assert_eq!(hot.pixels[0], 0xFFA3_6102, "138,82,2 lifts to 163,97,2");
        assert_eq!(
            hot.pixels[1], 0xFFFF_C878,
            "228,179,107 lifts to 255,200,120"
        );
        assert_eq!(
            hot.pixels[2], 0x804C_2600,
            "64,32,0 at half alpha to 76,38,0"
        );
        assert_eq!(hot.pixels[3], 0);
        assert_eq!(hot.pixels[4], 0xFFFF_FFFF);
    }

    #[test]
    fn closest_size_prefers_32() {
        assert!(closer_to_target(32, None));
        assert!(!closer_to_target(16, Some(48))); // |16-32| == |48-32|: keep first
        assert!(closer_to_target(24, Some(48)));
        assert!(!closer_to_target(64, Some(16)));
    }
}
