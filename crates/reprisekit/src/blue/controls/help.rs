//! The dialog caption's ? box, [`Part::HelpButton`], which never disables, so it carries no
//! Disabled frame. Sizes below are design px.

use crate::blue::Tone;
use crate::blue::scheme::{Face, stops};
use crate::raster::Canvas;
use crate::shape::{self, Px, Stops};
use crate::style::{Layout, Part, PartImage, State};

const S: i32 = 21;

const CORNER_R: f64 = 2.75;

const STROKE: f64 = 2.0;

const CURL_CENTRE: (f64, f64) = (10.5, 8.0);

const CURL_R: f64 = 3.0;

/// Degrees from three o'clock, counter-clockwise: from nine o'clock over the top to past three.
const CURL_FROM: f64 = 180.0;
const CURL_TO: f64 = -40.0;

const CURL_STEPS: usize = 16;

const NECK: (f64, f64) = (10.0, 12.0);
const STEM_END: (f64, f64) = (10.0, 14.0);

const DOT: (f64, f64, f64) = (9.0, 15.0, 2.0);

fn frames(v: Tone) -> [(State, &'static Face); 4] {
    let f = &v.scheme().help_button;
    [
        (State::Normal, &f.normal),
        (State::Hot, &f.hot),
        (State::Pressed, &f.pressed),
        (State::Inactive, &f.inactive),
    ]
}

pub(super) fn parts(v: Tone, scale: i32) -> Vec<(Part, PartImage)> {
    parts_sized(v, scale, S)
}

pub(in crate::blue) fn parts_sized(v: Tone, scale: i32, side: i32) -> Vec<(Part, PartImage)> {
    let frames = frames(v);
    let px = side * scale;
    let mut a = Canvas::new(px as u32, (px * frames.len() as i32) as u32);
    for (i, (_, face)) in frames.iter().enumerate() {
        a.blit_over(0, i as i32 * px, &help_box(face, scale, side));
    }
    let states: Vec<State> = frames.iter().map(|(s, _)| *s).collect();
    let mut img = PartImage::new(a, &states, Layout::Vertical).at_scale(scale);
    img.true_size = true;
    vec![(Part::HelpButton, img)]
}

/// `side` design px square: the mark and the corners grow with it, the rim stays 1 px.
fn help_box(face: &Face, d: i32, side: i32) -> Canvas {
    let rim = shape::premul(face.rim, 255);
    let down = stops(face.down);
    let across = stops(face.across);
    let fill = Fill::new(&down, &across);
    let grow = f64::from(side) / f64::from(S);
    let px = shape::ringed(side, side, CORNER_R * grow, 1, d, |x, y, ring| match ring {
        0 => rim,
        _ => fill.at(x / grow, y / grow),
    });
    let mark = face.mark.map(|c| shape::premul(c, 255));
    let k = f64::from(d) * grow;
    let curl = question_line(k);
    let w = side * d;
    shape::draw(side, side, d, |x, y| {
        let under = px[(y as i32 * w + x as i32) as usize];
        match mark {
            Some(ink) => shape::over(shape::scale(ink, question(x, y, k, &curl)), under),
            None => under,
        }
    })
}

struct Fill<'a> {
    down: Stops<'a>,
    across: Stops<'a>,
    mid: Px,
}

impl<'a> Fill<'a> {
    fn new(down: &'a [(f64, Px)], across: &'a [(f64, Px)]) -> Fill<'a> {
        let (down, across) = (Stops(down), Stops(across));
        let mid = shape::mix(down.at(0.5), across.at(0.5), 0.5);
        Fill { down, across, mid }
    }

    /// The profiles' first and last pixels are the rim, so the fill reads them from the ring
    /// inside it inward.
    fn at(&self, x: f64, y: f64) -> Px {
        let t = |v: f64| ((v + 0.5) / f64::from(S)).clamp(1.5 / 21.0, 19.5 / 21.0);
        let (a, b, m) = (self.down.at(t(y)).1, self.across.at(t(x)).1, self.mid.1);
        let c = |i: usize| (a[i] + b[i] - m[i]).clamp(0.0, 255.0);
        (255.0, [c(0), c(1), c(2)])
    }
}

/// One line through device px at `k` device px per design px.
fn question_line(k: f64) -> Vec<(f64, f64)> {
    let (cx, cy) = CURL_CENTRE;
    let mut pts: Vec<(f64, f64)> = (0..=CURL_STEPS)
        .map(|i| {
            let a = (CURL_FROM + (CURL_TO - CURL_FROM) * i as f64 / CURL_STEPS as f64).to_radians();
            ((cx + CURL_R * a.cos()) * k, (cy - CURL_R * a.sin()) * k)
        })
        .collect();
    pts.push((NECK.0 * k, NECK.1 * k));
    pts.push((STEM_END.0 * k, STEM_END.1 * k));
    pts
}

fn question(x: f64, y: f64, k: f64, curl: &[(f64, f64)]) -> f64 {
    let (dx, dy, ds) = DOT;
    let line = shape::stroke(x, y, curl, STROKE * k);
    let dot = shape::rounded(x - dx * k, y - dy * k, ds * k, ds * k, 0.0);
    line.max(dot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blue::Variant;

    use crate::pins::fnv;

    fn alpha(p: u32) -> u32 {
        p >> 24
    }

    fn each(d: i32) -> Vec<(Tone, State, Canvas)> {
        let mut out = Vec::new();
        for v in Tone::ALL {
            for (state, face) in frames(v) {
                out.push((v, state, help_box(face, d, S)));
            }
        }
        out
    }

    #[test]
    fn help_box_pins_at_scale_1_and_2() {
        let got: Vec<_> = [1, 2]
            .into_iter()
            .flat_map(|d| {
                each(d).into_iter().map(move |(v, s, c)| (format!("{v:?} {s:?} {d}"), fnv(&c)))
            })
            .collect();
        crate::pins::check("blue/help_box", &got);
    }

    #[test]
    fn a_grown_box_is_its_side_with_clear_corners_smooth_at_2() {
        for side in [28, 34] {
            for d in [1, 2] {
                let (_, img) = parts_sized(Variant::Blue.into(), d, side).remove(0);
                let n = side * d;
                assert_eq!((img.atlas.width, img.atlas.height), (n as u32, (4 * n) as u32));
                for i in 0..4 {
                    let at = |x: i32, y: i32| alpha(img.atlas.get(x, i * n + y));
                    for (x, y) in [(0, 0), (n - 1, 0), (0, n - 1), (n - 1, n - 1)] {
                        assert!(at(x, y) < 32, "frame {i} {side} at {d}: ({x}, {y})");
                    }
                    let partial = (0..4 * d)
                        .flat_map(|y| (0..4 * d).map(move |x| (x, y)))
                        .filter(|&(x, y)| (1..255).contains(&at(x, y)))
                        .count();
                    assert!(partial >= 2, "frame {i} {side} at {d}: corner smooths");
                }
            }
        }
    }

    #[test]
    fn grown_help_box_pins_at_scale_1_and_2() {
        let mut got = Vec::new();
        for v in Tone::ALL {
            for (state, face) in frames(v) {
                for side in [28, 34] {
                    for d in [1, 2] {
                        let c = help_box(face, d, side);
                        got.push((format!("{v:?} {state:?} {side} {d}"), fnv(&c)));
                    }
                }
            }
        }
        crate::pins::check("blue/help_box_grown", &got);
    }
}
