//! Reprise Blue's taskbar button. Top and bottom rings take the `down` profile, side rings the
//! `across` profile; the fill shifts by `across`.

use crate::blue::scheme::{Face, TASK_ATTENTION, stops};
use crate::blue::{Tone, Variant};
use crate::raster::Insets;
use crate::shape::{self, Px, Stops};
use crate::style::{Layout, PartImage, State};

const RADIUS: f64 = 2.0;

/// In the glossy schemes one pixel of the bar shows round the button's left, top and right.
const GLOSS_INSET: [i32; 4] = [1, 1, 1, 0];

/// In atlas order; a held button draws its checked face.
const STATES: [State; 6] = [
    State::Normal,
    State::Hot,
    State::Checked,
    State::CheckedHot,
    State::Pressed,
    State::Attention,
];

/// The floor keeps a near-black middle column from blowing the ratio up.
fn lum(p: Px) -> f64 {
    0.30 * p.1[0] + 0.59 * p.1[1] + 0.11 * p.1[2] + 4.0
}

fn inset(v: Tone) -> [i32; 4] {
    match v.variant {
        Variant::Slate
        | Variant::Sapphire
        | Variant::Obsidian
        | Variant::Ember
        | Variant::Cobalt
        | Variant::Carbon => GLOSS_INSET,
        Variant::Blue | Variant::Olive | Variant::Silver | Variant::Steel => [0; 4],
    }
}

fn frame(face: &Face, w: i32, h: i32, left: i32, [l, t, r, b]: [i32; 4], d: i32) -> Vec<Px> {
    let (down, across) = (stops(face.down), stops(face.across));
    let (down, across) = (Stops(&down), Stops(&across));
    let (wf, hf) = (f64::from(w), f64::from(h));
    let col = |x: f64| across.at((x + 0.5) / wf);
    let row = |y: f64| down.at((y + 0.5) / hf);
    let middle = lum(col(f64::from(left)));
    let (bw, bh) = (w - l - r, h - t - b);
    let body = shape::ringed(bw, bh, RADIUS, 2, d, |x, y, ring| {
        let (x, y) = (x + f64::from(l), y + f64::from(t));
        if ring < 2 {
            let i = ring as f64;
            let edges = [
                y - f64::from(t),
                f64::from(h - 1 - b) - y,
                x - f64::from(l),
                f64::from(w - 1 - r) - x,
            ];
            // The top and bottom win a tie, so a corner of the ring takes the row's colour.
            let side = (0..4).fold(0, |m, s| if edges[s] < edges[m] { s } else { m });
            return match side {
                0 => row(f64::from(t) + i),
                1 => row(f64::from(h - 1 - b) - i),
                2 => col(f64::from(l) + i),
                _ => col(f64::from(w - 1 - r) - i),
            };
        }
        let k = lum(col(x)) / middle;
        let p = row(y);
        (255.0, p.1.map(|c| (c * k).clamp(0.0, 255.0)))
    });
    let (dw, dh) = (w * d, h * d);
    let mut out = vec![shape::CLEAR; (dw * dh) as usize];
    for y in 0..bh * d {
        for x in 0..bw * d {
            out[((y + t * d) * dw + x + l * d) as usize] = body[(y * bw * d + x) as usize];
        }
    }
    out
}

/// It never stretches vertically, so the sizing insets carry no top or bottom margin.
pub fn task_button(v: Tone, d: i32) -> PartImage {
    let s = v.scheme();
    let m = s.metrics;
    let f = &s.task_button;
    let (w, h) = (m.task_left + 1 + m.task_right, m.task_height);
    let faces = [&f.normal, &f.hot, &f.checked, &f.checked_hot, &f.checked, &TASK_ATTENTION];
    let frames: Vec<Vec<Px>> =
        faces.iter().map(|face| frame(face, w, h, m.task_left, inset(v), d)).collect();
    let (dw, dh) = (w * d, h * d);
    let atlas = shape::draw(w, h * faces.len() as i32, d, |x, y| {
        let (x, y) = (x as i32, y as i32);
        frames[(y / dh) as usize][((y % dh) * dw + x) as usize]
    });
    PartImage::new(atlas, &STATES, Layout::Vertical)
        .sizing(Insets::new(m.task_left, 0, m.task_right, 0))
        .at_scale(d)
}

/// Width of the edge a task button for two or more windows shows of the one behind it, design px.
pub const STACK_W: i32 = 3;

/// The right [`STACK_W`] px of the button behind; a held or flashing button's edge draws checked.
pub fn stacks(v: Tone, d: i32) -> PartImage {
    let s = v.scheme();
    let m = s.metrics;
    let f = &s.task_button;
    let (w, h) = (m.task_left + 1 + m.task_right, m.task_height);
    let frames = [&f.normal, &f.checked].map(|face| frame(face, w, h, m.task_left, inset(v), d));
    let (dw, dh, sw) = (w * d, h * d, STACK_W * d);
    let atlas = shape::draw(STACK_W, 2 * h, d, |x, y| {
        let (x, y) = (x as i32, y as i32);
        frames[(y / dh) as usize][(y % dh * dw + dw - sw + x) as usize]
    });
    PartImage::new(atlas, &[State::Normal, State::Checked], Layout::Vertical).at_scale(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fnv(img: &PartImage) -> u64 {
        crate::pins::fnv(&img.atlas)
    }

    /// `states` lead the atlas in its order.
    fn leading(img: &PartImage, states: &[State]) -> PartImage {
        let f = img.frame(State::Normal);
        let h = f.height * states.len() as i32;
        let mut c = crate::raster::Canvas::new(f.width as u32, h as u32);
        for y in 0..h {
            for x in 0..f.width {
                c.put_raw(x, y, img.atlas.get(x, y));
            }
        }
        PartImage::new(c, states, Layout::Vertical)
    }

    #[test]
    fn task_button_pins_at_scale_1_and_2() {
        let got: Vec<_> = Tone::ALL
            .into_iter()
            .flat_map(|v| {
                [1, 2].map(|d| {
                    let b = leading(&task_button(v, d), &STATES[..5]);
                    (format!("{v:?} {d}"), fnv(&b))
                })
            })
            .collect();
        crate::pins::check("blue/task_button", &got);
    }

    #[test]
    fn task_stack_pins_at_scale_1_and_2() {
        let got: Vec<_> = Tone::ALL
            .into_iter()
            .flat_map(|v| [1, 2].map(|d| (format!("{v:?} {d}"), fnv(&stacks(v, d)))))
            .collect();
        crate::pins::check("blue/task_stack", &got);
    }

    #[test]
    fn a_stacked_edge_is_the_right_edge_of_the_button_behind() {
        for v in Tone::ALL {
            for d in [1, 2] {
                let (b, e) = (task_button(v, d), stacks(v, d));
                for st in [State::Normal, State::Checked] {
                    let (bf, ef) = (b.frame(st), e.frame(st));
                    assert_eq!(ef.width, STACK_W * d, "{v:?} {d} {st:?}");
                    assert_eq!(ef.height, bf.height, "{v:?} {d} {st:?}");
                    for y in 0..ef.height {
                        for x in 0..ef.width {
                            assert_eq!(
                                e.atlas.get(ef.x + x, ef.y + y),
                                b.atlas.get(bf.right() - ef.width + x, bf.y + y),
                                "{v:?} {d} {st:?} at ({x}, {y})"
                            );
                        }
                    }
                }
                assert_ne!(
                    e.atlas.copy_rect(e.frame(State::Normal)).pixels,
                    e.atlas.copy_rect(e.frame(State::Checked)).pixels,
                    "{v:?} {d}: at rest and checked differ"
                );
            }
        }
    }
}
