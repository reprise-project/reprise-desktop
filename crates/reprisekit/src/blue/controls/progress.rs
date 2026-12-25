//! The progress bar's `ProgressBar` and `ProgressChunk` atlases. [`crate::look::styled::progress`]
//! steps the chunk across the fill and stretches it to the bar's height, since a nine-grid atlas
//! cannot repeat one axis while stretching the other.

use crate::blue::scheme::{Face, stops};
use crate::blue::{Tone, Variant};
use crate::raster::{Canvas, Fill, Insets};
use crate::shape::{CLEAR, Stops, centre, draw, mix, ringed, smooth};
use crate::style::{Layout, Part, PartImage, State};

const SIDE: i32 = 4;
const END: i32 = 3;
const TROUGH_W: i32 = 9;
const TROUGH_H: i32 = 19;
const RADIUS: f64 = 3.0;
const RINGS: usize = 3;

/// The fill's content rect: flush with the left border, between the top and bottom ones, and two
/// columns into the right border, painting over it wherever it runs there.
const FILL_LEFT: i32 = SIDE;
const FILL_TOP: i32 = END;
const FILL_RIGHT: i32 = 2;
const FILL_BOTTOM: i32 = END;

const BLOCK_W: i32 = 6;
const BLOCK_H: i32 = 7;

/// After each of `v`'s blocks, where the trough shows.
fn gap(v: Tone) -> i32 {
    match v.variant {
        Variant::Slate
        | Variant::Sapphire
        | Variant::Obsidian
        | Variant::Cobalt
        | Variant::Carbon => 1,
        Variant::Blue | Variant::Olive | Variant::Silver | Variant::Ember | Variant::Steel => 2,
    }
}

pub(super) fn parts(v: Tone, d: i32) -> Vec<(Part, PartImage)> {
    let s = v.scheme();
    let states = [State::Normal, State::Disabled];

    let troughs = Canvas::stacked(&states.map(|_| trough(&s.progress_bar, d)));
    let bar = PartImage::new(troughs, &states, Layout::Vertical)
        .sizing(Insets::new(SIDE, END, SIDE, END))
        .fill(Fill::Tile)
        .content(Insets::new(FILL_LEFT, FILL_TOP, FILL_RIGHT, FILL_BOTTOM))
        .at_scale(d);

    let blocks = Canvas::stacked(&states.map(|_| block(&s.progress_chunk, gap(v), d)));
    // Default zero sizing and `Fill::Stretch`: the drawer asks for one block
    // at a time and the frame stretches to that call's height.
    let chunk = PartImage::new(blocks, &states, Layout::Vertical).at_scale(d);

    vec![(Part::ProgressBar, bar), (Part::ProgressChunk, chunk)]
}

/// Ring `i` on the top and left takes row `i`'s colour from the face's profile down the trough, on
/// the bottom and right that of row `i` from the bottom. Near the top-right and bottom-left corners
/// the two blend by which side is closer.
fn trough(f: &Face, d: i32) -> Canvas {
    let down = stops(f.down);
    let down = Stops(&down);
    let h = f64::from(TROUGH_H);
    let (right, bottom) = (f64::from(TROUGH_W - 1), h - 1.0);
    let row = |r: f64| down.at((r + 0.5) / h);
    let fill = row(bottom / 2.0);
    let px = ringed(TROUGH_W, TROUGH_H, RADIUS, RINGS, d, |x, y, i| {
        if i == RINGS {
            return fill;
        }
        let i = i as f64;
        let (near, far) = (x.min(y), (right - x).min(bottom - y));
        let k = smooth(0.5 + (far - near) / 2.0);
        mix(row(bottom - i), row(i), k)
    });
    let wd = TROUGH_W * d;
    draw(TROUGH_W, TROUGH_H, d, |x, y| px[(y as i32 * wd + x as i32) as usize])
}

fn block(f: &Face, gap: i32, d: i32) -> Canvas {
    let down = stops(f.down);
    let down = Stops(&down);
    draw(BLOCK_W + gap, BLOCK_H, d, |x, y| {
        if x as i32 >= BLOCK_W * d {
            return CLEAR;
        }
        down.at((centre(y as i32, d) + 0.5) / f64::from(BLOCK_H))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::widgets::draw_progress;
    use crate::raster::Rect;
    use crate::theme::Color;

    use crate::pins::fnv;

    fn part(v: Tone, d: i32, p: Part) -> PartImage {
        parts(v, d).into_iter().find(|(q, _)| *q == p).unwrap().1
    }

    fn bar(v: Tone, h: i32, fraction: f64, s: i32) -> Canvas {
        let theme = crate::interfaces::blue_theme_in(v.variant, v.dark).scaled(s);
        let mut c = Canvas::new((110 * s) as u32, ((h + 6) * s) as u32);
        c.fill_rect(Rect::new(0, 0, 110 * s, (h + 6) * s), Color::rgb(0xEC, 0xE9, 0xD8));
        let r = Rect::new(3, 3, 101, h);
        draw_progress(&mut c, &theme.paint(), r, fraction, true);
        c
    }

    #[test]
    fn progress_parts_pin_at_scale_1_and_2() {
        let mut got = Vec::new();
        for v in Tone::ALL {
            for d in [1, 2] {
                for p in [Part::ProgressBar, Part::ProgressChunk] {
                    got.push((format!("{v:?} {p:?} {d}"), fnv(&part(v, d, p).atlas)));
                }
            }
        }
        crate::pins::check("blue/progress", &got);
    }

    #[test]
    fn a_bar_at_scale_2_fills_as_far_as_at_scale_1() {
        for v in Tone::ALL {
            let filled = |s: i32| {
                let (full, empty) = (bar(v, 16, 0.5, s), bar(v, 16, 0.0, s));
                let y = (3 + 8) * s;
                (0..110 * s).filter(|&x| full.get(x, y) != empty.get(x, y)).count()
            };
            let one = filled(1);
            assert!(one > 30, "{v:?}: half the bar fills");
            assert_eq!(filled(2), 2 * one, "{v:?}");
        }
    }
}
