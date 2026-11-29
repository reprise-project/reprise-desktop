//! Reprise's Back, Forward and Up arrows: a broad green arrow lit from above, with a dark green
//! rim rounded at its corners and a soft gloss over its upper part. The icon lookup draws them
//! for `go-previous`, `go-next` and `go-up` where the theme's picture is smaller than the slot.

use crate::raster::Canvas;
use crate::shape::{self, Px, Stops, over, polygon, premul, radial, stroke};
use crate::theme::Color;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrow {
    Back,
    Forward,
    Up,
}

pub const ALL: [Arrow; 3] = [Arrow::Back, Arrow::Forward, Arrow::Up];

const FILL_TOP: Color = Color::rgb(140, 222, 104);
const FILL_FOOT: Color = Color::rgb(34, 146, 44);
const RIM: Color = Color::rgb(22, 94, 30);
const GLOSS: Color = Color::rgb(255, 255, 255);
const GLOSS_ALPHA: u8 = 120;

/// The design grid the geometry is laid on, scaled to each size.
const GRID: f64 = 16.0;
/// The Back arrow on the grid, tip first, clockwise: a head 13 tall over a shaft 6 tall. Forward
/// mirrors it and Up turns it.
const BACK: [(f64, f64); 7] = [
    (1.5, 8.0),
    (8.0, 1.5),
    (8.0, 5.0),
    (14.5, 5.0),
    (14.5, 11.0),
    (8.0, 11.0),
    (8.0, 14.5),
];
/// Device px of slot per device px of rim.
const RIM_PER: f64 = 20.0;
/// The gloss's centre and radii on the grid.
const GLOSS_AT: ((f64, f64), (f64, f64)) = ((8.0, 2.5), (9.0, 6.5));

/// `arrow` `px` x `px` device px, drawn afresh at each size with anti-aliased edges.
pub fn draw(arrow: Arrow, px: i32) -> Canvas {
    let px = px.max(1);
    let (side, k) = (f64::from(px), f64::from(px) / GRID);
    // Whole device px, so the rim stays crisp along the straight edges at every size.
    let rim_w = (side / RIM_PER).round().max(1.0);
    // A rim centred on an edge covers whole pixels when the edge sits half its width off the
    // pixel grid. Across the axis the snap works outward from the middle, keeping the arrow
    // symmetric; Forward and Up mirror and turn the snapped Back, so they stay on the grid.
    let snap = |v: f64| (v - rim_w / 2.0).round() + rim_w / 2.0;
    let mid = side / 2.0;
    // Offsets from the middle land on the grid when their fraction is `off`, at odd sizes too.
    let off = (rim_w / 2.0 - mid).rem_euclid(1.0);
    let snap_across = |v: f64| {
        let d = v - mid;
        if d == 0.0 {
            v
        } else {
            mid + d.signum() * ((d.abs() - off).round() + off)
        }
    };
    let turn = |(x, y): (f64, f64)| match arrow {
        Arrow::Back => (x, y),
        Arrow::Forward => (side - x, y),
        Arrow::Up => (y, x),
    };
    let body: Vec<(f64, f64)> = (BACK.iter())
        .map(|&(x, y)| turn((snap(x * k), snap_across(y * k))))
        .collect();
    let mut outline = body.clone();
    outline.extend([body[0], body[1]]);
    let solid = |c: Color| premul(c, 255);
    let fill = [(0.0, solid(FILL_TOP)), (1.0, solid(FILL_FOOT))];
    let gloss = [(0.0, premul(GLOSS, GLOSS_ALPHA)), (1.0, premul(GLOSS, 0))];
    let ((gx, gy), (grx, gry)) = GLOSS_AT;
    let (top, bottom) = (BACK[1].1, BACK[6].1);
    shape::draw(px, px, 1, |x, y| {
        let inside = polygon(x, y, &body);
        let rim = stroke(x, y, &outline, rim_w);
        if inside == 0.0 && rim == 0.0 {
            return shape::CLEAR;
        }
        let t = ((y + 0.5) / k - top) / (bottom - top);
        let shine = radial(x, y, gx * k, gy * k, grx * k, gry * k, &Stops(&gloss));
        let p: Px = shape::scale(over(shine, Stops(&fill).at(t)), inside);
        over(shape::scale(solid(RIM), rim), p)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sizes the pins draw, in device px: 16 and 24 at scale 1 and 2.
    const SIZES: [i32; 4] = [16, 24, 32, 48];
    /// An odd size the meaning checks draw besides.
    const ODD: i32 = 25;

    fn alpha(c: &Canvas, x: i32, y: i32) -> u32 {
        c.get(x, y) >> 24
    }

    #[test]
    fn the_arrows_pin_at_every_size() {
        let got: Vec<_> = (ALL.iter())
            .flat_map(|&a| SIZES.iter().map(move |&n| (a, n)))
            .map(|(a, n)| (format!("{a:?} {n}"), crate::pins::fnv(&draw(a, n))))
            .collect();
        crate::pins::check("art/goarrow", &got);
    }

    #[test]
    fn the_corners_are_clear() {
        for a in ALL {
            for n in SIZES {
                let c = draw(a, n);
                let last = n - 1;
                for (x, y) in [(0, 0), (last, 0), (0, last), (last, last)] {
                    assert_eq!(alpha(&c, x, y), 0, "{a:?} {n}: corner ({x}, {y})");
                }
            }
        }
    }

    #[test]
    fn forward_mirrors_back_and_up_turns_it() {
        for n in SIZES {
            let (back, fwd, up) = (
                draw(Arrow::Back, n),
                draw(Arrow::Forward, n),
                draw(Arrow::Up, n),
            );
            let mid = n / 2;
            assert!(alpha(&back, n / 8, mid) > 0, "{n}: Back's tip on the left");
            assert_eq!(alpha(&back, n - 1 - n / 8, 1), 0, "{n}: Back's tail is low");
            // Within a few levels: a point on an edge counts to one side only.
            for y in 0..n {
                for x in 0..n {
                    let near = |a: u32, b: u32| a.abs_diff(b) <= 8;
                    assert!(
                        near(alpha(&fwd, x, y), alpha(&back, n - 1 - x, y)),
                        "{n}: Forward's alpha at ({x}, {y}) is Back's mirrored"
                    );
                    assert!(
                        near(alpha(&up, x, y), alpha(&back, y, x)),
                        "{n}: Up's alpha at ({x}, {y}) is Back's turned"
                    );
                }
            }
        }
    }

    #[test]
    fn the_fill_is_green_and_lighter_at_the_top() {
        for n in SIZES {
            let c = draw(Arrow::Back, n);
            let (x, hi, lo) = (n * 10 / 16, n * 6 / 16, n * 9 / 16);
            let (top, foot) = (c.get(x, hi), c.get(x, lo));
            for p in [top, foot] {
                let (r, g, b) = ((p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF);
                assert_eq!(p >> 24, 255, "{n}: opaque inside, got {p:08x}");
                assert!(g > r && g > b, "{n}: green, got {p:08x}");
            }
            assert!(
                (top >> 8) & 0xFF > (foot >> 8) & 0xFF,
                "{n}: lighter at the top, got {top:08x} over {foot:08x}"
            );
        }
    }

    #[test]
    fn the_straight_rims_cover_whole_pixels() {
        let whole = |a: u32| a == 0 || a == 255;
        for a in ALL {
            for n in SIZES.into_iter().chain([ODD]) {
                let c = draw(a, n);
                // Across the shaft, past the head: its two long rims, then the tail's.
                let (along, across) = (n * 11 / 16, n / 2 + n / 16);
                for t in 0..n {
                    let (shaft, tail) = match a {
                        Arrow::Back => ((along, t), (n * 10 / 16 + t * 6 / 16, across)),
                        Arrow::Forward => ((n - 1 - along, t), (t * 6 / 16, across)),
                        Arrow::Up => ((t, along), (across, n * 10 / 16 + t * 6 / 16)),
                    };
                    for (x, y) in [shaft, tail] {
                        assert!(
                            whole(alpha(&c, x, y)),
                            "{a:?} {n}: no partial alpha on a straight rim at ({x}, {y}), got {}",
                            alpha(&c, x, y)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn at_scale_2_the_rounded_corners_and_slopes_are_anti_aliased() {
        for n in [32, 48] {
            let c = draw(Arrow::Back, n);
            let k = n / 16;
            let corner = (0..3 * k)
                .flat_map(|y| (n * 13 / 16..n).map(move |x| (x, n * 5 / 16 - k + y)))
                .any(|(x, y)| (1..255).contains(&alpha(&c, x, y)));
            assert!(
                corner,
                "{n}: partial alpha round the shaft's top right corner"
            );
            let slope = (0..n / 2)
                .flat_map(|y| (0..n / 2).map(move |x| (x, y)))
                .any(|(x, y)| (1..255).contains(&alpha(&c, x, y)));
            assert!(slope, "{n}: partial alpha along the head's slope");
        }
    }
}
