//! The rings that show where the pointer is and how long a finger still has to hold, edged in white
//! so they read on any background.

use std::f64::consts::TAU;

use crate::raster::Canvas;
use crate::shape::{self, CLEAR, Px, premul};
use crate::theme::Color;

/// The square the rings fill, design pixels; the pointer or finger sits at its middle.
pub const SIZE: i32 = 88;

const R_MIN: f64 = 6.0;
const R_MAX: f64 = 40.0;
/// Half the coloured band's width, and the white edge on each side.
const BAND: f64 = 1.5;
const EDGE: f64 = 1.0;
/// When each ring starts, and how long it grows, as shares of the whole animation.
const STARTS: [f64; 2] = [0.0, 0.3];
const GROW: f64 = 0.7;
/// A held finger's ring: past the edge of a fingertip.
const R_HOLD: f64 = 30.0;

const WHITE: Color = Color::rgb(0xFF, 0xFF, 0xFF);

/// Each visible ring's radius and opacity at `t` (0 to 1).
fn shown(t: f64) -> Vec<(f64, f64)> {
    STARTS
        .iter()
        .filter_map(|s| {
            let p = (t - s) / GROW;
            (0.0..1.0).contains(&p).then(|| {
                let eased = 1.0 - (1.0 - p).powi(2);
                (R_MIN + (R_MAX - R_MIN) * eased, 1.0 - p)
            })
        })
        .collect()
}

/// The ring of radius `r` round `mid`, with its white edges, at (`x`, `y`).
fn ring((x, y): (f64, f64), mid: f64, r: f64, accent: Color, k: f64) -> Px {
    let (white, ink) = (premul(WHITE, 0xFF), premul(accent, 0xFF));
    let disc = |r: f64| shape::ellipse(x, y, mid, mid, r * k, r * k);
    let edge_out = disc(r + BAND + EDGE);
    let band_out = disc(r + BAND);
    let band_in = disc(r - BAND);
    let edge_in = disc(r - BAND - EDGE);
    shape::shares(&[
        (white, edge_out - band_out),
        (ink, band_out - band_in),
        (white, band_in - edge_in),
    ])
}

/// `t` runs 0 to 1; the canvas is [`SIZE`] square at scale `d`.
pub fn rings(t: f64, accent: Color, d: i32) -> Canvas {
    let rings = shown(t);
    let k = f64::from(d);
    let mid = f64::from(SIZE) * k / 2.0;
    shape::draw(SIZE, SIZE, d, |x, y| {
        rings.iter().fold(CLEAR, |under, &(r, opacity)| {
            shape::over(shape::scale(ring((x, y), mid, r, accent, k), opacity), under)
        })
    })
}

/// A held finger's ring closes clockwise from the top as `t` runs 0 to 1, on a canvas as
/// [`rings`]'.
pub fn closing(t: f64, accent: Color, d: i32) -> Canvas {
    let k = f64::from(d);
    let mid = f64::from(SIZE) * k / 2.0;
    shape::draw(SIZE, SIZE, d, |x, y| {
        let turned = (x - mid).atan2(mid - y).rem_euclid(TAU);
        // Along the ring, in device pixels, so the open end is as soft as the edges.
        let left = (t * TAU - turned) * R_HOLD * k;
        let drawn = if t >= 1.0 { 1.0 } else { (left + 0.5).clamp(0.0, 1.0) };
        shape::scale(ring((x, y), mid, R_HOLD, accent, k), drawn)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::Interface;
    use crate::interfaces;

    const ACCENT: Color = Color::rgb(0x31, 0x6A, 0xC5);

    use crate::pins::fnv;

    #[test]
    fn the_pointer_and_the_corners_stay_clear() {
        for d in [1, 2] {
            for t in [0.0, 0.2, 0.5, 0.9] {
                let c = rings(t, ACCENT, d);
                let n = SIZE * d;
                assert_eq!((c.width, c.height), (n as u32, n as u32));
                assert_eq!(c.get(n / 2, n / 2), 0, "the pointer at {t}");
                for (x, y) in [(0, 0), (n - 1, 0), (0, n - 1), (n - 1, n - 1)] {
                    assert_eq!(c.get(x, y), 0, "corner at {t}");
                }
            }
        }
    }

    #[test]
    fn the_first_ring_starts_small_and_opaque_with_white_edges() {
        let c = rings(0.0, ACCENT, 1);
        let mid = SIZE / 2;
        assert_eq!(c.get(mid + R_MIN as i32, mid), ACCENT.argb(), "the band");
        let edge = c.get(mid + R_MIN as i32 + 1, mid);
        assert_eq!(edge >> 24, 0xFF, "the band meets its edge: {edge:08x}");
        assert!((edge >> 16 & 0xFF) > 0x31, "white in it: {edge:08x}");
        assert_eq!(c.get(mid + R_MIN as i32 + 3, mid), 0, "outside the ring");
        assert_eq!(c.get(mid, mid), 0, "inside it");
    }

    #[test]
    fn the_rings_grow_fade_and_are_gone_at_the_end() {
        assert_eq!(shown(0.0).len(), 1, "the second ring waits");
        let mid = shown(0.5);
        assert_eq!(mid.len(), 2);
        assert!(mid[0].0 > mid[1].0, "the first ring is further out");
        assert!(mid[0].1 < mid[1].1, "and fainter");
        assert!(shown(1.0).is_empty());
        let empty = rings(1.0, ACCENT, 1);
        assert!(empty.pixels.iter().all(|&p| p == 0));
        assert_ne!(fnv(&rings(0.2, ACCENT, 1)), fnv(&rings(0.5, ACCENT, 1)));
    }

    #[test]
    fn a_held_fingers_ring_closes_clockwise_from_the_top() {
        let c = closing(0.5, ACCENT, 1);
        let (mid, r) = (SIZE / 2, R_HOLD as i32);
        assert_eq!(c.get(mid + r, mid), ACCENT.argb(), "a quarter turn is drawn");
        assert_eq!(c.get(mid - r, mid), 0, "three quarters are not");
        assert_eq!(closing(1.0, ACCENT, 1).get(mid - r, mid), ACCENT.argb());
    }

    #[test]
    fn rings_pin_under_every_interface_at_scale_1_and_2() {
        let mut got = Vec::new();
        for i in Interface::ALL {
            let accent = interfaces::theme_for(i).colors.hilight;
            for t in [0.1, 0.4, 0.8] {
                for d in [1, 2] {
                    got.push((format!("{i:?} {t} {d}"), fnv(&rings(t, accent, d))));
                }
            }
            for t in [0.4, 1.0] {
                for d in [1, 2] {
                    got.push((format!("{i:?} hold {t} {d}"), fnv(&closing(t, accent, d))));
                }
            }
        }
        crate::pins::check("locate_rings", &got);
    }
}
