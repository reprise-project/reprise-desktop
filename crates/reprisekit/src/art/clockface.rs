//! The analog clock on the Date and Time sheet: twelve hour dots on an ellipse and three hands,
//! drawn from geometry straight onto the page's face at the canvas's device scale.

use crate::paint::Paint;
use crate::raster::{Canvas, Rect};
use crate::shape::{Px, over, pack, polygon, premul, rounded, scale, stroke, unpack};
use crate::theme::{Color, ColorScheme};

const DOT: Color = Color::rgb(0, 255, 255);
const DOT_SHADE: Color = Color::rgb(0, 0, 0);
const HAND: Color = Color::rgb(0, 128, 128);
const INSET: i32 = 4;
const HOUR_LEN: f64 = 0.6;
const MINUTE_LEN: f64 = 0.78;
const SECOND_LEN: f64 = 0.8;
/// The hour and minute hands' widths at their base, 100% px: they grow with the text.
const HOUR_W: i32 = 10;
const MINUTE_W: i32 = 8;
/// The second hand's width, px at any text size, so it stays one whole pixel at scale 1.
const SECOND_W: f64 = 1.0;
/// An hour dot's side, 100% px: it grows with the text. Its corners round over a third of its
/// side, so it reads round and keeps whole edge pixels at scale 1.
const DOT_D: i32 = 3;
/// How far down and right of a dot its shade sits, and how far up-left and down-right of a hand
/// its highlight and its shadow, px.
const SHADE: f64 = 1.0;
const LIT: f64 = -1.0;
const SHADOW: f64 = 2.0;

/// The hour dots', their shade's and the hands' inks: under a High Contrast scheme the button text
/// on its shadow.
fn inks(cs: &ColorScheme) -> (Color, Color, Color) {
    if crate::schemes::is_high_contrast(cs) {
        (cs.button_text, cs.button_shadow, cs.button_text)
    } else {
        (DOT, DOT_SHADE, HAND)
    }
}

/// What the clock shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Face {
    pub h: u32,
    pub m: u32,
    pub s: u32,
}

fn geometry(r: Rect) -> (i32, i32, i32, i32) {
    (
        r.x + r.width / 2,
        r.y + r.height / 2,
        r.width / 2 - INSET,
        r.height / 2 - INSET,
    )
}

/// The pixel hour dot `k` (0 at twelve, clockwise) starts from on the ellipse.
pub fn dot(r: Rect, k: u32) -> (i32, i32) {
    let (cx, cy, rx, ry) = geometry(r);
    let a = f64::from(k) * std::f64::consts::PI / 6.0;
    (
        cx + (f64::from(rx) * a.sin()).round() as i32,
        cy - (f64::from(ry) * a.cos()).round() as i32,
    )
}

/// The middle of hour dot `k`, `d` px across: on whole pixels, so an odd dot covers whole pixels at
/// scale 1.
fn dot_centre(r: Rect, k: u32, d: i32) -> (f64, f64) {
    let (x, y) = dot(r, k);
    let from = |v: i32| f64::from(v - d / 2) + f64::from(d) / 2.0;
    (from(x), from(y))
}

/// `angle` in radians clockwise from twelve; `len` a fraction of the ellipse.
fn reach(r: Rect, angle: f64, len: f64) -> (f64, f64) {
    let (cx, cy, rx, ry) = geometry(r);
    (
        f64::from(cx) + f64::from(rx) * len * angle.sin(),
        f64::from(cy) - f64::from(ry) * len * angle.cos(),
    )
}

/// Radians clockwise from twelve.
fn angles(f: Face) -> (f64, f64, f64) {
    let tau = std::f64::consts::TAU;
    let s = f64::from(f.s % 60);
    let m = f64::from(f.m % 60) + s / 60.0;
    let h = f64::from(f.h % 12) + m / 60.0;
    (h / 12.0 * tau, m / 60.0 * tau, s / 60.0 * tau)
}

/// Draw the clock in `r` (logical px), worked out afresh for each device pixel at `p`'s scale
/// times the canvas's. The dots and the hour and minute hands grow with `p.text`; the second
/// hand, the dots' shade and the hands' bevel keep their px. The second hand inverts what it
/// crosses.
pub fn draw(c: &mut Canvas, p: &Paint, r: Rect, face: Face) {
    let k = f64::from(p.s * c.scale());
    let dev = |(x, y): (f64, f64)| (x * k, y * k);
    let (ha, ma, sa) = angles(face);
    let (dot_ink, shade_ink, hand_ink) = inks(p.cs);
    let (cx, cy, _, _) = geometry(r);
    let centre = (f64::from(cx), f64::from(cy));
    let dot_d = p.text.len(DOT_D).max(DOT_D);
    let side = f64::from(dot_d) * k;
    let (mid, corner) = (side / 2.0, side / 3.0);
    let dots: Vec<(f64, f64)> = (0..12).map(|i| dev(dot_centre(r, i, dot_d))).collect();
    let half = |w: i32| f64::from(p.text.len(w)) / 2.0;
    let mut kites: Vec<([(f64, f64); 3], Color)> = Vec::new();
    for (angle, len, half) in [
        (ha, HOUR_LEN, half(HOUR_W)),
        (ma, MINUTE_LEN, half(MINUTE_W)),
    ] {
        let tip = reach(r, angle, len);
        let (dx, dy) = (angle.cos() * half, angle.sin() * half);
        let kite = [
            (centre.0 - dx, centre.1 - dy),
            tip,
            (centre.0 + dx, centre.1 + dy),
        ];
        for (off, ink) in [
            (LIT, p.cs.button_hilight),
            (SHADOW, p.cs.button_shadow),
            (0.0, hand_ink),
        ] {
            kites.push((kite.map(|(x, y)| dev((x + off, y + off))), ink));
        }
    }
    // Through pixel middles, so a second hand at a quarter is one whole pixel wide at scale 1.
    let mid_of = |(x, y): (f64, f64)| dev((x + 0.5, y + 0.5));
    let sweep = [mid_of(centre), mid_of(reach(r, sa, SECOND_LEN))];
    let sweep_w = SECOND_W * k;
    let solid = |ink: Color, cover: f64| scale(premul(ink, 255), cover);
    let area = r.scaled(p.s * c.scale());
    c.in_device_px(|c| {
        let mut buf = Layer::read(c, area);
        // Each shape paints only its own box, in stacking order: a pixel a shape misses keeps
        // its value, so every pixel ends as one pass over all the shapes would leave it.
        let shade = SHADE * k;
        for &(dx, dy) in &dots {
            let (left, top) = (dx - mid, dy - mid);
            buf.paint((left + shade, top + shade, side, side), |fx, fy, px| {
                let (x0, y0) = (fx - dx + mid, fy - dy + mid);
                let under = rounded(x0 - shade, y0 - shade, side, side, corner);
                over(solid(shade_ink, under), px)
            });
            buf.paint((left, top, side, side), |fx, fy, px| {
                let (x0, y0) = (fx - dx + mid, fy - dy + mid);
                over(solid(dot_ink, rounded(x0, y0, side, side, corner)), px)
            });
        }
        for (pts, ink) in &kites {
            buf.paint(bounds(pts, 0.0), |fx, fy, px| {
                over(solid(*ink, polygon(fx, fy, pts)), px)
            });
        }
        buf.paint(bounds(&sweep, sweep_w / 2.0), |fx, fy, px| {
            let across = stroke(fx, fy, &sweep, sweep_w);
            if across > 0.0 {
                inverted(px, across)
            } else {
                px
            }
        });
        buf.write(c);
    });
}

/// `pts`' box grown by `pad` on every side, as (x, y, width, height).
fn bounds(pts: &[(f64, f64)], pad: f64) -> (f64, f64, f64, f64) {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for &(x, y) in pts {
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
    }
    (x0 - pad, y0 - pad, x1 - x0 + 2.0 * pad, y1 - y0 + 2.0 * pad)
}

/// A device-px rect of a canvas unpacked for painting shape by shape.
struct Layer {
    area: Rect,
    px: Vec<Px>,
}

impl Layer {
    fn read(c: &Canvas, area: Rect) -> Layer {
        let rows = area.y..area.bottom();
        let px = rows.flat_map(|y| (area.x..area.right()).map(move |x| unpack(c.get(x, y))));
        Layer {
            area,
            px: px.collect(),
        }
    }

    /// `f(x, y, px)` on each pixel the box (x, y, width, height) touches, a px of margin round it.
    fn paint(&mut self, (x, y, w, h): (f64, f64, f64, f64), f: impl Fn(f64, f64, Px) -> Px) {
        let a = self.area;
        let span = |lo: f64, len: f64, from: i32, to: i32| {
            (lo.floor() as i32 - 1).max(from)..((lo + len).ceil() as i32 + 1).min(to)
        };
        for py in span(y, h, a.y, a.bottom()) {
            for px in span(x, w, a.x, a.right()) {
                let i = ((py - a.y) * a.width + px - a.x) as usize;
                self.px[i] = f(f64::from(px), f64::from(py), self.px[i]);
            }
        }
    }

    fn write(&self, c: &mut Canvas) {
        let a = self.area;
        for (i, &px) in self.px.iter().enumerate() {
            let i = i as i32;
            c.put_raw(a.x + i % a.width, a.y + i / a.width, pack(px));
        }
    }
}

/// `px` with `share` (0..1) of it turned into its colour's complement, alpha kept.
fn inverted(px: Px, share: f64) -> Px {
    let (a, ch) = px;
    let flip = ch.map(|v| v + (a - 2.0 * v) * share);
    (a, flip)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::classic_paint;
    use crate::pins::fnv;
    use crate::theme::Theme;

    const R: Rect = Rect {
        x: 225,
        y: 68,
        width: 132,
        height: 100,
    };

    /// The clock drawn at 3:00:00 (or `face`) on the button face of a canvas at `scale`.
    fn drawn(p: &Paint, face: Face, scale: i32) -> Canvas {
        let mut c = Canvas::with_scale(400, 200, scale);
        c.fill_rect(c.bounds(), p.cs.button_face);
        draw(&mut c, p, R, face);
        c
    }

    fn at(c: &Canvas, x: i32, y: i32) -> u32 {
        c.pixels[(y * c.device_size().0 as i32 + x) as usize]
    }

    #[test]
    fn the_dots_sit_on_the_ellipse() {
        assert_eq!(dot(R, 0), (291, 72));
        assert_eq!(dot(R, 1), (322, 78));
        assert_eq!(dot(R, 2), (345, 95));
        assert_eq!(dot(R, 3), (353, 118));
        assert_eq!(dot(R, 6), (291, 164));
        assert_eq!(dot(R, 9), (229, 118));
    }

    #[test]
    fn draws_dots_and_hands() {
        let cs = Theme::default().colors;
        let p = classic_paint(&cs, 1);
        let c = drawn(&p, Face { h: 3, m: 0, s: 0 }, 1);
        for (x, y) in [(291, 71), (290, 72), (291, 72), (292, 72), (291, 73)] {
            assert_eq!(
                c.get(x, y),
                DOT.argb(),
                "the dot at twelve covers ({x}, {y})"
            );
        }
        assert_ne!(c.get(290, 71), DOT.argb(), "its corners round off");
        assert_eq!(
            c.get(292, 74),
            DOT_SHADE.argb(),
            "its shade, down and right"
        );
        assert_eq!(c.get(310, 118), HAND.argb());
        assert_eq!(c.get(290, 100), HAND.argb());
        let lit = c.get(288, 100);
        assert!(
            lit >> 16 & 0xFF > 0xE0,
            "the highlight left of the minute hand: {lit:08X}"
        );
        let c = drawn(&p, Face { h: 3, m: 0, s: 30 }, 1);
        assert_eq!(c.get(291, 150), cs.button_face.inverted().argb());
        assert_eq!(
            c.get(R.x, R.y),
            cs.button_face.argb(),
            "a corner keeps the face"
        );
    }

    #[test]
    fn the_second_hand_keeps_one_pixel_at_any_text_size() {
        let cs = Theme::default().colors;
        let (face, inverted) = (cs.button_face.argb(), cs.button_face.inverted().argb());
        for text in [(1, 1), (3, 2), (2, 1)] {
            let p = Paint {
                text: crate::theme::TextUnits::new(text.0, text.1),
                ..classic_paint(&cs, 1)
            };
            let c = drawn(&p, Face { h: 3, m: 0, s: 30 }, 1);
            let row: Vec<u32> = (289..294).map(|x| c.get(x, 150)).collect();
            assert_eq!(row, [face, face, inverted, face, face], "text {text:?}");
            let c = drawn(&p, Face { h: 3, m: 0, s: 30 }, 2);
            let row: Vec<u32> = (580..586).map(|x| at(&c, x, 300)).collect();
            assert_eq!(
                row,
                [face, face, inverted, inverted, face, face],
                "text {text:?} @2"
            );
        }
    }

    #[test]
    fn the_dots_grow_with_the_text() {
        let cs = Theme::default().colors;
        let p = Paint {
            text: crate::theme::TextUnits::new(3, 2),
            ..classic_paint(&cs, 1)
        };
        let c = drawn(&p, Face::default(), 1);
        let row: Vec<bool> = (286..297).map(|x| c.get(x, 72) == DOT.argb()).collect();
        assert_eq!(
            row.iter().filter(|&&on| on).count(),
            5,
            "5 px across at 150%: {row:?}"
        );
    }

    /// Scale 2 is a drawing of its own: the same device pixels whether the canvas or the paint
    /// carries the scale, soft edges on the dots and hands, and not scale 1 doubled.
    #[test]
    fn scale_2_draws_soft_edges_afresh() {
        let cs = Theme::default().colors;
        let face = Face { h: 10, m: 9, s: 30 };
        let two = drawn(&classic_paint(&cs, 1), face, 2);
        let mut flat = Canvas::new(800, 400);
        flat.fill_rect(flat.bounds(), cs.button_face);
        draw(&mut flat, &classic_paint(&cs, 2), R, face);
        assert_eq!(two.pixels, flat.pixels, "the canvas's scale or the paint's");
        let one = drawn(&classic_paint(&cs, 1), face, 1);
        let mut doubled = Canvas::with_scale(400, 200, 2);
        for (x, y) in (0..400).flat_map(|x| (0..200).map(move |y| (x, y))) {
            doubled.put_raw(x, y, one.get(x, y));
        }
        assert_ne!(doubled.pixels, two.pixels, "not scale 1 doubled");
        let solid = [
            cs.button_face,
            cs.button_hilight,
            cs.button_shadow,
            DOT,
            DOT_SHADE,
            HAND,
        ]
        .map(Color::argb);
        let soft = |x0: i32, y0: i32, w: i32, h: i32| {
            (x0..x0 + w)
                .flat_map(|x| (y0..y0 + h).map(move |y| (x, y)))
                .filter(|&(x, y)| {
                    let v = at(&two, x, y);
                    !solid.contains(&v) && v != cs.button_face.inverted().argb()
                })
                .count()
        };
        let (dx, dy) = dot(R, 0);
        assert!(
            soft(2 * dx - 4, 2 * dy - 4, 10, 10) >= 4,
            "the dot's rim is soft"
        );
        let (cx, cy, _, _) = geometry(R);
        assert!(
            soft(2 * cx - 60, 2 * cy - 40, 60, 40) >= 20,
            "the hour hand's edges are soft"
        );
    }

    #[test]
    fn under_high_contrast_the_dots_and_hands_are_the_button_text() {
        for (name, theme) in crate::schemes::high_contrast_themes() {
            let p = theme.paint();
            let cs = p.cs;
            for d in [1, 2] {
                let c = drawn(&p, Face { h: 10, m: 9, s: 30 }, d);
                let odd = c
                    .pixels
                    .iter()
                    .find(|&&v| !crate::schemes::in_scheme(cs, v));
                assert_eq!(odd, None, "{name} @{d}: only the scheme's colours");
                let inked = c
                    .pixels
                    .iter()
                    .filter(|&&v| v == cs.button_text.argb())
                    .count();
                assert!(
                    inked > 100 * (d * d) as usize,
                    "{name} @{d}: {inked} px of button text"
                );
            }
            let c = drawn(&p, Face { h: 3, m: 0, s: 0 }, 1);
            assert_eq!(
                c.get(291, 72),
                cs.button_text.argb(),
                "{name}: the dot at twelve"
            );
            assert_eq!(
                c.get(310, 118),
                cs.button_text.argb(),
                "{name}: the hour hand"
            );
        }
    }

    /// The clock's pixels at two times in Classic and Blue, at scale 1 and 2.
    #[test]
    fn the_clock_pins_at_scale_1_and_2() {
        use crate::interface::Interface;
        use crate::interfaces::theme_for;
        let mut got = Vec::new();
        for look in [Interface::Classic, Interface::Blue] {
            let theme = theme_for(look);
            for face in [Face { h: 10, m: 9, s: 30 }, Face { h: 3, m: 41, s: 5 }] {
                for d in [1, 2] {
                    let c = drawn(&theme.paint(), face, d);
                    let key = format!("{look:?} {:02}:{:02}:{:02} {d}", face.h, face.m, face.s);
                    got.push((key, fnv(&c)));
                }
            }
        }
        let distinct: std::collections::HashSet<u64> = got.iter().map(|(_, h)| *h).collect();
        assert_eq!(
            distinct.len(),
            got.len(),
            "every look, time and scale draws its own"
        );
        crate::pins::check("art/clockface", &got);
    }
}
