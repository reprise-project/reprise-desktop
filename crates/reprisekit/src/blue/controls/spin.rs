//! The spinner's [`Part::SpinUp`] and [`Part::SpinDown`] atlases: a rim, a ring inside it and a
//! fill shaded top to bottom. The rings' top and bottom rows take the face's `down` colours, their
//! side columns its `across` colours, so a scheme's highlight row or white gap row (Slate's, where
//! the two buttons meet) comes from its face. The chevron's 45-degree edges run through pixel
//! corners, so at scale 1 every core pixel is solid ink with a soft edge outside it.
//!
//! A spinner attached to an edit, or beside a year field's taller box, lays its button out wider or
//! taller: column 3, clear of the chevron, and one plain row are the only stretchable ones, so no
//! size repeats a slice of the chevron.

use crate::blue::scheme::{Face, stops};
use crate::blue::{Tone, Variant};
use crate::raster::{Canvas, Insets};
use crate::shape::{self, Px, Stops};
use crate::style::{Layout, Part, PartImage, State};

const W: i32 = 15;
const H: i32 = 8;

const CORNER: f64 = 1.5;

/// Pointing up, design px. The sides are cut upright at columns 4 and 11 so the stretchable column
/// 3 stays clear.
const CHEVRON: [(f64, f64); 6] =
    [(7.0, 2.0), (8.0, 2.0), (11.0, 5.0), (11.0, 6.0), (4.0, 6.0), (4.0, 5.0)];

const NOTCH: [(f64, f64); 3] = [(7.5, 4.6), (8.9, 6.0), (6.1, 6.0)];

/// How much of the rim's colour a greyed chevron keeps when its face names no ink.
const GREYED_INK: f64 = 0.86;

const STATES: [State; 4] = [State::Normal, State::Hot, State::Pressed, State::Disabled];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Dir {
    Up,
    Down,
}

pub(super) fn parts(v: Tone, scale: i32) -> Vec<(Part, PartImage)> {
    let s = v.scheme();
    let up = [&s.spin_up.normal, &s.spin_up.hot, &s.spin_up.pressed, &s.spin_up.disabled];
    let down = [&s.spin_down.normal, &s.spin_down.hot, &s.spin_down.pressed, &s.spin_down.disabled];
    vec![
        (Part::SpinUp, button(up, Dir::Up, 1, scale)),
        (Part::SpinDown, button(down, Dir::Down, seam_down(v), scale)),
    ]
}

/// Row 6 in Slate, whose down button opens with the white row the two buttons share.
fn seam_down(v: Tone) -> i32 {
    match v.variant {
        Variant::Slate => 6,
        _ => 1,
    }
}

/// Four frames stacked top to bottom, with column 3 and row `seam` the only stretchable seams.
fn button(faces: [&Face; 4], dir: Dir, seam: i32, d: i32) -> PartImage {
    let mut atlas = Canvas::new((W * d) as u32, (H * d * 4) as u32);
    for (i, face) in faces.iter().enumerate() {
        atlas.blit_over(0, i as i32 * H * d, &frame(face, dir, d));
    }
    PartImage::new(atlas, &STATES, Layout::Vertical)
        .sizing(Insets::new(3, seam, 11, H - seam - 1))
        .at_scale(d)
}

fn at_pixel(g: &[(f64, Px)], i: f64, n: i32) -> Px {
    Stops(g).at((i.floor() + 0.5) / f64::from(n))
}

fn frame(face: &Face, dir: Dir, d: i32) -> Canvas {
    let (down, across) = (stops(face.down), stops(face.across));
    let ink = shape::premul(face.mark.unwrap_or(greyed(face)), 255);
    let k = f64::from(d);
    let body = shape::ringed(W, H, CORNER, 2, d, |x, y, ring| {
        let (row, col) = (y.round(), x.round());
        let level = row < 0.5 + ring as f64 || row > f64::from(H) - 1.5 - ring as f64;
        match ring {
            // The rings' top and bottom rows take their row's colour down the face, their sides their column's across it.
            0 | 1 if level => at_pixel(&down, row, H),
            0 | 1 => at_pixel(&across, col, W),
            _ => Stops(&down).at((y + 0.5) / f64::from(H)),
        }
    });
    let pts = |p: &[(f64, f64)]| -> Vec<(f64, f64)> {
        p.iter()
            .map(|&(x, y)| match dir {
                Dir::Up => (x * k, y * k),
                Dir::Down => (x * k, (f64::from(H) - y) * k),
            })
            .collect()
    };
    let (chevron, notch) = (pts(&CHEVRON), pts(&NOTCH));
    shape::draw(W, H, d, |x, y| {
        let under = body[(y as i32 * W * d + x as i32) as usize];
        let cover = (shape::polygon(x, y, &chevron) - shape::polygon(x, y, &notch)).max(0.0);
        shape::over(shape::scale(ink, cover), under)
    })
}

fn greyed(face: &Face) -> crate::theme::Color {
    let c = face.rim;
    let f = |v: u8| (f64::from(v) * GREYED_INK).round() as u8;
    crate::theme::Color::rgb(f(c.r), f(c.g), f(c.b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raster::Rect;

    fn img(v: Tone, part: Part, d: i32) -> PartImage {
        parts(v, d).into_iter().find(|(p, _)| *p == part).unwrap().1
    }

    fn px(img: &PartImage, state: State, x: i32, y: i32) -> u32 {
        let f = img.frame(state);
        img.atlas.get(f.x + x, f.y + y)
    }

    fn fnv(img: &PartImage, state: State) -> u64 {
        crate::pins::fnv_in(&img.atlas, img.frame(state))
    }

    const PARTS: [Part; 2] = [Part::SpinUp, Part::SpinDown];

    #[test]
    fn the_seams_stay_clear_of_the_chevron() {
        for v in Tone::ALL {
            for part in PARTS {
                for d in [1, 2] {
                    let img = img(v, part, d);
                    let seam = img.sizing.top;
                    for state in STATES {
                        let f = img.frame(state);
                        for y in 0..H * d {
                            for x in 3 * d..4 * d {
                                assert_eq!(
                                    px(&img, state, x, y),
                                    px(&img, state, 2 * d, y),
                                    "{v:?} {part:?} {state:?} column 3 ({x}, {y})"
                                );
                            }
                        }
                        for y in seam * d..(seam + 1) * d {
                            let row: Vec<u32> =
                                (2 * d..(W - 2) * d).map(|x| px(&img, state, x, y)).collect();
                            assert!(
                                row.windows(2).all(|w| w[0] == w[1]),
                                "{v:?} {part:?} {state:?} d {d}: seam row {seam} is plain, {f:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_taller_slate_down_button_stretches_the_bottom_of_its_face() {
        let draw = |v: Tone, part: Part, h: i32| {
            let mut c = Canvas::new(W as u32, 12);
            crate::blue::style_for(v).draw(&mut c, Rect::new(0, 0, W, h), part, State::Normal, 1);
            c
        };
        for (v, part, seam) in [
            (Variant::Slate, Part::SpinDown, 6),
            (Variant::Slate, Part::SpinUp, 1),
            (Variant::Sapphire, Part::SpinDown, 1),
            (Variant::Ember, Part::SpinDown, 1),
            (Variant::Cobalt, Part::SpinDown, 1),
        ] {
            let (short, tall) = (draw(v.into(), part, H), draw(v.into(), part, H + 2));
            for x in 0..W {
                for y in 0..=seam {
                    assert_eq!(tall.get(x, y), short.get(x, y), "{v:?} {part:?} ({x}, {y})");
                }
                for y in seam + 1..seam + 3 {
                    assert_eq!(tall.get(x, y), short.get(x, seam), "{v:?} {part:?} ({x}, {y})");
                }
                for y in seam + 3..H + 2 {
                    assert_eq!(tall.get(x, y), short.get(x, y - 2), "{v:?} {part:?} ({x}, {y})");
                }
            }
        }
    }

    #[test]
    fn spin_pins_at_scale_1_and_2() {
        let mut got = Vec::new();
        for v in Tone::ALL {
            for part in PARTS {
                for d in [1, 2] {
                    let img = img(v, part, d);
                    for state in STATES {
                        got.push((format!("{v:?} {part:?} {state:?} {d}"), fnv(&img, state)));
                    }
                }
            }
        }
        crate::pins::check("blue/spin", &got);
    }
}
