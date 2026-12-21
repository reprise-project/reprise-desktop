//! The administrator shield, 12x14: a shield quartered blue and gold under a dark rim, grey when
//! greyed. A push button, message-box button, link or command-bar command that asks for an
//! administrator draws it before its label, a task-pane or menu row in its icon slot.

use crate::raster::Canvas;
use crate::shape::{self, polygon, premul};
use crate::theme::Color;

pub const W: i32 = 12;
pub const H: i32 = 14;

const RIM: [(f64, f64); 8] = [
    (0.0, 1.0),
    (6.0, 0.0),
    (12.0, 1.0),
    (12.0, 7.0),
    (10.5, 10.5),
    (6.0, 14.0),
    (1.5, 10.5),
    (0.0, 7.0),
];
/// The face inside the rim, a design pixel in from it.
const FACE: [(f64, f64); 8] = [
    (1.0, 1.85),
    (6.0, 1.0),
    (11.0, 1.85),
    (11.0, 6.9),
    (9.7, 9.9),
    (6.0, 12.6),
    (2.3, 9.9),
    (1.0, 6.9),
];
/// Where the quarters meet, in design pixels.
const SPLIT: (f64, f64) = (6.0, 6.0);

const OUTLINE: Color = Color::rgb(0x2a, 0x2c, 0x3a);
const BLUE: Color = Color::rgb(0x2a, 0x62, 0xc8);
const GOLD: Color = Color::rgb(0xf2, 0xc2, 0x2e);
const OUTLINE_OFF: Color = Color::rgb(0x80, 0x80, 0x80);
const DARK_OFF: Color = Color::rgb(0x9c, 0x9c, 0x9c);
const LIGHT_OFF: Color = Color::rgb(0xd0, 0xd0, 0xd0);

/// The shield at `d` device pixels per design pixel, in colour while `enabled`.
pub fn draw(enabled: bool, d: i32) -> Canvas {
    let k = f64::from(d.max(1));
    let scaled = |pts: &[(f64, f64)]| -> Vec<(f64, f64)> {
        pts.iter().map(|&(x, y)| (x * k, y * k)).collect()
    };
    let (rim, face) = (scaled(&RIM), scaled(&FACE));
    let (outline, dark, light) = match enabled {
        true => (OUTLINE, BLUE, GOLD),
        false => (OUTLINE_OFF, DARK_OFF, LIGHT_OFF),
    };
    shape::draw(W, H, d, |x, y| {
        let cover = polygon(x, y, &rim);
        if cover == 0.0 {
            return shape::CLEAR;
        }
        let left = x + 0.5 < SPLIT.0 * k;
        let top = y + 0.5 < SPLIT.1 * k;
        let quarter = if left == top { dark } else { light };
        let px = shape::mix(
            premul(outline, 255),
            premul(quarter, 255),
            polygon(x, y, &face),
        );
        shape::scale(px, cover)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pins::fnv;

    fn rgb(c: &Canvas, x: i32, y: i32) -> u32 {
        c.get(x, y) & 0xFF_FFFF
    }

    #[test]
    fn the_shield_is_clear_beside_its_tip_and_quartered_inside_its_rim() {
        for d in [1, 2] {
            let c = draw(true, d);
            assert_eq!((c.width, c.height), ((W * d) as u32, (H * d) as u32));
            assert_eq!(c.get(0, H * d - 1), 0, "beside the tip");
            assert_eq!(c.get(W * d - 1, H * d - 1), 0);
            let at = |x: i32, y: i32| rgb(&c, x * d, y * d);
            assert_eq!(at(3, 4), BLUE.argb() & 0xFF_FFFF, "top left");
            assert_eq!(at(8, 4), GOLD.argb() & 0xFF_FFFF, "top right");
            assert_eq!(at(3, 8), GOLD.argb() & 0xFF_FFFF, "bottom left");
            assert_eq!(at(8, 8), BLUE.argb() & 0xFF_FFFF, "bottom right");
            assert_eq!(c.get(0, 4 * d), OUTLINE.argb(), "the rim");
        }
    }

    #[test]
    fn a_greyed_shield_holds_only_greys() {
        let c = draw(false, 1);
        for y in 0..H {
            for x in 0..W {
                let [_, r, g, b] = c.get(x, y).to_be_bytes();
                assert!(r == g && g == b, "({x}, {y}) is grey");
            }
        }
        assert_ne!(fnv(&c), fnv(&draw(true, 1)));
    }

    #[test]
    fn sloped_edges_are_soft_at_scale_2() {
        let c = draw(true, 2);
        let partial = (0..W * 2).any(|x| {
            let a = c.get(x, 1) >> 24;
            a > 0 && a < 0xFF
        });
        assert!(partial, "partial alpha along the rim's top");
    }

    #[test]
    fn pins_each_state_at_scale_1_and_2() {
        let got: Vec<_> = [true, false]
            .into_iter()
            .flat_map(|on| [1, 2].map(|d| (format!("enabled={on} {d}"), fnv(&draw(on, d)))))
            .collect();
        crate::pins::check("art/shield", &got);
    }
}
