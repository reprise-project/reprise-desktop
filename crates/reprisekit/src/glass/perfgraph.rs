//! The performance graphs on the window's paper: lines in the selection colour over a faint grid,
//! shaded below, and a meter as such a graph holding its level across its width. A peak meter's
//! inside is green rising from the foot, deeper at the foot, with a sheen down its middle. Under
//! a High Contrast scheme ([`CONTRAST`]) the lines are solid in the window text on the window
//! colour, over a grid in the grey text colour.

use crate::perfart::{self, Graph, GraphInk, Peak, PerfLook};
use crate::raster::Canvas;
use crate::shape::{self, Stops, centre, mix, premul};
use crate::theme::{Color, ColorScheme};

/// The second line (swap) beside the selection colour.
const SECOND: Color = Color::rgb(0x8E, 0x44, 0xAD);
/// A peak meter's green at its foot and at its top, and how much white its sheen adds.
const PEAK_LOW: Color = Color::rgb(0x1F, 0x8E, 0x2E);
const PEAK_HIGH: Color = Color::rgb(0x6C, 0xD8, 0x4A);
const PEAK_SHEEN: f64 = 0.35;

pub const LOOK: PerfLook = PerfLook {
    graph,
    meter,
    meter_ink,
};

/// The graphs under a High Contrast scheme.
pub const CONTRAST: PerfLook = PerfLook {
    graph: contrast_graph,
    meter: contrast_meter,
    meter_ink,
};

fn meter_ink(cs: &ColorScheme) -> Color {
    cs.window_text
}

/// The graphs' paper, faint grid, selection-colour line and the shade under it.
fn ink(cs: &ColorScheme) -> GraphInk {
    let paper = premul(cs.window, 255);
    let text = premul(cs.window_text, 255);
    GraphInk {
        back: paper,
        grid: mix(paper, text, 0.08),
        lines: [premul(cs.hilight, 255), premul(SECOND, 255)],
        fills: [Some(premul(cs.hilight, 56)), None],
        half: 0.75,
    }
}

/// The graphs' ink under a High Contrast scheme: nothing shaded, each line 2 px wide so a whole
/// pixel of it is solid wherever it falls. The swap line takes the hot-track colour, or the menu
/// band's gradient end where the hot-track colour is the text's.
fn contrast_ink(cs: &ColorScheme) -> GraphInk {
    let second = match cs.hot_light == cs.window_text {
        true => cs.gradient_menu_band,
        false => cs.hot_light,
    };
    GraphInk {
        back: premul(cs.window, 255),
        grid: premul(cs.gray_text, 255),
        lines: [premul(cs.window_text, 255), premul(second, 255)],
        fills: [None, None],
        half: 1.0,
    }
}

fn graph(g: &Graph, cs: &ColorScheme, w: i32, h: i32, d: i32) -> Canvas {
    perfart::paint_graph(g, &ink(cs), w, h, d)
}

fn contrast_graph(g: &Graph, cs: &ColorScheme, w: i32, h: i32, d: i32) -> Canvas {
    perfart::paint_graph(g, &contrast_ink(cs), w, h, d)
}

fn meter(fraction: f64, cs: &ColorScheme, w: i32, h: i32, label_h: i32, d: i32) -> Canvas {
    level_meter(&ink(cs), fraction, cs, (w, h, label_h), d)
}

fn contrast_meter(fraction: f64, cs: &ColorScheme, w: i32, h: i32, label_h: i32, d: i32) -> Canvas {
    level_meter(&contrast_ink(cs), fraction, cs, (w, h, label_h), d)
}

/// A graph in `ink` holding `fraction` across its width above the value's band, on the graphs'
/// paper.
fn level_meter(
    ink: &GraphInk,
    fraction: f64,
    cs: &ColorScheme,
    (w, h, label_h): (i32, i32, i32),
    d: i32,
) -> Canvas {
    let level = [fraction.clamp(0.0, 1.0) as f32; 2];
    let g = Graph {
        lines: &[&level],
        span: level.len(),
        ticks: 0,
    };
    let (w, h) = (w.max(1), h.max(1));
    let mut c = Canvas::new((w * d) as u32, (h * d) as u32);
    c.fill_rect(c.bounds(), cs.window);
    let graph = perfart::paint_graph(&g, ink, w, (h - label_h).max(1), d);
    c.blit_over(0, 0, &graph);
    c
}

/// The inside of a peak meter: a faint well, lit from the foot to its level, its hold a lit row
/// above; grey when not enabled.
pub fn peak(pk: &Peak, cs: &ColorScheme, w: i32, h: i32, d: i32) -> Canvas {
    let (dw, dh) = (w.max(1) * d, h.max(1) * d);
    let paper = premul(cs.window, 255);
    let text = premul(cs.window_text, 255);
    let well = mix(paper, text, 0.06);
    let grey = mix(paper, text, 0.35);
    let green = [(0.0, premul(PEAK_LOW, 255)), (1.0, premul(PEAK_HIGH, 255))];
    let white = premul(Color::rgb(0xFF, 0xFF, 0xFF), 255);
    let top = f64::from(dh) * (1.0 - pk.level.clamp(0.0, 1.0));
    let held = pk.hold.map(|v| perfart::hold_rows(v, dh, d));
    let (wf, hf) = (f64::from(w.max(1)), f64::from(h.max(1)));
    let mut c = Canvas::new(dw as u32, dh as u32);
    for y in 0..dh {
        let mut lit = (f64::from(y) + 1.0 - top).clamp(0.0, 1.0);
        if held.as_ref().is_some_and(|r| r.contains(&y)) {
            lit = 1.0;
        }
        let t = 1.0 - (centre(y, d) + 0.5) / hf;
        for x in 0..dw {
            let across = ((centre(x, d) + 0.5) / wf * 2.0 - 1.0).abs();
            let body = match pk.enabled {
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
    fn a_meter_is_shaded_up_to_its_level_on_the_graphs_paper_and_grid() {
        let cs = super::super::colors(Mode::Light);
        let (paper, grid) = (cs.window.argb(), shape::pack(ink(&cs).grid));
        for d in [1, 2] {
            let c = meter(0.5, &cs, 60, 90, perfart::METER_LABEL_H, d);
            let x = 6 * d;
            let above = c.get(x, 20 * d);
            assert!(
                above == paper || above == grid,
                "@{d}: clear above the level"
            );
            for y in [50, 70] {
                let under = c.get(x, y * d);
                assert!(under != paper && under != grid, "@{d}: shaded at {y}");
            }
            assert_eq!(c.get(x, 85 * d), paper, "@{d}: the value's band is paper");
            let full = meter(1.0, &cs, 60, 90, perfart::METER_LABEL_H, d);
            assert_ne!(
                full.get(x, 20 * d),
                above,
                "@{d}: a full meter shades its top"
            );
        }
    }

    #[test]
    fn a_peak_meter_lights_from_the_foot_in_green_and_greys_when_off() {
        let cs = super::super::colors(Mode::Light);
        for d in [1, 2] {
            let at = |level, enabled| Peak {
                level,
                hold: None,
                enabled,
            };
            let c = peak(&at(0.5, true), &cs, 5, 40, d);
            let (top, foot) = (c.get(2 * d, 2 * d), c.get(2 * d, 38 * d));
            assert_ne!(top, foot, "@{d}: lit only from the foot");
            let g = (foot >> 8) & 0xFF;
            assert!(
                g > (foot >> 16) & 0xFF && g > foot & 0xFF,
                "@{d}: the lit part is green"
            );
            let edge = c.get(0, 38 * d);
            assert!((edge >> 8) & 0xFF < g, "@{d}: the sheen is in the middle");
            let off = peak(&at(0.5, false), &cs, 5, 40, d);
            let f = off.get(2 * d, 38 * d);
            assert_eq!((f >> 16) & 0xFF, f & 0xFF, "@{d}: greyed when off");
        }
    }

    #[test]
    fn under_a_high_contrast_scheme_the_graph_is_the_window_text_on_the_window_over_a_grey_grid() {
        use super::super::contrast::Contrast;
        let s = [0.5f32; 4];
        let g = Graph {
            lines: &[&s],
            span: 4,
            ticks: 0,
        };
        let mut got = Vec::new();
        for c in Contrast::ALL {
            let cs = c.colors();
            for d in [1, 2] {
                let what = format!("{} @{d}", c.name());
                let img = contrast_graph(&g, &cs, 60, 40, d);
                let paper = cs.window.argb();
                assert_eq!(
                    img.get(30 * d, 5 * d),
                    paper,
                    "{what}: paper above the line"
                );
                assert_eq!(img.get(30 * d, 32 * d), paper, "{what}: unshaded below it");
                assert_eq!(
                    img.get(30 * d, 39 * d),
                    cs.gray_text.argb(),
                    "{what}: the grid"
                );
                let inked = |c: &Canvas, x: i32| {
                    (0..c.height as i32).any(|y| c.get(x, y) == cs.window_text.argb())
                };
                assert!(inked(&img, 30 * d), "{what}: the line is solid");
                let m = contrast_meter(0.5, &cs, 60, 90, perfart::METER_LABEL_H, d);
                let x = 6 * d;
                assert!(inked(&m, x), "{what}: the level is solid");
                assert_eq!(m.get(x, 85 * d), paper, "{what}: the value's band is paper");
                assert_eq!(meter_ink(&cs), cs.window_text, "{what}: the value");
                let [first, second] = contrast_ink(&cs).lines.map(shape::pack);
                assert!(
                    first != second && second != paper,
                    "{what}: the swap line stands apart, {second:08x}"
                );
                let (high, low) = ([0.75f32; 4], [0.25f32; 4]);
                let both = Graph {
                    lines: &[&high, &low],
                    span: 4,
                    ticks: 0,
                };
                let two = contrast_graph(&both, &cs, 60, 40, d);
                let shows = |ink: u32| two.pixels.contains(&ink);
                assert!(
                    shows(first) && shows(second),
                    "{what}: both lines are drawn"
                );
                got.push((format!("{} graph @{d}", c.name()), fnv(&img)));
                got.push((format!("{} two lines @{d}", c.name()), fnv(&two)));
                got.push((format!("{} meter @{d}", c.name()), fnv(&m)));
            }
        }
        crate::pins::check("glass/perf_contrast", &got);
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
                    let pk = Peak {
                        level: f,
                        hold: None,
                        enabled: on,
                    };
                    got.push((key, fnv(&peak(&pk, &cs, 5, 60, d))));
                }
            }
        }
        crate::pins::check("glass/perf_graph", &got);
    }
}
