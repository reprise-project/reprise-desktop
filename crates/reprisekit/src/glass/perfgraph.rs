//! The performance graphs on the window's paper: lines in the selection colour over a faint grid,
//! shaded below, and a meter as a rounded well filling from the foot. A peak meter's inside is
//! green rising from the foot, deeper at the foot, with a sheen down its middle.

use crate::perfart::{self, Graph, GraphInk, PerfLook};
use crate::raster::Canvas;
use crate::shape::{self, Stops, centre, mix, premul};
use crate::theme::{Color, ColorScheme};

/// The second line (swap) beside the selection colour.
const SECOND: Color = Color::rgb(0x8E, 0x44, 0xAD);
const WELL_W: i32 = 22;
const WELL_RADIUS: f64 = 3.0;
const MARGIN: i32 = 4;
/// A peak meter's green at its foot and at its top, and how much white its sheen adds.
const PEAK_LOW: Color = Color::rgb(0x1F, 0x8E, 0x2E);
const PEAK_HIGH: Color = Color::rgb(0x6C, 0xD8, 0x4A);
const PEAK_SHEEN: f64 = 0.35;

pub const LOOK: PerfLook = PerfLook {
    graph,
    meter,
    meter_ink,
};

fn meter_ink(cs: &ColorScheme) -> Color {
    cs.window_text
}

fn graph(g: &Graph, cs: &ColorScheme, w: i32, h: i32, d: i32) -> Canvas {
    let paper = premul(cs.window, 255);
    let text = premul(cs.window_text, 255);
    let ink = GraphInk {
        back: paper,
        grid: mix(paper, text, 0.08),
        lines: [premul(cs.hilight, 255), premul(SECOND, 255)],
        fills: [Some(premul(cs.hilight, 56)), None],
        half: 0.75,
    };
    perfart::paint_graph(g, &ink, w, h, d)
}

fn meter(fraction: f64, cs: &ColorScheme, w: i32, h: i32, label_h: i32, d: i32) -> Canvas {
    let (dw, dh) = (w.max(1) * d, h.max(1) * d);
    let k = f64::from(d);
    let paper = premul(cs.window, 255);
    let text = premul(cs.window_text, 255);
    let well = mix(paper, text, 0.10);
    let rim = mix(paper, text, 0.30);
    let accent = premul(cs.hilight, 255);
    let light = mix(accent, paper, 0.45);
    let ww = f64::from(WELL_W.min(w - 2 * MARGIN).max(4)) * k;
    let wx = (f64::from(dw) - ww) / 2.0;
    let wy = f64::from(MARGIN) * k;
    let wh = f64::from(h - label_h - MARGIN).max(4.0) * k - wy;
    let r = WELL_RADIUS * k;
    let top = wy + wh * (1.0 - fraction.clamp(0.0, 1.0));
    let mut c = Canvas::new(dw as u32, dh as u32);
    for y in 0..dh {
        for x in 0..dw {
            let (fx, fy) = (f64::from(x) - wx, f64::from(y) - wy);
            let outer = shape::rounded(fx, fy, ww, wh, r);
            let inner = shape::rounded(fx - k, fy - k, ww - 2.0 * k, wh - 2.0 * k, r - k);
            let filled = (f64::from(y) + 1.0 - top).clamp(0.0, 1.0);
            let t = ((f64::from(y) - wy) / wh).clamp(0.0, 1.0);
            let body = mix(well, mix(light, accent, t), filled);
            let mut px = paper;
            px = shape::over(shape::scale(rim, outer), px);
            px = mix(px, body, inner);
            c.put_raw(x, y, shape::pack(px));
        }
    }
    c
}

/// The inside of a peak meter: a faint well, lit from the foot to `level`; grey when not
/// `enabled`.
pub fn peak(level: f64, enabled: bool, cs: &ColorScheme, w: i32, h: i32, d: i32) -> Canvas {
    let (dw, dh) = (w.max(1) * d, h.max(1) * d);
    let paper = premul(cs.window, 255);
    let text = premul(cs.window_text, 255);
    let well = mix(paper, text, 0.06);
    let grey = mix(paper, text, 0.35);
    let green = [(0.0, premul(PEAK_LOW, 255)), (1.0, premul(PEAK_HIGH, 255))];
    let white = premul(Color::rgb(0xFF, 0xFF, 0xFF), 255);
    let top = f64::from(dh) * (1.0 - level.clamp(0.0, 1.0));
    let (wf, hf) = (f64::from(w.max(1)), f64::from(h.max(1)));
    let mut c = Canvas::new(dw as u32, dh as u32);
    for y in 0..dh {
        let lit = (f64::from(y) + 1.0 - top).clamp(0.0, 1.0);
        let t = 1.0 - (centre(y, d) + 0.5) / hf;
        for x in 0..dw {
            let across = ((centre(x, d) + 0.5) / wf * 2.0 - 1.0).abs();
            let body = match enabled {
                true => mix(Stops(&green).at(t), white, PEAK_SHEEN * (1.0 - across)),
                false => grey,
            };
            c.put_raw(x, y, shape::pack(mix(well, body, lit)));
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::super::Mode;
    use super::*;

    use crate::pins::fnv;

    #[test]
    fn the_area_under_the_line_is_shaded_and_above_it_is_paper() {
        let cs = super::super::colors(Mode::Light);
        let s = [0.5f32; 4];
        let g = Graph {
            lines: &[&s],
            span: 4,
            ticks: 0,
        };
        let c = graph(&g, &cs, 60, 40, 1);
        let paper = cs.window.argb();
        assert_eq!(c.get(30, 5), paper, "paper above the line");
        assert_ne!(c.get(30, 32), paper, "shaded below it");
    }

    #[test]
    fn the_meter_well_has_clear_corners_and_soft_edges_at_2() {
        let cs = super::super::colors(Mode::Light);
        let c = meter(0.6, &cs, 60, 90, perfart::METER_LABEL_H, 2);
        let paper = cs.window.argb();
        let wx = (60 - WELL_W) / 2 * 2;
        let wy = MARGIN * 2;
        assert_eq!(c.get(wx, wy), paper, "the well's corner stays paper");
        let soft = (0..8).any(|i| {
            let p = c.get(wx + i, wy + 1);
            p != paper && (p & 0xFF) != (c.get(wx + 20, wy + 1) & 0xFF)
        });
        assert!(soft, "the curved corner blends into the paper");
        let lit = c.get(60, 130);
        let empty = c.get(60, 30);
        assert_ne!(lit, empty, "filled from the foot, empty at the top");
    }

    #[test]
    fn a_peak_meter_lights_from_the_foot_in_green_and_greys_when_off() {
        let cs = super::super::colors(Mode::Light);
        for d in [1, 2] {
            let c = peak(0.5, true, &cs, 5, 40, d);
            let (top, foot) = (c.get(2 * d, 2 * d), c.get(2 * d, 38 * d));
            assert_ne!(top, foot, "@{d}: lit only from the foot");
            let g = (foot >> 8) & 0xFF;
            assert!(
                g > (foot >> 16) & 0xFF && g > foot & 0xFF,
                "@{d}: the lit part is green"
            );
            let edge = c.get(0, 38 * d);
            assert!((edge >> 8) & 0xFF < g, "@{d}: the sheen is in the middle");
            let off = peak(0.5, false, &cs, 5, 40, d);
            let f = off.get(2 * d, 38 * d);
            assert_eq!((f >> 16) & 0xFF, f & 0xFF, "@{d}: greyed when off");
        }
    }

    #[test]
    fn the_graph_and_meter_are_pinned_in_both_modes_at_1_and_2() {
        let s: Vec<f32> = (0..60)
            .map(|i| 0.5 + (i as f32 * 0.3).sin() * 0.4)
            .collect();
        let swap: Vec<f32> = s.iter().map(|v| v * 0.3).collect();
        let mut got = Vec::new();
        for mode in [Mode::Light, Mode::Dark] {
            let cs = super::super::colors(mode);
            for d in [1, 2] {
                let g = Graph {
                    lines: &[&s, &swap],
                    span: 60,
                    ticks: 7,
                };
                got.push((
                    format!("{mode:?} graph @{d}"),
                    fnv(&graph(&g, &cs, 200, 90, d)),
                ));
                for f in [0.0, 0.37, 1.0] {
                    let key = format!("{mode:?} meter {f} @{d}");
                    got.push((key, fnv(&meter(f, &cs, 60, 90, perfart::METER_LABEL_H, d))));
                }
                for (f, on) in [(0.0, true), (0.37, true), (1.0, true), (0.37, false)] {
                    let key = format!("{mode:?} peak {f} {on} @{d}");
                    got.push((key, fnv(&peak(f, on, &cs, 5, 60, d))));
                }
            }
        }
        crate::pins::check("glass/perf_graph", &got);
    }
}
