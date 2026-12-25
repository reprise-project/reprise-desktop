//! The rebar's parts: the background behind every band, and the line along the top of each band
//! after the first.

use crate::blue::scheme::{Face, stops};
use crate::blue::{Tone, Variant};
use crate::metrics::RebarMetrics;
use crate::raster::{Canvas, Fill, Insets};
use crate::shape::{self, Px, Stops};
use crate::style::{Layout, Part, PartImage, State};
use crate::theme::Color;

/// The background's design size, stretched to whatever the rebar is.
const W: i32 = 320;
const H: i32 = 13;

/// The bottom rows the stretch keeps whole.
const BOTTOM: i32 = 4;

/// Rows from here down are whole design rows: at any scale each takes its row's middle.
const SHADE_ROW: i32 = H - 2;

/// The smallest gap in summed channels between the middle rows and `inner` that the down shading
/// leans across; nearer than this the face has no shading.
const LEAN_MIN: f64 = 8.0;

const LINE_W: i32 = 1;
const LINE_H: i32 = 2;

pub(super) fn metrics(v: Tone) -> RebarMetrics {
    let band_top = match v.variant {
        Variant::Blue | Variant::Olive | Variant::Silver | Variant::Ember | Variant::Steel => 0,
        Variant::Slate
        | Variant::Sapphire
        | Variant::Obsidian
        | Variant::Cobalt
        | Variant::Carbon => 2,
    };
    RebarMetrics { top: 0, first_line: false, closing: 0, band_top }
}

pub(super) fn inks(v: Tone) -> Vec<(Part, State, Color)> {
    vec![(Part::RebarBand, State::Normal, v.scheme().inks.rebar_label)]
}

pub(super) fn parts(v: Tone, d: i32) -> Vec<(Part, PartImage)> {
    let s = v.scheme();
    vec![(Part::Rebar, background(&s.rebar, d)), (Part::RebarBand, band_line(&s.rebar_band, d))]
}

fn light(p: Px) -> f64 {
    p.1.iter().sum()
}

fn background(face: &Face, d: i32) -> PartImage {
    let across = stops(face.across);
    let down = stops(face.down);
    let (across, down) = (Stops(&across), Stops(&down));
    let inner = shape::premul(face.inner, 255);
    let rim = shape::premul(face.rim, 255);
    let closes = face.down.last().is_some_and(|&(_, c)| c == face.rim);
    let mid =
        (0..H - BOTTOM).map(|r| light(down.at((f64::from(r) + 0.5) / f64::from(H)))).sum::<f64>()
            / f64::from(H - BOTTOM);
    let reach = light(inner) - mid;
    let lean = |t: f64| {
        if reach.abs() < LEAN_MIN { 0.0 } else { (light(down.at(t)) - mid) / reach }
    };
    let canvas = shape::draw(W, H, d, |x, y| {
        let row = y as i32 / d;
        if closes && row == H - 1 {
            return rim;
        }
        let v = if row >= SHADE_ROW { f64::from(row) } else { shape::centre(y as i32, d) };
        let u = shape::centre(x as i32, d);
        let t = |p: f64, n: i32| (p + 0.5) / f64::from(n);
        shape::mix(across.at(t(u, W)), inner, lean(t(v, H)))
    });
    PartImage::new(canvas, &[State::Normal], Layout::Vertical)
        .sizing(Insets::new(0, 0, 0, BOTTOM))
        .fill(Fill::StretchCentred)
        .at_scale(d)
}

fn band_line(face: &Face, d: i32) -> PartImage {
    let down = stops(face.down);
    let down = Stops(&down);
    let canvas: Canvas = shape::draw(LINE_W, LINE_H, d, |_, y| {
        let row = y as i32 / d;
        down.at((f64::from(row) + 0.5) / f64::from(LINE_H))
    });
    PartImage::new(canvas, &[State::Normal], Layout::Vertical).at_scale(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raster::Rect;

    fn part(v: Tone, part: Part, d: i32) -> PartImage {
        parts(v, d).into_iter().find(|(p, _)| *p == part).expect("the part").1
    }

    use crate::pins::fnv;

    fn drawn(v: Tone, w: i32, h: i32, s: i32) -> Canvas {
        let mut c = Canvas::new((w * s) as u32, (h * s) as u32);
        crate::blue::style_for(v).at_scale(s).draw(
            &mut c,
            Rect::new(0, 0, w * s, h * s),
            Part::Rebar,
            State::Normal,
            s,
        );
        c
    }

    #[test]
    fn rebar_pins_at_scale_1_and_2() {
        let mut got = Vec::new();
        for v in Tone::ALL {
            for d in [1, 2] {
                for p in [Part::Rebar, Part::RebarBand] {
                    got.push((format!("{v:?} {p:?} {d}"), fnv(&part(v, p, d).atlas)));
                }
            }
        }
        crate::pins::check("blue/rebar", &got);
    }

    #[test]
    fn the_background_stretches_with_its_bottom_rows_whole() {
        for v in Tone::ALL {
            for s in [1, 2] {
                let a = drawn(v, 792, 86, s);
                let src = part(v, Part::Rebar, s).atlas;
                let (w, h) = (792 * s, 86 * s);
                for x in [0, 400 * s, w - 1] {
                    let sx = (2 * x + 1) * W * s / (2 * w);
                    for k in 1..=BOTTOM * s {
                        let (y, sy) = (h - k, H * s - k);
                        assert_eq!(a.get(x, y), src.get(sx, sy), "{v:?} at {s}: {x},{y}");
                    }
                }
            }
        }
    }
}
