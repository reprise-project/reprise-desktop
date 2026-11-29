//! Reprise's program icon: a small window, blue title strip over a pale body with two lines of
//! content, and a grey cog over its lower right corner. The icon lookup draws it for
//! `application-x-executable` where the theme's picture is smaller than the slot.

use crate::raster::Canvas;
use crate::shape::{
    self, Px, Stops, ellipse, over, polygon, premul, radial, rounded, shares, stroke,
};
use crate::theme::Color;
use std::f64::consts::PI;

const FRAME: Color = Color::rgb(50, 62, 84);
const TITLE_TOP: Color = Color::rgb(104, 158, 232);
const TITLE_FOOT: Color = Color::rgb(36, 90, 182);
const BODY_TOP: Color = Color::rgb(252, 252, 250);
const BODY_FOOT: Color = Color::rgb(212, 218, 228);
const CONTENT: Color = Color::rgb(150, 160, 176);
const COG_LIGHT: Color = Color::rgb(222, 224, 228);
const COG_DARK: Color = Color::rgb(130, 136, 148);
const COG_RIM: Color = Color::rgb(60, 64, 74);

/// The design grid the geometry is laid on, scaled to each size.
const GRID: f64 = 16.0;
/// The window's left, top, bottom and corner radius on the grid; it is centred across.
const WINDOW: (f64, f64, f64, f64) = (1.0, 1.5, 13.5, 1.5);
/// Device px of slot per device px of the window's frame and of the cog's rim.
const FRAME_PER: f64 = 20.0;
const COG_RIM_PER: f64 = 32.0;
/// Where the title strip ends, on the grid.
const TITLE_TO: f64 = 5.0;
/// Each line of content: its y and the x it runs to, from x 3.
const LINES: [(f64, f64); 2] = [(7.5, 9.0), (9.5, 6.0)];
/// The cog's centre, the radius its teeth reach, its body's radius and its hole's.
const COG_AT: (f64, f64) = (11.5, 11.5);
const COG_TIP: f64 = 4.0;
const COG_BODY: f64 = 2.9;
const COG_HOLE: f64 = 1.1;
const TEETH: u32 = 6;
/// Half of each tooth's width in radians, where it leaves the body and at its tip.
const TOOTH_BASE: f64 = 0.36;
const TOOTH_TIP: f64 = 0.22;

/// The cog's outline round (`cx`, `cy`), each radius `inset` less, in the units given.
fn cog(cx: f64, cy: f64, k: f64, inset: f64) -> Vec<(f64, f64)> {
    let (tip, body) = (COG_TIP * k - inset, COG_BODY * k - inset);
    let at = |r: f64, a: f64| (cx + r * a.cos(), cy + r * a.sin());
    let step = 2.0 * PI / f64::from(TEETH);
    (0..TEETH)
        .flat_map(|i| {
            let a = f64::from(i) * step;
            [
                at(body, a - TOOTH_BASE),
                at(tip, a - TOOTH_TIP),
                at(tip, a + TOOTH_TIP),
                at(body, a + TOOTH_BASE),
                at(body, a + step / 2.0),
            ]
        })
        .collect()
}

/// The icon `px` x `px` device px, drawn afresh at each size with anti-aliased edges.
pub fn draw(px: i32) -> Canvas {
    let px = px.max(1);
    let k = f64::from(px) / GRID;
    // Whole device px, so the frame stays crisp along its straight edges at every size.
    let rim = (f64::from(px) / FRAME_PER).round().max(1.0);
    let cog_rim = (f64::from(px) / COG_RIM_PER).floor().max(1.0);
    // Edges on whole pixels, so the frame's and the lines' whole-px widths cover whole pixels.
    let mid = f64::from(px) / 2.0;
    let (left, top, bottom, wr) = WINDOW;
    // The width keeps the size's parity, so both edges land on whole pixels.
    let parity = f64::from(px % 2);
    let wx =
        (f64::from(px) - parity) / 2.0 - ((f64::from(px) - 2.0 * left * k - parity) / 2.0).round();
    let (wy, ww) = ((top * k).round(), 2.0 * (mid - wx));
    let (wh, wr) = ((bottom * k).round() - wy, wr * k);
    let title_to = (TITLE_TO * k).round();
    let line_w = k.round().max(1.0);
    let lines: Vec<[(f64, f64); 2]> = (LINES.iter())
        .map(|&(y, to)| {
            let y = (y * k - line_w / 2.0).round() + line_w / 2.0;
            [((3.0 * k).round(), y), ((to * k).round(), y)]
        })
        .collect();
    let (cx, cy) = (COG_AT.0 * k, COG_AT.1 * k);
    let (cog_out, cog_in) = (cog(cx, cy, k, 0.0), cog(cx, cy, k, cog_rim));
    let solid = |c: Color| premul(c, 255);
    let title = [(0.0, solid(TITLE_TOP)), (1.0, solid(TITLE_FOOT))];
    let body = [(0.0, solid(BODY_TOP)), (1.0, solid(BODY_FOOT))];
    let metal = [(0.0, solid(COG_LIGHT)), (1.0, solid(COG_DARK))];
    shape::draw(px, px, 1, |x, y| {
        let outer = rounded(x - wx, y - wy, ww, wh, wr);
        let inner = rounded(
            x - wx - rim,
            y - wy - rim,
            ww - 2.0 * rim,
            wh - 2.0 * rim,
            wr - rim,
        );
        let above = (title_to - y).clamp(0.0, 1.0);
        let t = |from: f64, to: f64| ((y + 0.5) - from) / (to - from);
        let mut p: Px = shares(&[
            (solid(FRAME), outer - inner),
            (Stops(&title).at(t(wy, title_to)), inner * above),
            (Stops(&body).at(t(title_to, wy + wh)), inner * (1.0 - above)),
        ]);
        for l in &lines {
            p = over(shape::scale(solid(CONTENT), stroke(x, y, l, line_w)), p);
        }
        let teeth = polygon(x, y, &cog_out);
        if teeth == 0.0 {
            return p;
        }
        let face = polygon(x, y, &cog_in);
        let hole = ellipse(x, y, cx, cy, COG_HOLE * k, COG_HOLE * k);
        let ring = ellipse(x, y, cx, cy, COG_HOLE * k + cog_rim, COG_HOLE * k + cog_rim);
        let lit = radial(
            x,
            y,
            cx - k,
            cy - k,
            COG_TIP * k * 1.6,
            COG_TIP * k * 1.6,
            &Stops(&metal),
        );
        let cog_px = shares(&[
            (solid(COG_RIM), teeth - face + ring - hole),
            (lit, face - ring),
        ]);
        // The hole shows the window through it.
        over(cog_px, p)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sizes the pins draw, in device px: 16, 24 and 32 at scale 1 and 2 (a desktop icon is
    /// 32).
    const SIZES: [i32; 5] = [16, 24, 32, 48, 64];
    /// An odd size the meaning checks draw besides.
    const ODD: i32 = 25;

    fn alpha(c: &Canvas, x: i32, y: i32) -> u32 {
        c.get(x, y) >> 24
    }

    #[test]
    fn the_program_icon_pins_at_every_size() {
        let got: Vec<_> = (SIZES.iter())
            .map(|&n| (format!("{n}"), crate::pins::fnv(&draw(n))))
            .collect();
        crate::pins::check("art/programicon", &got);
    }

    #[test]
    fn the_corners_are_clear() {
        for n in SIZES {
            let c = draw(n);
            let last = n - 1;
            for (x, y) in [(0, 0), (last, 0), (0, last), (last, last)] {
                assert_eq!(alpha(&c, x, y), 0, "{n}: corner ({x}, {y})");
            }
        }
    }

    #[test]
    fn a_blue_title_over_a_pale_body_and_a_grey_cog() {
        for n in SIZES {
            let c = draw(n);
            let at = |gx: i32, gy: i32| c.get(n * gx / 16, n * gy / 16);
            let channels = |p: u32| ((p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF);
            let (r, g, b) = channels(at(5, 3));
            assert!(b > r + 60 && b > g, "{n}: blue title, got {r},{g},{b}");
            let (r, g, b) = channels(at(4, 11));
            assert!(
                r > 200 && g > 200 && b > 200,
                "{n}: pale body, got {r},{g},{b}"
            );
            let (r, g, b) = channels(at(10, 10));
            assert!(
                b.abs_diff(r) < 30 && r < 235,
                "{n}: grey cog, got {r},{g},{b}"
            );
        }
    }

    #[test]
    fn the_frame_and_the_lines_cover_whole_pixels() {
        for n in SIZES.into_iter().chain([ODD]) {
            let c = draw(n);
            // Down through the title, both lines and the body; across the title.
            let down = (0..n).map(|y| (n / 4, y));
            let across = (0..n).map(|x| (x, n / 4));
            for (x, y) in down.chain(across) {
                let a = c.get(x, y) >> 24;
                assert!(
                    a == 0 || a == 255,
                    "{n}: no partial alpha on the frame at ({x}, {y}), got {a}"
                );
            }
            let row = |y: i32| c.get(n / 4, y);
            let line = (0..n).filter(|&y| row(y) & 0xFF_FFFF == 0x96_A0B0).count();
            assert_eq!(
                line as f64,
                2.0 * (f64::from(n) / 16.0).round().max(1.0),
                "{n}: the two lines are whole rows of their colour"
            );
        }
    }

    #[test]
    fn at_scale_2_the_window_corners_and_the_cog_are_anti_aliased() {
        for n in [32, 48, 64] {
            let c = draw(n);
            let corner = (0..n / 8)
                .flat_map(|y| (0..n / 8).map(move |x| (x, n * 3 / 32 + y)))
                .any(|(x, y)| (1..255).contains(&alpha(&c, x, y)));
            assert!(
                corner,
                "{n}: partial alpha round the window's top left corner"
            );
            let teeth = (n * 13 / 16..n)
                .flat_map(|y| (n * 13 / 16..n).map(move |x| (x, y)))
                .any(|(x, y)| (1..255).contains(&alpha(&c, x, y)));
            assert!(teeth, "{n}: partial alpha round the cog's teeth");
        }
    }
}
