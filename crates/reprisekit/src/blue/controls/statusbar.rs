//! A status bar's parts. The bar shades down by the scheme's `status_bar.down`; across, its ends
//! differ by `status_bar.across`, and one column between them stretches.
//!
//! A pane is its divider alone: a translucent black shadow line, so it follows the bar's own
//! shading, and a white line after it where the scheme gives a second colour across.

use crate::blue::Tone;
use crate::blue::scheme::{Face, stops};
use crate::raster::{Canvas, Insets};
use crate::shape::{CLEAR, Px, Stops, centre, draw, premul};
use crate::style::{Layout, Part, PartImage, State};
use crate::theme::Color;

/// The bar's frame: its left end, one middle column, its right end.
const LEFT: i32 = 50;
const RIGHT: i32 = 17;
const BAR_W: i32 = LEFT + 1 + RIGHT;
const BAR_H: i32 = 23;
/// The rows that keep their own shading; the flat run between them stretches for a bar of another
/// height.
const TOP: i32 = 5;
const BOTTOM: i32 = 9;
/// Where the face's flat run is read, as a share of the bar's height: the ends' colours are offsets
/// from it.
const FLAT_AT: f64 = 0.5;
/// A pane's frame: one clear column and its divider's two columns.
const PANE_W: i32 = 3;
const DIVIDER: i32 = 2;
const DIVIDER_TOP: i32 = 4;
const DIVIDER_BOTTOM: i32 = 20;
/// From the bar's top to a pane's icon and text box: two rows lower than on Classic's bar.
const CONTENT_TOP: i32 = 4;
/// From the bar's bottom to a pane's icon box, which on a 23 px bar is the 16 px icon's own rows.
const CONTENT_BOTTOM: i32 = 3;

pub(super) fn parts(v: Tone, d: i32) -> Vec<(Part, PartImage)> {
    let s = v.scheme();
    let bar = PartImage::new(bar(&s.status_bar, d), &[State::Normal], Layout::Vertical)
        .sizing(Insets::new(LEFT, TOP, RIGHT, BOTTOM))
        .at_scale(d);
    let pane =
        PartImage::new(pane(&s.status_pane, &s.status_bar, d), &[State::Normal], Layout::Vertical)
            .sizing(Insets::new(0, TOP, DIVIDER, BOTTOM))
            .content(Insets::new(0, CONTENT_TOP, 0, CONTENT_BOTTOM))
            .at_scale(d);
    vec![(Part::StatusBar, bar), (Part::StatusPane, pane)]
}

/// `a` plus `k` of the step from `from` to `to`, channel by channel.
fn shift(a: Px, from: Px, to: Px, k: f64) -> Px {
    (a.0, std::array::from_fn(|i| a.1[i] + (to.1[i] - from.1[i]) * k))
}

/// Each device row takes the face's colour at its own middle, the top line and the last row held as
/// whole design rows so they stay crisp; the ends shift that colour by how far they differ from the
/// flat run.
fn bar(f: &Face, d: i32) -> Canvas {
    let down = stops(f.down);
    let across = stops(f.across);
    let (down, across) = (Stops(&down), Stops(&across));
    let h = f64::from(BAR_H);
    let flat = down.at(FLAT_AT);
    let (left, right) = (across.at(0.0), across.at(1.0));
    draw(BAR_W, BAR_H, d, |x, y| {
        let (u, v) = (centre(x as i32, d), centre(y as i32, d));
        // The top line holds row 0's colour, the last row its own; the
        // rows between run the gradient, kept clear of both.
        let row = if v < 0.5 {
            0.0
        } else if v > h - 1.5 {
            h - 1.0
        } else {
            v.clamp(1.0, h - 2.0)
        };
        let px = down.at((row + 0.5) / h);
        let l = 1.0 - u / f64::from(LEFT - 1);
        let r = (u - f64::from(LEFT)) / f64::from(RIGHT);
        if l > 0.0 {
            shift(px, flat, left, l.min(1.0))
        } else if r > 0.0 {
            shift(px, flat, right, r.min(1.0))
        } else {
            px
        }
    })
}

/// The alpha of black that turns the bar's flat face into the scheme's shadow colour.
fn shadow_alpha(shadow: Color, face: Px) -> f64 {
    let luma = |c: [f64; 3]| 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
    let s = premul(shadow, 255).1;
    (255.0 * (1.0 - luma(s) / luma(face.1))).clamp(0.0, 255.0)
}

fn pane(p: &Face, bar: &Face, d: i32) -> Canvas {
    let face = Stops(&stops(bar.down)).at(FLAT_AT);
    let shadow = (shadow_alpha(p.across[0].1, face), [0.0; 3]);
    let light = match p.across {
        [_, .., (_, c)] => premul(*c, 255),
        _ => CLEAR,
    };
    draw(PANE_W, BAR_H, d, |x, y| {
        let (col, row) = (x as i32 / d, y as i32 / d);
        if !(DIVIDER_TOP..=DIVIDER_BOTTOM).contains(&row) {
            return CLEAR;
        }
        match col - (PANE_W - DIVIDER) {
            0 => shadow,
            1 => light,
            _ => CLEAR,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::pins::fnv;

    fn part(v: Tone, d: i32, p: Part) -> PartImage {
        parts(v, d).into_iter().find(|(q, _)| *q == p).unwrap().1
    }

    #[test]
    fn status_parts_pin_at_scale_1_and_2() {
        let mut got = Vec::new();
        for v in Tone::ALL {
            for d in [1, 2] {
                for p in [Part::StatusBar, Part::StatusPane] {
                    got.push((format!("{v:?} {p:?} {d}"), fnv(&part(v, d, p).atlas)));
                }
            }
        }
        crate::pins::check("blue/status_bar", &got);
    }
}
