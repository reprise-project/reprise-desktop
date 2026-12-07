//! A peak meter's inside in Blue: a ladder of short blocks shaded across like the scheme's
//! progress blocks, lit from the foot, the unlit ones faint; its hold lights the block it reaches.
//! A greyed meter keeps the shading without its colour.

use std::sync::Arc;

use super::Tone;
use super::scheme::stops;
use crate::perfart::{self, Peak, PeakPainter};
use crate::raster::Canvas;
use crate::shape::{Px, Stops, centre, mix, pack, premul};

/// A block and the gap over it, in design px.
const BLOCK: i32 = 2;
const GAP: i32 = 1;
/// How much of its colour an unlit block keeps over the paper.
const UNLIT: f64 = 0.18;

/// `p` at its own brightness with no colour.
fn grey((a, [r, g, b]): Px) -> Px {
    let y = 0.299 * r + 0.587 * g + 0.114 * b;
    (a, [y, y, y])
}

pub(super) fn painter(v: Tone) -> PeakPainter {
    let normal = stops(v.scheme().progress_chunk.normal.down);
    let disabled: Vec<_> = normal.iter().map(|&(t, px)| (t, grey(px))).collect();
    Arc::new(move |pk, cs, w, h, d| {
        let across = if pk.enabled { &normal } else { &disabled };
        paint(pk, Stops(across), premul(cs.window, 255), w, h, d)
    })
}

fn paint(pk: &Peak, across: Stops, paper: Px, w: i32, h: i32, d: i32) -> Canvas {
    let (dw, dh) = (w.max(1) * d, h.max(1) * d);
    let pitch = (BLOCK + GAP) * d;
    let block_of = |y: i32| (dh - 1 - y) / pitch;
    let in_block = |y: i32| (dh - 1 - y) % pitch < BLOCK * d;
    let top = f64::from(dh) * (1.0 - pk.level.clamp(0.0, 1.0));
    let held = pk
        .hold
        .map(|v| block_of(perfart::hold_rows(v, dh, d).start));
    let wf = f64::from(w.max(1));
    let mut c = Canvas::new(dw as u32, dh as u32);
    for y in 0..dh {
        let lit = match held == Some(block_of(y)) {
            true => 1.0,
            false => (f64::from(y) + 1.0 - top).clamp(0.0, 1.0),
        };
        for x in 0..dw {
            let px = match in_block(y) {
                true => {
                    let body = across.at((centre(x, d) + 0.5) / wf);
                    mix(mix(paper, body, UNLIT), body, lit)
                }
                false => paper,
            };
            c.put_raw(x, y, pack(px));
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blue::Variant;
    use crate::pins::fnv;

    const W: i32 = 5;
    const H: i32 = 60;

    fn drawn(v: Tone, level: f64, hold: Option<f64>, enabled: bool, d: i32) -> Canvas {
        let cs = v.scheme().system.colors();
        let pk = Peak {
            level,
            hold,
            enabled,
        };
        painter(v)(&pk, &cs, W, H, d)
    }

    const BLUE: Tone = Tone {
        variant: Variant::Blue,
        dark: false,
    };

    #[test]
    fn the_ladder_lights_from_the_foot_with_paper_between_its_blocks() {
        let paper = BLUE.scheme().system.colors().window.argb();
        for d in [1, 2] {
            let c = drawn(BLUE, 0.5, None, true, d);
            let mid = W / 2 * d;
            let foot = c.get(mid, H * d - 1);
            assert_ne!(foot, paper, "@{d}: the foot block is lit");
            let gap_row = H * d - 1 - BLOCK * d;
            assert_eq!(
                c.get(mid, gap_row),
                paper,
                "@{d}: paper over the foot block"
            );
            assert_eq!(
                c.get(mid, gap_row - GAP * d + 1),
                paper,
                "@{d}: the gap is {GAP} px tall"
            );
            assert_ne!(c.get(mid, 2), foot, "@{d}: unlit at the top");
            assert_ne!(c.get(mid, 2), paper, "@{d}: an unlit block still shows");
            assert_ne!(c.get(0, H * d - 1), foot, "@{d}: shaded across");
        }
    }

    #[test]
    fn a_hold_lights_its_block_and_a_greyed_meter_changes_colour() {
        for d in [1, 2] {
            let (plain, held) = (
                drawn(BLUE, 0.2, None, true, d),
                drawn(BLUE, 0.2, Some(0.8), true, d),
            );
            let mid = W / 2 * d;
            let changed: Vec<i32> = (0..H * d)
                .filter(|&y| plain.get(mid, y) != held.get(mid, y))
                .collect();
            assert_eq!(changed.len() as i32, BLOCK * d, "@{d}: one block");
            assert!(changed[0] < H * d * 3 / 10, "@{d}: near the hold");
            let off = drawn(BLUE, 0.5, None, false, d);
            let on = drawn(BLUE, 0.5, None, true, d);
            assert_ne!(off.get(mid, H * d - 1), on.get(mid, H * d - 1), "@{d}");
        }
    }

    #[test]
    fn the_ladder_is_pinned_per_scheme_at_scale_1_and_2() {
        let mut got = Vec::new();
        for variant in Variant::ALL {
            for dark in [false, true] {
                let v = Tone { variant, dark };
                for d in [1, 2] {
                    for (level, hold, on) in [
                        (0.0, None, true),
                        (0.45, None, true),
                        (1.0, None, true),
                        (0.3, Some(0.8), true),
                        (0.45, None, false),
                    ] {
                        let key = format!("{variant:?} {dark} {level} {hold:?} {on} @{d}");
                        got.push((key, fnv(&drawn(v, level, hold, on, d))));
                    }
                }
            }
        }
        crate::pins::check("blue/peak", &got);
    }
}
