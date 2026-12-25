//! The toolbar's parts. A lit frame's face takes the scheme's `down` shading for its row plus its
//! `across` shading for its column. The nine-grid keeps the edges and stretches the rest, so one
//! frame draws Explorer's 38 px strip, the file dialog's 22 px one and its places tiles. Normal and
//! Disabled are empty: a button at rest shows the rebar behind it.

use crate::blue::Tone;
use crate::blue::scheme::{Face, stops};
use crate::metrics::{ButtonPads, ToolbarMetrics};
use crate::raster::{Canvas, Insets, Rect};
use crate::shape::{Stops, draw, premul, ringed};
use crate::style::{Layout, Part, PartImage, State};
use crate::theme::Color;

const W: i32 = 9;
const H: i32 = 38;

const RADIUS: f64 = 3.0;

/// How much of each edge the nine-grid keeps: the rounded corners and the edge shading.
const EDGE: i32 = 4;

pub const STATES: [State; 6] =
    [State::Normal, State::Hot, State::Pressed, State::Disabled, State::Checked, State::CheckedHot];

const SEP_W: i32 = 6;
const SEP_H: i32 = 4;
const SEP_X: i32 = 2;
const SEP_TOP: i32 = 2;

pub(super) fn parts(v: Tone, scale: i32) -> Vec<(Part, PartImage)> {
    let s = v.scheme();
    let b = &s.toolbar_button;
    let button = button([&b.hot, &b.pressed, &b.checked, &b.checked_hot], scale);
    vec![
        (Part::ToolbarButton, button.clone()),
        (Part::ToolbarDrop, button),
        (Part::ToolbarSeparator, separator(s.toolbar_separator.rim, scale)),
    ]
}

/// Blue's big strip.
pub(super) fn metrics() -> ToolbarMetrics {
    ToolbarMetrics {
        height: H,
        lead: 2,
        labelled: ButtonPads { inset: 3, gap: 4, trail: 8 },
        bare: ButtonPads { inset: 5, gap: 0, trail: 3 },
        split: ButtonPads { inset: 6, gap: 5, trail: 6 },
        split_empty: ButtonPads { inset: 8, gap: 0, trail: 5 },
        split_drop: 14,
        split_arrow_dy: 0,
    }
}

/// Held label, greyed label etched over a white copy, greyed drop arrow.
pub(in crate::blue) fn inks(v: Tone) -> [(Part, State, Color); 3] {
    let k = &v.scheme().inks;
    [
        (Part::ToolbarButton, State::Pressed, k.toolbar_pressed),
        (Part::ToolbarButton, State::Disabled, k.toolbar_disabled),
        (Part::ToolbarDrop, State::Disabled, k.toolbar_drop_disabled),
    ]
}

/// The six frames of [`STATES`] from `lit`'s hot, pressed, checked and checked-hot faces.
pub(super) fn button(lit: [&Face; 4], d: i32) -> PartImage {
    let mut a = Canvas::new((W * d) as u32, (H * d * STATES.len() as i32) as u32);
    let mut lit = lit.into_iter();
    for (i, state) in STATES.into_iter().enumerate() {
        if matches!(state, State::Normal | State::Disabled) {
            continue;
        }
        let face = lit.next().expect("one face per lit state");
        let f = frame(face, d);
        let top = i as i32 * H * d;
        for y in 0..H * d {
            for x in 0..W * d {
                a.put_raw(x, top + y, f.get(x, y));
            }
        }
    }
    PartImage::new(a, &STATES, Layout::Vertical)
        .sizing(Insets::new(EDGE, EDGE, EDGE, EDGE))
        .at_scale(d)
}

/// Shading is read at the pixel's middle, held to the face's own rows and columns so the rim colour
/// at the gradients' ends never bleeds into it.
fn frame(face: &Face, d: i32) -> Canvas {
    let rim = premul(face.rim, 255);
    let down = stops(face.down);
    let across = stops(face.across);
    let (down, across) = (Stops(&down), Stops(&across));
    let middle = across.at(0.5);
    let along = |v: f64, n: i32| (v.clamp(1.0, f64::from(n - 2)) + 0.5) / f64::from(n);
    let px = ringed(W, H, RADIUS, 1, d, |x, y, ring| {
        if ring == 0 {
            return rim;
        }
        let (row, col) = (down.at(along(y, H)), across.at(along(x, W)));
        (255.0, [0, 1, 2].map(|i| row.1[i] + col.1[i] - middle.1[i]))
    });
    draw(W, H, d, |x, y| px[(y as i32 * W * d + x as i32) as usize])
}

/// The line is part of the fixed left edge, so a slot wider than 6 px widens the clear columns
/// after it, never the line.
fn separator(line: Color, d: i32) -> PartImage {
    let mut a = Canvas::new((SEP_W * d) as u32, (SEP_H * d) as u32);
    a.fill_rect(Rect::new(SEP_X * d, SEP_TOP * d, d, d), line);
    PartImage::new(a, &[State::Normal], Layout::Vertical)
        .sizing(Insets::new(SEP_X + 1, SEP_TOP, SEP_W - SEP_X - 1, SEP_H - SEP_TOP - 1))
        .at_scale(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blue::Variant;

    fn part(v: Tone, part: Part, d: i32) -> PartImage {
        parts(v, d).into_iter().find(|(p, _)| *p == part).expect("a toolbar part").1
    }

    fn frame(v: Tone, state: State, d: i32) -> Canvas {
        let img = part(v, Part::ToolbarButton, d);
        let f = img.frame(state);
        let mut c = Canvas::new(f.width as u32, f.height as u32);
        for y in 0..f.height {
            for x in 0..f.width {
                c.put_raw(x, y, img.atlas.get(f.x + x, f.y + y));
            }
        }
        c
    }

    use crate::pins::fnv;

    #[test]
    fn normal_and_disabled_are_empty() {
        for v in Tone::ALL {
            for d in [1, 2] {
                for state in [State::Normal, State::Disabled] {
                    let f = frame(v, state, d);
                    assert!(
                        f.pixels.iter().all(|p| p >> 24 == 0),
                        "{v:?} {state:?} at {d} is transparent"
                    );
                }
            }
        }
    }

    #[test]
    fn the_separator_line_stays_one_column_wide_in_any_slot() {
        use crate::look::styled::fixture::one_part_style;
        let ink = Variant::Blue.scheme().toolbar_separator.rim.argb();
        let style = one_part_style(
            Part::ToolbarSeparator,
            part(Variant::Blue.into(), Part::ToolbarSeparator, 1),
        );
        for (w, h) in [(6, 38), (8, 22), (12, 22)] {
            let mut c = Canvas::new(w as u32, h as u32);
            let r = Rect::new(0, 0, w, h);
            style.draw(&mut c, r, Part::ToolbarSeparator, State::Normal, 1);
            for y in 0..h {
                for x in 0..w {
                    let line = x == SEP_X && (SEP_TOP..h - 1).contains(&y);
                    assert_eq!(c.get(x, y) == ink, line, "{w}x{h} slot ({x}, {y})");
                }
            }
        }
    }

    #[test]
    fn toolbar_pins_at_scale_1_and_2() {
        let mut got = Vec::new();
        for v in Tone::ALL {
            for d in [1, 2] {
                for p in [Part::ToolbarButton, Part::ToolbarDrop, Part::ToolbarSeparator] {
                    got.push((format!("{v:?} {p:?} {d}"), fnv(&part(v, p, d).atlas)));
                }
            }
        }
        crate::pins::check("blue/toolbar", &got);
    }
}
