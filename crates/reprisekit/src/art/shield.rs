//! The administrator shield, 12x14, grey when greyed. A push button, message-box button, link or
//! command-bar command that asks for an administrator draws it before its label, a task-pane or
//! menu row in its icon slot.

use crate::raster::{Canvas, Rect};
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
pub(super) fn draw(enabled: bool, d: i32) -> Canvas {
    let k = f64::from(d);
    let (rim, face) = (shape::scaled(&RIM, k), shape::scaled(&FACE, k));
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
        let px = shape::mix(premul(outline, 255), premul(quarter, 255), polygon(x, y, &face));
        shape::scale(px, cover)
    })
}

/// The shield in the middle of `slot`, at `g` canvas pixels per design pixel.
pub fn draw_in(c: &mut Canvas, slot: Rect, enabled: bool, g: i32) {
    let cs = c.scale();
    let (x, y) = (slot.x + (slot.width - W * g) / 2, slot.y + (slot.height - H * g) / 2);
    c.blit_over(x, y, &draw(enabled, g * cs).at_scale(cs));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pins::fnv;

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
    fn a_program_draws_it_as_sharp_as_the_desktop_does() {
        let slot = Rect::new(2, 1, 20, 18);
        let drawn = |mut c: Canvas, slot, g| {
            draw_in(&mut c, slot, true, g);
            c.pixels
        };
        let program = drawn(Canvas::with_scale(24, 20, 2), slot, 1);
        assert_eq!(program, drawn(Canvas::new(48, 40), slot.scaled(2), 2));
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
