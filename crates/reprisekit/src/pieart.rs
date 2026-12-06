//! A drive's capacity pie: a disc tipped back so its front edge shows as a band, the used share a
//! wedge from three o'clock running clockwise across the front, the rest free. Each look gives
//! its colours ([`Palette`]); the key squares beside the Used and Free rows wear the same.

use std::f64::consts::TAU;

use crate::raster::Canvas;
use crate::shape::{CLEAR, draw, ellipse, mix, over, polygon, premul, scale};
use crate::theme::Color;

/// The pie's size and the depth of its band, design px.
pub const PIE_W: i32 = 120;
pub const PIE_H: i32 = 64;
pub const DEPTH: i32 = 11;
/// A key square's side, design px.
pub const KEY: i32 = 14;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slice {
    Used,
    Free,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub used: Color,
    pub free: Color,
    /// The band under each share, seen edge-on.
    pub used_side: Color,
    pub free_side: Color,
    /// The outline round the pie, its top's front rim and the key squares.
    pub edge: Color,
    /// A light spot on the top and a rounded shade across the band.
    pub gloss: bool,
}

impl Palette {
    fn face(&self, s: Slice) -> Color {
        match s {
            Slice::Used => self.used,
            Slice::Free => self.free,
        }
    }

    fn side(&self, s: Slice) -> Color {
        match s {
            Slice::Used => self.used_side,
            Slice::Free => self.free_side,
        }
    }
}

/// How bright the gloss spot gets at its middle, and how dark the band's ends turn.
const SPOT: f64 = 0.45;
const BAND_SHADE: f64 = 0.35;

/// The thinnest share drawn, so a drive with anything used, or anything free, shows it: about a
/// design px of rim at three o'clock.
pub const MIN_SHARE: f64 = 2.0 / (TAU * (PIE_H - DEPTH) as f64);

/// The share drawn for `used`: 0 to 1, a sliver widened to [`MIN_SHARE`].
fn shown_share(used: f64) -> f64 {
    match used {
        u if !u.is_finite() || u <= 0.0 => 0.0,
        u if u >= 1.0 => 1.0,
        u => u.clamp(MIN_SHARE, 1.0 - MIN_SHARE),
    }
}

/// The used wedge on the top face, in device px: from the centre along three o'clock, round the
/// rim clockwise to `used`, past the rim so the top's own edge cuts it.
fn wedge(used: f64, (cx, cy): (f64, f64), (rx, ry): (f64, f64)) -> Vec<(f64, f64)> {
    let steps = (used * 96.0).ceil().max(1.0) as usize;
    let out = 1.0 + 2.0 / rx.min(ry);
    let (ox, oy) = (rx * out, ry * out);
    let rim = (0..=steps).map(|k| {
        let a = TAU * used * k as f64 / steps as f64;
        (cx + ox * a.cos(), cy + oy * a.sin())
    });
    std::iter::once((cx, cy)).chain(rim).collect()
}

/// The pie with `used` (0 to 1) of it taken, `PIE_W` x `PIE_H` design px at `d` device px per
/// design px. Outside the pie the canvas is clear. The shares meet in anti-aliased edges, and a
/// share thinner than [`MIN_SHARE`] is drawn that wide.
pub fn paint(used: f64, pal: &Palette, d: i32) -> Canvas {
    let k = f64::from(d);
    let used = shown_share(used);
    let (w, h, depth) = (
        f64::from(PIE_W) * k,
        f64::from(PIE_H) * k,
        f64::from(DEPTH) * k,
    );
    let (cx, rx) = (w / 2.0, w / 2.0);
    let ry = (h - depth) / 2.0;
    let (top_y, bottom_y) = (ry, ry + depth);
    let wedge = wedge(used, (cx, top_y), (rx, ry));
    // The band shows the front half, from three o'clock (turn 0) to nine (turn 1/2): the used
    // share covers it right of where its wedge meets the front rim.
    let split = cx + rx * (TAU * used.min(0.5)).cos();
    let solid = |c: Color| premul(c, 255);
    let blend = |c: fn(&Palette, Slice) -> Color, share: f64| {
        mix(
            solid(c(pal, Slice::Free)),
            solid(c(pal, Slice::Used)),
            share,
        )
    };
    let edge = k;
    draw(PIE_W, PIE_H, d, |x, y| {
        let (mx, my) = (x + 0.5, y + 0.5);
        let top = |inset: f64| ellipse(x, y, cx, top_y, rx - inset, ry - inset);
        let bottom = |inset: f64| ellipse(x, y, cx, bottom_y, rx - inset, ry - inset);
        let column = |inset: f64| {
            let across = ((rx - inset) - (mx - cx).abs() + 0.5).clamp(0.0, 1.0);
            let down = (my >= top_y && my <= bottom_y) as u8 as f64;
            across * down
        };
        let whole = |inset: f64| top(inset).max(bottom(inset)).max(column(inset));
        let on = whole(0.0);
        if on == 0.0 {
            return CLEAR;
        }
        let side_used = match used > 0.0 {
            true => (mx - split + 0.5).clamp(0.0, 1.0),
            false => 0.0,
        };
        let mut band = blend(Palette::side, side_used);
        if pal.gloss {
            let u = ((mx - cx) / rx).clamp(-1.0, 1.0);
            band = mix(
                band,
                solid(Color::rgb(0, 0, 0)),
                BAND_SHADE * u.abs().powi(3),
            );
        }
        let mut px = scale(band, on);
        let on_top = top(0.0);
        if on_top > 0.0 {
            let face_used = match used > 0.0 && used < 1.0 {
                true => polygon(x, y, &wedge),
                false => used,
            };
            let mut face = blend(Palette::face, face_used);
            if pal.gloss {
                let (sx, sy) = ((mx - cx) / rx + 0.25, (my - top_y) / ry + 0.45);
                let lit = (1.0 - (sx * sx + sy * sy).sqrt()).max(0.0) * SPOT;
                face = mix(face, solid(Color::rgb(0xFF, 0xFF, 0xFF)), lit);
            }
            px = over(scale(face, on_top), px);
        }
        let outline = (on - whole(edge)).max(0.0);
        let rim = match my > top_y {
            true => (on_top - top(edge)).max(0.0),
            false => 0.0,
        };
        over(scale(solid(pal.edge), outline.max(rim)), px)
    })
}

/// A key square for `slice`, `KEY` design px a side at `d`: its share's colour inside a one
/// design px edge.
pub fn paint_key(slice: Slice, pal: &Palette, d: i32) -> Canvas {
    let inner = (d, KEY * d - d);
    draw(KEY, KEY, d, |x, y| {
        let inside = |v: f64| v >= f64::from(inner.0) && v < f64::from(inner.1);
        match inside(x) && inside(y) {
            true => premul(pal.face(slice), 255),
            false => premul(pal.edge, 255),
        }
    })
}

#[cfg(test)]
pub(crate) mod tests;
