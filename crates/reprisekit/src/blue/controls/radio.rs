//! The radio button's [`Part::Radio`] atlas, in the scheme's radio faces: a rim round a well shaded
//! diagonally. Hot rings the well with a band round a pale core; greyed is a thinner rim round a
//! clear well. A button grown with the text ([`sided`]) keeps its rim and Hot band widths; the dot
//! grows with it.

use super::checkbox::{Well, solid};
use crate::blue::Tone;
use crate::blue::scheme::{Face, RadioFaces};
use crate::shape::{Px, Stops, centre, draw, ellipse, mix, over, scale, shares};
use crate::style::{CHECK_STATES, Check, Layout, Part, PartImage, State};
use crate::theme::Color;

const SIZE: i32 = 13;

/// The disc's radius, and the well's inside the rim.
const R: f64 = 6.5;
const WELL_R: f64 = 5.4;

/// The well's radius inside a greyed radio's thinner rim.
const GREYED_WELL_R: f64 = 5.5;

/// The pale core inside the Hot band.
const HOT_CORE_R: f64 = 3.5;

/// The dot's radius, and how far up and left of the middle its light sits.
const DOT_R: f64 = 2.6;
const DOT_LIGHT_AT: f64 = 1.0;

/// How much of white lights the dot at its light, and of black shades it at
/// its far edge.
const DOT_LIGHT: f64 = 0.3;
const DOT_SHADE: f64 = 0.3;

const CHECKS: [Check; 2] = [Check::Unchecked, Check::Checked];

pub(super) fn parts(v: Tone, d: i32) -> Vec<(Part, PartImage)> {
    vec![(Part::Radio, radio(v, d))]
}

fn radio(v: Tone, d: i32) -> PartImage {
    sided(v, SIZE, d)
}

pub(super) fn sided(v: Tone, side: i32, d: i32) -> PartImage {
    let faces = &v.scheme().radio;
    let frames: Vec<Frame> = CHECKS
        .iter()
        .flat_map(|&check| CHECK_STATES.map(|state| Frame::new(faces, check, state, side)))
        .collect();
    let a = draw(side, side * frames.len() as i32, d, |x, y| {
        let i = y as i32 / (side * d);
        frames[i as usize].paint(x, y - f64::from(i * side * d), d)
    });
    let mut img = PartImage::new_check(a, &CHECKS, Layout::Vertical).at_scale(d);
    img.true_size = true;
    img
}

struct Frame {
    side: i32,
    rim: Px,
    well: Option<Well>,
    well_r: f64,
    hot: bool,
    dot: Option<(Px, bool)>,
}

impl Frame {
    fn new(f: &RadioFaces, check: Check, state: State, side: i32) -> Frame {
        let face = face(f, check, state);
        let greyed = state == State::Disabled;
        Frame {
            side,
            rim: solid(face.rim),
            well: Well::of(face.down, 2),
            well_r: if greyed { GREYED_WELL_R } else { WELL_R },
            hot: state == State::Hot,
            dot: match check {
                Check::Checked => face.mark.map(|c| (solid(c), !greyed)),
                _ => None,
            },
        }
    }

    fn paint(&self, x: f64, y: f64, d: i32) -> Px {
        let k = f64::from(d);
        // Rings keep their width as the disc grows past 13 px; the dot grows with it.
        let (grow, g) = (f64::from(self.side - SIZE) / 2.0, f64::from(self.side) / f64::from(SIZE));
        let r = R + grow;
        let disc = |rad: f64| ellipse(x, y, r * k, r * k, rad * k, rad * k);
        let (outer, inner) = (disc(r), disc(self.well_r + grow));
        let (cx, cy) = (centre(x as i32, d), centre(y as i32, d));
        let base = match self.well {
            None => shares(&[(self.rim, outer - inner)]),
            Some(well) => {
                let shade = well.diagonal(cx, cy, self.side);
                if self.hot {
                    let core = disc(HOT_CORE_R + grow);
                    shares(&[(self.rim, outer - inner), (shade, inner - core), (well.mid, core)])
                } else {
                    shares(&[(self.rim, outer - inner), (shade, inner)])
                }
            }
        };
        let Some((ink, shaded)) = self.dot else {
            return base;
        };
        let ink = if shaded { dot_shade(ink, cx, cy, self.side, g) } else { ink };
        over(scale(ink, disc(DOT_R * g)), base)
    }
}

/// At (`cx`, `cy`) in design px on a disc `side` px across, its dot grown `g` times: lit toward
/// white up and left of the middle, shaded toward black at its far edge.
fn dot_shade(ink: Px, cx: f64, cy: f64, side: i32, g: f64) -> Px {
    let mid = f64::from(side - 1) / 2.0;
    let (r, at) = (DOT_R * g, DOT_LIGHT_AT * g);
    let light = mid - at;
    let t = (cx - light).hypot(cy - light) / (r + at * std::f64::consts::SQRT_2);
    let white = solid(Color::rgb(0xFF, 0xFF, 0xFF));
    let black = solid(Color::rgb(0, 0, 0));
    Stops(&[(0.0, mix(ink, white, DOT_LIGHT)), (0.5, ink), (1.0, mix(ink, black, DOT_SHADE))]).at(t)
}

fn face(f: &RadioFaces, check: Check, state: State) -> &Face {
    match (check, state) {
        (Check::Checked, State::Hot) => &f.hot_checked,
        (Check::Checked, State::Pressed) => &f.pressed_checked,
        (Check::Checked, State::Disabled) => &f.disabled_checked,
        (Check::Checked, _) => &f.normal_checked,
        (_, State::Hot) => &f.hot,
        (_, State::Pressed) => &f.pressed,
        (_, State::Disabled) => &f.disabled,
        _ => &f.normal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fnv(img: &PartImage) -> u64 {
        crate::pins::fnv(&img.atlas)
    }

    #[test]
    fn radio_pins_at_scale_1_and_2() {
        let got: Vec<_> = Tone::ALL
            .into_iter()
            .flat_map(|v| [1, 2].map(|d| (format!("{v:?} {d}"), fnv(&radio(v, d)))))
            .collect();
        crate::pins::check("blue/radio", &got);
    }
}
