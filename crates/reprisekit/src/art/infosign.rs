//! Reprise's information sign, the stand-in for `dialog-information`.

use crate::raster::Canvas;
use crate::shape::{self, CLEAR, Stops, ellipse, over, premul, radial, rounded, shares};
use crate::theme::Color;

const RIM: Color = Color::rgb(18, 52, 128);
const LIGHT: Color = Color::rgb(120, 178, 244);
const DEEP: Color = Color::rgb(22, 86, 196);
const INK: Color = Color::rgb(255, 255, 255);

/// The design grid the geometry is laid on, scaled to each size.
const GRID: f64 = 32.0;
/// The disc's centre and radius on the grid.
const DISC: (f64, f64, f64) = (16.0, 16.0, 14.5);
/// The fill's lightest point, up and left of the centre, and the radius it darkens over.
const LIGHT_AT: (f64, f64) = (11.0, 9.0);
const LIGHT_REACH: f64 = 24.0;
/// Device px of slot per device px of the rim.
const RIM_PER: f64 = 32.0;
/// The i's dot: centre and radius on the grid.
const DOT: (f64, f64, f64) = (16.0, 9.0, 2.25);
/// The i's stem: left, top, width, height and corner radius on the grid.
const STEM: (f64, f64, f64, f64, f64) = (14.0, 13.0, 4.0, 12.0, 1.0);

/// `px` is in device px.
pub fn draw(px: i32) -> Canvas {
    let px = px.max(1);
    let k = f64::from(px) / GRID;
    // Whole device px, so the rim reads the same width all round.
    let rim = (f64::from(px) / RIM_PER).round().max(1.0);
    let (cx, cy, r) = (DISC.0 * k, DISC.1 * k, DISC.2 * k);
    let (sx, sy, sw, sh, sr) = STEM;
    let solid = |c: Color| premul(c, 255);
    let fill = [(0.0, solid(LIGHT)), (1.0, solid(DEEP))];
    shape::draw(px, px, 1, |x, y| {
        let outer = ellipse(x, y, cx, cy, r, r);
        if outer == 0.0 {
            return CLEAR;
        }
        let inner = ellipse(x, y, cx, cy, r - rim, r - rim);
        let (lx, ly, reach) = (LIGHT_AT.0 * k, LIGHT_AT.1 * k, LIGHT_REACH * k);
        let lit = radial(x, y, lx, ly, reach, reach, &Stops(&fill));
        let disc = shares(&[(solid(RIM), outer - inner), (lit, inner)]);
        let dot = ellipse(x, y, DOT.0 * k, DOT.1 * k, DOT.2 * k, DOT.2 * k);
        let stem = rounded(x - sx * k, y - sy * k, sw * k, sh * k, sr * k);
        over(shape::scale(solid(INK), dot.max(stem)), disc)
    })
}
