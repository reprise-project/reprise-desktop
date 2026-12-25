//! The group box's [`Part::GroupBox`] atlas: a one-pixel line with its corners rounded over
//! [`RADIUS`] and nothing behind it. A disabled group box draws the same frame.

use crate::blue::Tone;
use crate::blue::scheme::Face;
use crate::raster::Insets;
use crate::shape::{CLEAR, Px, draw, premul, ringed};
use crate::style::{Layout, Part, PartImage, State};

const CORNER: i32 = 3;

const FRAME_SIZE: i32 = CORNER * 2 + 1;

const RADIUS: f64 = 3.0;

pub(super) fn parts(v: Tone, d: i32) -> Vec<(Part, PartImage)> {
    let states = [State::Normal, State::Disabled];
    let ring = frame(&v.scheme().group_box, d);
    let side = FRAME_SIZE * d;
    let a = draw(FRAME_SIZE, FRAME_SIZE * states.len() as i32, d, |x, y| {
        ring[((y as i32 % side) * side + x as i32) as usize]
    });
    let mut img = PartImage::new(a, &states, Layout::Vertical)
        .sizing(Insets::new(CORNER, CORNER, CORNER, CORNER))
        .at_scale(d);
    img.border_only = true;
    vec![(Part::GroupBox, img)]
}

fn frame(face: &Face, d: i32) -> Vec<Px> {
    let line = premul(face.rim, 255);
    ringed(FRAME_SIZE, FRAME_SIZE, RADIUS, 1, d, |_, _, ring| match ring {
        0 => line,
        _ => CLEAR,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::pins::fnv;

    fn atlas(v: Tone, d: i32) -> PartImage {
        parts(v, d).remove(0).1
    }

    #[test]
    fn group_box_pins_at_scale_1_and_2() {
        let got: Vec<_> = Tone::ALL
            .into_iter()
            .flat_map(|v| [1, 2].map(|d| (format!("{v:?} {d}"), fnv(&atlas(v, d).atlas))))
            .collect();
        crate::pins::check("blue/group_box", &got);
    }
}
