//! The check box's [`Part::CheckBox`] atlas: twelve 13x13 frames, Unchecked,
//! Checked and Mixed in turn, each Normal, Hot, Pressed, Disabled.
//!
//! A 1 px rim round a diagonally shaded well. Hot adds a 2 px inner band
//! round a flat core. Disabled has a grey rim and a flat well, or a clear
//! one where the scheme's greyed face has no fill (silver). The tick has
//! 45 degree edges; the mixed mark is a 7x7 square 3 px in. A box grown with
//! the text ([`sided`]) keeps the rim and band widths; the tick and the mixed
//! square grow with it.

use crate::blue::Tone;
use crate::blue::scheme::{CheckBoxFaces, Face, Grad};
use crate::shape::{CLEAR, Px, Stops, centre, draw, over, polygon, premul, scale};
use crate::style::{CHECK_STATES, Check, Layout, Part, PartImage, State};
use crate::theme::Color;

const BOX: i32 = 13;

const HOT_BAND: i32 = 2;

/// The tick's and the mixed square's inset and side in a box `side` px square: 3 and 7 in a
/// 13 px box, the inset rounded so the mark stays centred.
fn mark_square(side: i32) -> (i32, i32) {
    let at = (6 * side + 13) / 26;
    (at, side - 2 * at)
}

/// The tick's outline in design px in a box `side` px square: a short left arm and a long right
/// arm, each column a whole number of px tall (3 in a 13 px box).
fn tick(side: i32) -> [(f64, f64); 6] {
    let (at, t) = mark_square(side);
    let h = (3 * t + 3) / 7;
    let (x0, x1, valley) = (f64::from(at), f64::from(at + t), f64::from(at + t - h));
    let (h, run) = (f64::from(h), f64::from(h) - 0.5);
    let rise = f64::from(t) - run;
    [
        (x0, valley - run),
        (x0 + run, valley),
        (x1, valley - rise),
        (x1, valley - rise + h),
        (x0 + run, valley + h),
        (x0, valley - run + h),
    ]
}

const CHECKS: [Check; 3] = [Check::Unchecked, Check::Checked, Check::Mixed];

/// This control's parts in `v`'s colours at `d` device pixels per design pixel.
pub(super) fn parts(v: Tone, d: i32) -> Vec<(Part, PartImage)> {
    vec![(Part::CheckBox, check_box(v, d))]
}

/// `v`'s twelve frames at `d` stacked top to bottom, in [`PartImage::new_check`] order.
fn check_box(v: Tone, d: i32) -> PartImage {
    sided(v, BOX, d)
}

/// [`check_box`] `side` design px square.
pub(super) fn sided(v: Tone, side: i32, d: i32) -> PartImage {
    let faces = &v.scheme().check_box;
    let frames: Vec<Frame> = CHECKS
        .iter()
        .flat_map(|&check| CHECK_STATES.map(|state| Frame::new(faces, check, state, side)))
        .collect();
    let a = draw(side, side * frames.len() as i32, d, |x, y| {
        let i = y as i32 / (side * d);
        frames[i as usize].paint(x, y - f64::from(i * side * d), d)
    });
    PartImage::new_check(a, &CHECKS, Layout::Vertical).at_scale(d)
}

struct Frame {
    side: i32,
    rim: Px,
    well: Option<Well>,
    hot: bool,
    mark: Option<(Check, Px)>,
}

impl Frame {
    fn new(f: &CheckBoxFaces, check: Check, state: State, side: i32) -> Frame {
        let face = face(f, check, state);
        // The Hot face's mark names its band's colour; a lit box keeps its resting tick.
        let ink = match (check, state) {
            (Check::Checked, State::Hot) => f.normal_checked.mark,
            _ => face.mark,
        };
        Frame {
            side,
            rim: solid(face.rim),
            well: Well::of(face.down, 1),
            hot: state == State::Hot,
            mark: match check {
                Check::Unchecked => None,
                _ => ink.map(|c| (check, solid(c))),
            },
        }
    }

    fn paint(&self, x: f64, y: f64, d: i32) -> Px {
        let (i, j) = (x as i32 / d, y as i32 / d);
        let (first, last) = (1, self.side - 2);
        let edge = |v: i32| v < first || v > last;
        if edge(i) || edge(j) {
            return self.rim;
        }
        let Some(well) = self.well else {
            return self.mark_over(CLEAR, x, y, d);
        };
        let (cx, cy) = (centre(x as i32, d), centre(y as i32, d));
        let band = |v: i32| v < first + HOT_BAND || v > last - HOT_BAND;
        let base = if self.hot && !band(i) && !band(j) {
            well.mid
        } else {
            well.diagonal(cx, cy, self.side)
        };
        self.mark_over(base, x, y, d)
    }

    fn mark_over(&self, base: Px, x: f64, y: f64, d: i32) -> Px {
        let Some((check, ink)) = self.mark else {
            return base;
        };
        let cover = match check {
            Check::Mixed => {
                let (at, m) = mark_square(self.side);
                let inside = |v: f64| {
                    let v = v as i32 / d;
                    (at..at + m).contains(&v)
                };
                if inside(x) && inside(y) { 1.0 } else { 0.0 }
            }
            _ => {
                let k = f64::from(d);
                polygon(x, y, &tick(self.side).map(|(px, py)| (px * k, py * k)))
            }
        };
        over(scale(ink, cover), base)
    }
}

fn face(f: &CheckBoxFaces, check: Check, state: State) -> &Face {
    match (check, state) {
        (Check::Unchecked, State::Hot) => &f.hot,
        (Check::Unchecked, State::Pressed) => &f.pressed,
        (Check::Unchecked, State::Disabled) => &f.disabled,
        (Check::Unchecked, _) => &f.normal,
        (Check::Checked, State::Hot) => &f.hot_checked,
        (Check::Checked, State::Pressed) => &f.pressed_checked,
        (Check::Checked, State::Disabled) => &f.disabled_checked,
        (Check::Checked, _) => &f.normal_checked,
        (Check::Mixed, State::Hot) => &f.hot_mixed,
        (Check::Mixed, State::Pressed) => &f.pressed_mixed,
        (Check::Mixed, State::Disabled) => &f.disabled_mixed,
        (Check::Mixed, _) => &f.normal_mixed,
    }
}

pub(super) fn solid(c: Color) -> Px {
    premul(c, 255)
}

/// A check part's well `inset` px inside its edge: colours at top-left, middle and bottom-right
/// from a face's `down` gradient.
#[derive(Clone, Copy, Debug)]
pub(super) struct Well {
    pub tl: Px,
    pub mid: Px,
    pub br: Px,
    inset: i32,
}

impl Well {
    /// The well a face's `down` spans over a 13 px part; None where no stop falls there (a clear
    /// well). A grown part takes the same colours.
    pub(super) fn of(down: Grad, inset: i32) -> Option<Well> {
        let (first, last) = (inset, BOX - 1 - inset);
        let at = |v: i32| (v as f32 + 0.5) / BOX as f32;
        let span = at(first) - 0.01..=at(last) + 0.01;
        let mut inside = down.iter().filter(|(t, _)| span.contains(t));
        let tl = inside.next()?.1;
        let br = inside.next_back().map_or(tl, |s| s.1);
        let stops: Vec<(f64, Px)> = down
            .iter()
            .map(|&(t, c)| (f64::from(t), solid(c)))
            .collect();
        Some(Well {
            tl: solid(tl),
            mid: Stops(&stops).at(0.5),
            br: solid(br),
            inset,
        })
    }

    /// The well's shade at the design-px centre `cx`, `cy` of a part `side` px square.
    pub(super) fn diagonal(&self, cx: f64, cy: f64, side: i32) -> Px {
        let (a, b) = (f64::from(self.inset), f64::from(side - 1 - self.inset));
        let u = (cx - a + cy - a) / (2.0 * (b - a));
        Stops(&[(0.0, self.tl), (1.0, self.br)]).at(u)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blue::Variant;

    fn frame_px(img: &PartImage, check: Check, state: State, x: i32, y: i32) -> u32 {
        let f = img.check_frame(check, state);
        img.atlas.get(f.x + x, f.y + y)
    }

    fn fnv(img: &PartImage) -> u64 {
        crate::pins::fnv(&img.atlas)
    }

    #[test]
    fn every_frame_is_13_square_and_its_own() {
        for v in Tone::ALL {
            for d in [1, 2] {
                let img = check_box(v, d);
                assert_eq!(img.scale, d, "{v:?} at {d}");
                assert_eq!(img.sizing, crate::raster::Insets::ZERO, "{v:?}");
                let mut seen: Vec<Vec<u32>> = Vec::new();
                for check in CHECKS {
                    for state in CHECK_STATES {
                        let f = img.check_frame(check, state);
                        assert_eq!(
                            (f.width, f.height),
                            (13 * d, 13 * d),
                            "{v:?} {check:?} {state:?}"
                        );
                        let px = img.atlas.copy_rect(f).pixels;
                        assert!(
                            !seen.contains(&px),
                            "{v:?} {check:?} {state:?} at {d} is its own frame"
                        );
                        seen.push(px);
                    }
                }
            }
        }
    }

    /// The rim is the face's rim all round; the box is opaque except where a greyed face has no well.
    #[test]
    fn the_rim_is_the_faces_and_only_a_bare_greyed_well_is_clear() {
        for v in Tone::ALL {
            let f = &v.scheme().check_box;
            for d in [1, 2] {
                let img = check_box(v, d);
                for check in CHECKS {
                    for state in CHECK_STATES {
                        let face = face(f, check, state);
                        let rim = 0xFF00_0000 | face.rim.argb();
                        for (x, y) in [(0, 0), (13 * d - 1, 6 * d), (6 * d, 13 * d - 1)] {
                            assert_eq!(
                                frame_px(&img, check, state, x, y),
                                rim,
                                "{v:?} {check:?} {state:?} rim"
                            );
                        }
                        let a = frame_px(&img, check, state, d, d) >> 24;
                        let clear = face.down.len() <= 1;
                        assert_eq!(
                            a,
                            if clear { 0 } else { 0xFF },
                            "{v:?} {check:?} {state:?} well at {d}"
                        );
                    }
                }
            }
        }
        assert!(
            frame_px(
                &check_box(Variant::Silver.into(), 1),
                Check::Unchecked,
                State::Disabled,
                6,
                6
            ) == 0,
            "silver's greyed well is clear"
        );
    }

    /// The tick has solid pixels on both arms at d = 1 and soft edges at d = 2; the mixed square spans (3, 3) to (9, 9).
    #[test]
    fn the_tick_is_solid_at_1_and_smooth_at_2() {
        for v in Tone::ALL {
            let f = &v.scheme().check_box;
            let one = check_box(v, 1);
            let ink = 0xFF00_0000 | f.normal_checked.mark.unwrap().argb();
            for (x, y) in [(3, 6), (4, 7), (5, 8), (6, 7), (9, 4)] {
                assert_eq!(
                    frame_px(&one, Check::Checked, State::Normal, x, y),
                    ink,
                    "{v:?} tick ({x}, {y})"
                );
                assert_eq!(
                    frame_px(&one, Check::Checked, State::Hot, x, y),
                    ink,
                    "{v:?} hot tick ({x}, {y})"
                );
            }
            let mixed = 0xFF00_0000 | f.normal_mixed.mark.unwrap().argb();
            for (x, y) in [(3, 3), (9, 9)] {
                assert_eq!(
                    frame_px(&one, Check::Mixed, State::Normal, x, y),
                    mixed,
                    "{v:?} mixed ({x}, {y})"
                );
            }
            assert_ne!(
                frame_px(&one, Check::Mixed, State::Normal, 2, 2),
                mixed,
                "{v:?} mixed is 3 px in"
            );
            assert_ne!(
                frame_px(&one, Check::Mixed, State::Normal, 10, 10),
                mixed,
                "{v:?} mixed is 7 px wide"
            );
            let two = check_box(v, 2);
            let f2 = two.check_frame(Check::Checked, State::Normal);
            let unchecked = two.check_frame(Check::Unchecked, State::Normal);
            let soft = (0..f2.height)
                .flat_map(|y| (0..f2.width).map(move |x| (x, y)))
                .filter(|&(x, y)| {
                    let (a, b) = (
                        two.atlas.get(f2.x + x, f2.y + y),
                        two.atlas.get(unchecked.x + x, unchecked.y + y),
                    );
                    a != b && a != ink
                })
                .count();
            assert!(soft >= 20, "{v:?}: the tick's edges blend at 2 ({soft} px)");
        }
    }

    #[test]
    fn check_box_pins_at_scale_1_and_2() {
        let got: Vec<_> = Tone::ALL
            .into_iter()
            .flat_map(|v| [1, 2].map(|d| (format!("{v:?} {d}"), fnv(&check_box(v, d)))))
            .collect();
        crate::pins::check("blue/check_box", &got);
    }
}
