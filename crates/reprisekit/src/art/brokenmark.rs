//! The mark of a link whose target is gone: a red disc with a white cross over an icon's bottom
//! right corner.

use crate::raster::Canvas;
use crate::shape::{self, ellipse, over, premul, stroke};
use crate::theme::Color;

const DISC: Color = Color::rgb(0xc8, 0x28, 0x22);
const RIM: Color = Color::rgb(0xff, 0xff, 0xff);
const CROSS: Color = Color::rgb(0xff, 0xff, 0xff);

/// The mark's side on an icon `width` wide, in logical px: half a 16 px icon, a third of a 48 px one.
fn side(width: i32) -> i32 {
    (width * 3 / 8).clamp(8, 16)
}

/// The mark `side` px across at `d` device px a px.
fn mark(side: i32, d: i32) -> Canvas {
    let s = f64::from(side * d);
    let (mid, rim) = (s / 2.0, s / 10.0);
    let (near, far) = (s * 0.32, s * 0.68);
    let arms = [[(near, near), (far, far)], [(near, far), (far, near)]];
    shape::draw(side, side, d, |x, y| {
        let disc = |r: f64| ellipse(x, y, mid, mid, r, r);
        let cross = (arms.iter()).fold(0.0, |most: f64, arm| most.max(stroke(x, y, arm, s / 7.0)));
        let rimmed = over(
            shape::scale(premul(DISC, 255), disc(mid - rim)),
            shape::scale(premul(RIM, 255), disc(mid)),
        );
        over(shape::scale(premul(CROSS, 255), cross), rimmed)
    })
}

/// `icon` with the mark over its bottom right corner.
pub fn put_on(icon: &mut Canvas) {
    put_on_at(icon, icon.scale());
}

/// [`put_on`] for an icon drawn at `d` device px a logical px, whatever its canvas's own scale.
pub fn put_on_at(icon: &mut Canvas, d: i32) {
    let (w, h) = icon.device_size();
    let mark = mark(side(w as i32 / d), d);
    let (mw, mh) = (mark.width.min(w), mark.height.min(h));
    for y in 0..mh {
        for x in 0..mw {
            let at = ((h - mh + y) * w + w - mw + x) as usize;
            let top = shape::unpack(mark.pixels[(y * mark.width + x) as usize]);
            icon.pixels[at] = shape::pack(over(top, shape::unpack(icon.pixels[at])));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_covers_the_bottom_right_corner_and_leaves_the_rest() {
        let mut got = Vec::new();
        for (px, scale) in [(16, 1), (16, 2), (32, 1), (32, 2), (48, 1)] {
            let mut icon = Canvas::with_scale(px, px, scale);
            icon.pixels.fill(0xff40_80c0);
            put_on(&mut icon);
            let (w, _) = icon.device_size();
            let at = |x: u32, y: u32| icon.pixels[(y * w + x) as usize];
            let side = side(px as i32) as u32 * scale as u32;
            assert_eq!(at(0, 0), 0xff40_80c0, "{px} at {scale}: the icon stays");
            assert_eq!(at(w - side - 1, w - 1), 0xff40_80c0, "{px} at {scale}");
            assert_eq!(at(w - 1, w - 1), 0xff40_80c0, "{px} at {scale}: round");
            let middle = at(w - side / 2, w - side / 2);
            assert!(
                middle >> 8 & 0xff > 200,
                "{px} at {scale}: the cross, {middle:08x}"
            );
            got.push((format!("{px}@{scale}"), crate::pins::fnv(&icon)));
        }
        crate::pins::check("art/brokenmark", &got);
    }

    #[test]
    fn an_icon_of_device_pixels_gets_the_mark_of_its_output_scale() {
        let mut scaled = Canvas::with_scale(32, 32, 2);
        let mut device = Canvas::new(64, 64);
        put_on(&mut scaled);
        put_on_at(&mut device, 2);
        assert!(device.pixels == scaled.pixels);
    }
}
