//! The push button's [`Part::PushButton`] atlas: frames in the order of [`STATES`].
//!
//! Each frame is four rounded rings of one design pixel, every one a pixel tighter than the last,
//! round a shaded face: the edge (see [`Edge`]), the border, and two rings that take the face's
//! edge colours on the hot and default buttons.
//!
//! A ring pixel takes the colour of the face's profile on its nearest side: `down` along the top
//! and bottom, `across` down the sides. The face shades top to bottom, each column lighter or
//! darker by how far `across` strays from the middle there. The pressed face runs its shading the
//! other way. No frame has a label or a focus ring; the drawer adds both.

use crate::blue::scheme::{Face, stops};
use crate::blue::{Tone, Variant};
use crate::raster::{Canvas, Insets};
use crate::shape::{self, Px, Stops};
use crate::style::{Layout, Part, PartImage, State};
use crate::theme::Color;

const W: i32 = 75;
const H: i32 = 23;

/// The nine-grid's fixed border; the face between stretches.
const SIZING: Insets = Insets::new(6, 4, 7, 5);

/// 4 px in from either side, clear of the focus ring, and a pixel down from the top.
const CONTENT: Insets = Insets::new(4, 1, 4, 0);

/// The lit line along the bottom edge in navy, olive green and silver: white
/// at this alpha, fainter on a dark twin's ground.
const LIT_EDGE: u8 = 0xA4;
const DARK_LIT_EDGE: u8 = 0x20;

/// The edge ring's corner radius in design px.
const ROUND: f64 = 4.0;
const SQUARE: f64 = 3.0;

/// How a scheme draws the ring outside the border.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Edge {
    /// The halo along the top and sides, a lit line along the bottom.
    Lit,
    /// The halo all round.
    Halo,
    /// Opaque, in the face profile's outermost colours.
    Solid,
}

fn edge(v: Tone) -> (Edge, f64) {
    match v.variant {
        Variant::Blue | Variant::Olive | Variant::Silver | Variant::Steel => (Edge::Lit, ROUND),
        Variant::Sapphire | Variant::Obsidian | Variant::Cobalt | Variant::Carbon => {
            (Edge::Halo, SQUARE)
        }
        Variant::Slate | Variant::Ember => (Edge::Solid, SQUARE),
    }
}

const STATES: [State; 6] = [
    State::Normal,
    State::Hot,
    State::Pressed,
    State::Disabled,
    State::Default,
    State::Focused,
];

/// Painted for a draw at `d` device px per design px.
pub(super) fn parts(v: Tone, d: i32) -> Vec<(Part, PartImage)> {
    let pixels = STATES.iter().flat_map(|&s| frame(v, s, d).pixels).collect();
    let a = Canvas::from_pixels((W * d) as u32, (H * d) as u32 * STATES.len() as u32, pixels);
    let img = PartImage::new(a, &STATES, Layout::Vertical)
        .sizing(SIZING)
        .content(CONTENT)
        .at_scale(d);
    vec![(Part::PushButton, img)]
}

fn shift(a: Px, b: Px, c: Px) -> Px {
    let ch = |i: usize| (a.1[i] + b.1[i] - c.1[i]).clamp(0.0, 255.0);
    (255.0, [ch(0), ch(1), ch(2)])
}

fn frame(v: Tone, s: State, d: i32) -> Canvas {
    let p = &v.scheme().push_button;
    let (f, ring): (&Face, bool) = match s {
        State::Hot => (&p.hot, true),
        State::Pressed => (&p.pressed, false),
        State::Disabled => (&p.disabled, false),
        State::Default => (&p.default, true),
        State::Focused => (&p.focused, true),
        _ => (&p.normal, false),
    };
    let (edge, r) = edge(v);
    let (down, across) = (stops(f.down), stops(f.across));
    // Row y of H sits at (y + 0.5) / H on `down`, column x of W at
    // (x + 0.5) / W on `across`.
    let down = |y: f64| Stops(&down).at((y + 0.5) / f64::from(H));
    let across = |x: f64| Stops(&across).at((x + 0.5) / f64::from(W));
    let middle = across(f64::from(W / 2));
    let nearest = |x: f64, y: f64| {
        let row = y.min(f64::from(H - 1) - y);
        let col = x.min(f64::from(W - 1) - x);
        if row <= col { down(y) } else { across(x) }
    };
    let lit_alpha = if v.dark { DARK_LIT_EDGE } else { LIT_EDGE };
    let lit = shape::premul(Color::rgb(0xFF, 0xFF, 0xFF), lit_alpha);
    let px = shape::ringed(W, H, r, 4, d, |x, y, i| match i {
        0 => match (edge, f.halo) {
            (Edge::Solid, _) => nearest(x, y),
            (Edge::Lit, Some(_)) if y > f64::from(H) - 1.5 => lit,
            (_, Some((c, a))) => shape::premul(c, a),
            (_, None) => shape::CLEAR,
        },
        1 => nearest(x, y),
        2 | 3 if ring => nearest(x, y),
        _ => shift(down(y), across(x), middle),
    });
    let w = (W * d) as usize;
    shape::draw(W, H, d, |x, y| px[y as usize * w + x as usize])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raster::Rect;

    use crate::pins::fnv;

    fn img(v: Tone, d: i32) -> PartImage {
        parts(v, d).into_iter().next().unwrap().1
    }

    fn cut(v: Tone, s: State, d: i32) -> Canvas {
        let i = STATES.iter().position(|&t| t == s).unwrap() as i32;
        img(v, d)
            .atlas
            .copy_rect(Rect::new(0, i * H * d, W * d, H * d))
    }

    fn alpha(c: &Canvas, x: i32, y: i32) -> u32 {
        c.pixels[(y * c.width as i32 + x) as usize] >> 24
    }

    #[test]
    fn the_push_button_is_75_by_23_with_design_insets_at_every_scale() {
        for v in Tone::ALL {
            for d in [1, 2] {
                let i = img(v, d);
                assert_eq!(i.scale, d, "{v:?} at {d}");
                assert_eq!(
                    (i.atlas.width, i.atlas.height),
                    (75 * d as u32, 23 * 6 * d as u32),
                    "{v:?} at {d}"
                );
                assert_eq!(i.sizing, SIZING, "{v:?} at {d}");
                assert_eq!(i.content, CONTENT, "{v:?} at {d}");
                assert_eq!(i.states, STATES, "{v:?} at {d}");
            }
        }
    }

    #[test]
    fn the_corners_are_round_and_smooth_at_2() {
        for v in Tone::ALL {
            for s in STATES {
                let one = cut(v, s, 1);
                assert!(alpha(&one, 0, 0) < 0x60, "{v:?} {s:?} corner");
                assert_eq!(alpha(&one, 37, 11), 255, "{v:?} {s:?} middle");
                let two = cut(v, s, 2);
                let partial = (0..8)
                    .flat_map(|y| (0..8).map(move |x| (x, y)))
                    .filter(|&(x, y)| (1..255).contains(&alpha(&two, x, y)))
                    .count();
                assert!(partial >= 2, "{v:?} {s:?} smooth corner at 2");
            }
        }
    }

    /// Slate and ember draw the default button with the hot button's ring; Focused repeats Default.
    #[test]
    fn each_state_draws_its_own_frame() {
        for v in Tone::ALL {
            for d in [1, 2] {
                let h: Vec<u64> = STATES.iter().map(|&s| fnv(&frame(v, s, d))).collect();
                for i in 0..5 {
                    for j in i + 1..5 {
                        let alias = matches!(v.variant, Variant::Slate | Variant::Ember)
                            && (STATES[i], STATES[j]) == (State::Hot, State::Default);
                        if alias {
                            assert_eq!(h[i], h[j], "{v:?} Default repeats Hot at {d}");
                            continue;
                        }
                        assert_ne!(h[i], h[j], "{v:?} {:?} {:?} at {d}", STATES[i], STATES[j]);
                    }
                }
                assert_eq!(h[4], h[5], "{v:?} Focused repeats Default at {d}");
            }
        }
    }

    #[test]
    fn the_hot_ring_shows_down_the_sides() {
        for v in Tone::ALL {
            let n = frame(v, State::Normal, 1);
            let h = frame(v, State::Hot, 1);
            let at = |c: &Canvas, x: i32| c.pixels[(11 * c.width as i32 + x) as usize];
            for x in [2, 72] {
                assert_ne!(at(&h, x), at(&n, x), "{v:?} column {x}");
            }
        }
    }

    /// No edge pixel is darker than the border inside it.
    #[test]
    fn the_border_is_solid_with_no_dark_fringe() {
        let lum = |p: u32| ((p >> 16) & 0xFF) + ((p >> 8) & 0xFF) + (p & 0xFF);
        for v in Variant::ALL.map(Tone::from) {
            let c = frame(v, State::Normal, 2);
            let px = |x: i32, y: i32| c.pixels[(y * c.width as i32 + x) as usize];
            for y in [2, 3] {
                assert_eq!(px(75, y) >> 24, 255, "{v:?} top border row {y}");
            }
            for x in [2, 3] {
                assert_eq!(px(x, 23) >> 24, 255, "{v:?} left border column {x}");
            }
            // The face pixel inside the border is no darker than the border.
            assert!(lum(px(4, 23)) >= lum(px(3, 23)), "{v:?} left face");
        }
    }

    /// Drawn 150 wide, its left and right 6 columns equal the 75 px frame's.
    #[test]
    fn a_wide_button_keeps_its_ends() {
        let st = crate::blue::style_for(Variant::Blue);
        let draw = |w: i32| {
            let mut c = Canvas::new(w as u32, 23);
            st.draw(
                &mut c,
                Rect::new(0, 0, w, 23),
                Part::PushButton,
                State::Normal,
                1,
            );
            c
        };
        let (a, b) = (draw(75), draw(150));
        for y in 0..23 {
            for x in 0..6 {
                let p = |c: &Canvas, x: i32| c.pixels[(y * c.width as i32 + x) as usize];
                assert_eq!(p(&a, x), p(&b, x), "left ({x}, {y})");
                assert_eq!(p(&a, 74 - x), p(&b, 149 - x), "right ({x}, {y})");
            }
        }
    }

    #[test]
    fn push_button_pins_at_scale_1_and_2() {
        let got: Vec<_> = Tone::ALL
            .into_iter()
            .flat_map(|v| [1, 2].map(|d| (format!("{v:?} {d}"), fnv(&img(v, d).atlas))))
            .collect();
        crate::pins::check("blue/push_button", &got);
    }
}
