//! Reprise Blue's caption buttons, drawn at the output scale from the scheme's [`Face`]s, each
//! shaded by two gradients at once (`down` top to bottom, `across` left to right). Glyphs are whole
//! design pixels or two square-cut strokes (close), so at 1 they keep solid pixels and at 2 and up
//! slopes and corners are drawn again, smooth.

use crate::blue::scheme::{Face, Scheme, stops};
use crate::raster::Canvas;
use crate::shape::{self, Px, Stops};
use crate::style::{Layout, PartImage, State};
use crate::theme::Color;

pub const SIDE: i32 = 21;

/// In atlas order: the order a [`State`] falls back to [`State::Normal`].
pub const STATES: [State; 5] =
    [State::Normal, State::Hot, State::Pressed, State::Disabled, State::Inactive];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    Minimize,
    Maximize,
    Restore,
    Close,
}

const EMBOSS: Color = Color::rgb(0xFF, 0xFF, 0xFF);
const EMBOSS_OFFSET: (i32, i32) = (-1, 1);

/// Two strokes corner to corner, wide enough that the pixels their middle runs through stay solid
/// at 1.
const CROSS: [((f64, f64), (f64, f64)); 2] =
    [((5.6, 5.6), (15.4, 15.4)), ((15.4, 5.6), (5.6, 15.4))];
const CROSS_WIDTH: f64 = 2.2;

/// Design-pixel rects `(x, y, w, h)` that never overlap, so their coverages add up.
fn rects(g: Glyph) -> &'static [(i32, i32, i32, i32)] {
    match g {
        Glyph::Minimize => &[(5, 13, 7, 3)],
        Glyph::Maximize => &[(5, 5, 11, 3), (5, 8, 1, 8), (15, 8, 1, 8), (6, 15, 9, 1)],
        Glyph::Restore => &[
            (8, 5, 7, 2),
            (14, 7, 1, 5),
            (13, 11, 1, 1),
            (5, 8, 7, 2),
            (5, 10, 1, 6),
            (11, 10, 1, 6),
            (6, 15, 5, 1),
        ],
        Glyph::Close => &[],
    }
}

/// Moved by (`dx`, `dy`) device pixels, at `k` device pixels per glyph unit. Rect edges round to
/// whole device pixels, so a grown glyph stays crisp.
fn glyph_cover(g: Glyph, x: f64, y: f64, k: f64, (dx, dy): (i32, i32)) -> f64 {
    let (x, y) = (x - f64::from(dx), y - f64::from(dy));
    if g == Glyph::Close {
        return CROSS
            .iter()
            .map(|&(a, b)| {
                shape::stroke(x, y, &[(a.0 * k, a.1 * k), (b.0 * k, b.1 * k)], CROSS_WIDTH * k)
            })
            .fold(0.0, f64::max);
    }
    rects(g)
        .iter()
        .map(|&(rx, ry, w, h)| {
            let px = |v: i32| (f64::from(v) * k).round();
            let (x0, y0) = (px(rx), px(ry));
            shape::rounded(x - x0, y - y0, px(rx + w) - x0, px(ry + h) - y0, 0.0)
        })
        .sum::<f64>()
        .min(1.0)
}

/// The box's outer corners in design px; the face inside the rim rounds 1 px less.
const CORNER: f64 = 3.0;

const GREYED: f64 = 0.5;

fn mean(s: &[(f64, Px)]) -> [f64; 3] {
    let n = SIDE - 2;
    let sum = (1..=n).fold([0.0; 3], |acc, i| {
        let c = Stops(s).at((f64::from(i) + 0.5) / f64::from(SIDE)).1;
        std::array::from_fn(|j| acc[j] + c[j])
    });
    sum.map(|v| v / f64::from(n))
}

fn luma(c: [f64; 3]) -> f64 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

pub struct Look {
    rim: Px,
    down: Vec<(f64, Px)>,
    across: Vec<(f64, Px)>,
    base: [f64; 3],
    ink: Px,
    emboss: Option<Px>,
}

impl Look {
    fn new(f: &Face) -> Look {
        let (down, across) = (stops(f.down), stops(f.across));
        let (md, ma) = (mean(&down), mean(&across));
        let base = std::array::from_fn(|i| (md[i] + ma[i]) / 2.0);
        let ink = shape::premul(f.mark.unwrap_or(EMBOSS), 255);
        let emboss = (luma(ink.1) < luma(base)).then(|| shape::premul(EMBOSS, 255));
        Look { rim: shape::premul(f.rim, 255), down, across, base, ink, emboss }
    }
}

/// `i` indexes [`STATES`]. A disabled maximize sinks its ink halfway into the face.
fn look(s: &Scheme, g: Glyph, i: usize) -> Look {
    let b = if g == Glyph::Close { &s.close_button } else { &s.min_button };
    let mut l = Look::new([&b.normal, &b.hot, &b.pressed, &b.normal, &b.inactive][i]);
    if g == Glyph::Maximize && STATES[i] == State::Disabled {
        let face = (255.0, l.base);
        l.ink = shape::mix(l.ink, face, GREYED);
        l.emboss = l.emboss.map(|e| shape::mix(e, face, GREYED));
    }
    l
}

/// `side` design px square: the glyph and the corners grow with it, the rim stays 1 px.
pub fn frame(l: &Look, g: Glyph, d: i32, side: i32) -> Canvas {
    let k = f64::from(d);
    let grown = k * f64::from(side) / f64::from(SIDE);
    let n = f64::from(side);
    let (lo, hi) = (1.5 / n, (n - 1.5) / n);
    let t = |v: f64| ((shape::centre(v as i32, d) + 0.5) / n).clamp(lo, hi);
    let side_px = n * k;
    let emboss = (EMBOSS_OFFSET.0 * d, EMBOSS_OFFSET.1 * d);
    shape::draw(side, side, d, |x, y| {
        let outer = shape::rounded(x, y, side_px, side_px, CORNER * grown);
        if outer == 0.0 {
            return shape::CLEAR;
        }
        let inner =
            shape::rounded(x - k, y - k, side_px - 2.0 * k, side_px - 2.0 * k, CORNER * grown - k);
        // Where the two gradients cross they add, less the face's mean, so
        // a corner takes both shades and the middle neither twice.
        let (dn, ac) = (Stops(&l.down).at(t(y)).1, Stops(&l.across).at(t(x)).1);
        let mut c: Px =
            (255.0, std::array::from_fn(|i| (dn[i] + ac[i] - l.base[i]).clamp(0.0, 255.0)));
        if let Some(e) = l.emboss {
            c = shape::over(shape::scale(e, glyph_cover(g, x, y, grown, emboss)), c);
        }
        c = shape::over(shape::scale(l.ink, glyph_cover(g, x, y, grown, (0, 0))), c);
        shape::shares(&[(l.rim, outer - inner), (c, inner)])
    })
}

pub fn caption_button(s: &Scheme, g: Glyph, d: i32) -> PartImage {
    caption_button_sized(s, g, d, SIDE)
}

/// [`caption_button`] `side` design px square, for a caption grown with the text size.
pub fn caption_button_sized(s: &Scheme, g: Glyph, d: i32, side: i32) -> PartImage {
    let px = side * d;
    let mut a = Canvas::new(px as u32, (px * STATES.len() as i32) as u32);
    for i in 0..STATES.len() {
        a.blit_over(0, i as i32 * px, &frame(&look(s, g, i), g, d, side));
    }
    let mut img = PartImage::new(a, &STATES, Layout::Vertical).at_scale(d);
    img.true_size = true;
    img
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blue::Variant;

    const GLYPHS: [Glyph; 4] = [Glyph::Minimize, Glyph::Maximize, Glyph::Restore, Glyph::Close];

    fn frame_pixels(img: &PartImage, state: State) -> Vec<u32> {
        let f = img.frame(state);
        (0..f.height)
            .flat_map(|y| (0..f.width).map(move |x| (x, y)))
            .map(|(x, y)| img.atlas.get(f.x + x, f.y + y))
            .collect()
    }

    fn fnv(img: &PartImage) -> u64 {
        crate::pins::fnv(&img.atlas)
    }

    fn each_tone(mut f: impl FnMut(crate::blue::Tone, Glyph, i32, &PartImage)) {
        for v in crate::blue::Tone::ALL {
            for g in GLYPHS {
                for d in [1, 2] {
                    f(v, g, d, &caption_button(v.scheme(), g, d));
                }
            }
        }
    }

    /// The sides a caption grown to 150% and 200% text asks for.
    const GROWN: [i32; 2] = [28, 34];

    #[test]
    fn grown_buttons_are_their_side_with_clear_corners_smooth_at_2() {
        for side in GROWN {
            for g in GLYPHS {
                for d in [1, 2] {
                    let img = caption_button_sized(Variant::Blue.scheme(), g, d, side);
                    let n = side * d;
                    assert_eq!((img.atlas.width, img.atlas.height), (n as u32, (5 * n) as u32));
                    for st in STATES {
                        let px = frame_pixels(&img, st);
                        let at = |x: i32, y: i32| px[(y * n + x) as usize] >> 24;
                        for (x, y) in [(0, 0), (n - 1, 0), (0, n - 1), (n - 1, n - 1)] {
                            assert!(at(x, y) < 16, "{g:?} {st:?} {side} at {d}: ({x}, {y})");
                        }
                        let partial = (0..4 * d)
                            .flat_map(|y| (0..4 * d).map(move |x| (x, y)))
                            .filter(|&(x, y)| (1..255).contains(&at(x, y)))
                            .count();
                        assert!(partial >= 2, "{g:?} {st:?} {side} at {d}: corner smooths");
                    }
                }
            }
        }
    }

    #[test]
    fn a_grown_glyph_keeps_whole_pixel_strokes_at_1() {
        let l = look(Variant::Blue.scheme(), Glyph::Minimize, 0);
        let c = frame(&l, Glyph::Minimize, 1, 28);
        let ink = shape::pack(l.ink);
        let rows: Vec<i32> = (1..27).filter(|&y| (7..16).all(|x| c.get(x, y) == ink)).collect();
        assert_eq!(rows, [17, 18, 19, 20], "the bar is 4 solid rows");
    }

    #[test]
    fn grown_caption_buttons_pin_at_scale_1_and_2() {
        let mut got = Vec::new();
        for v in crate::blue::Tone::ALL {
            for g in GLYPHS {
                for side in GROWN {
                    for d in [1, 2] {
                        let img = caption_button_sized(v.scheme(), g, d, side);
                        got.push((format!("{v:?} {g:?} {side} {d}"), fnv(&img)));
                    }
                }
            }
        }
        crate::pins::check("blue/caption_buttons_grown", &got);
    }

    #[test]
    fn caption_buttons_pin_at_scale_1_and_2() {
        let mut got = Vec::new();
        each_tone(|v, g, d, img| got.push((format!("{v:?} {g:?} {d}"), fnv(img))));
        crate::pins::check("blue/caption_buttons", &got);
    }
}
