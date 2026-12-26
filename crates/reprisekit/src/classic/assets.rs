//! The display preview's monitor, its desktop and the colour spectrum bar.

use crate::raster::{Canvas, EdgeStyle, Rect};
use crate::theme::{Color, ColorScheme};

pub const MONITOR_SIZE: (i32, i32) = (191, 168);
pub const MONITOR_SCREEN: (i32, i32, i32, i32) = (25, 24, 152, 112);
pub const SPECTRUM_SIZE: (i32, i32) = (153, 13);

pub fn spectrum(s: i32) -> Canvas {
    let (w, h) = (SPECTRUM_SIZE.0 * s, SPECTRUM_SIZE.1 * s);
    let mut c = Canvas::new(w as u32, h as u32);
    for x in 0..w {
        c.fill_rect(Rect::new(x, 0, 1, h), hue(x * 360 / w));
    }
    c
}

pub fn monitor(cs: &ColorScheme, s: i32) -> Canvas {
    let (w, h) = MONITOR_SIZE;
    let (sx, sy, sw, sh) = MONITOR_SCREEN;
    let mut c = Canvas::new(w as u32, h as u32);
    let bezel = Rect::new(sx - 13, sy - 14, sw + 26, sh + 28);
    c.fill_rect(bezel, cs.button_face);
    c.edge_t(bezel, EdgeStyle::ButtonRaised, cs, 1);
    c.edge_t(Rect::new(sx - 2, sy - 2, sw + 4, sh + 4), EdgeStyle::ButtonSunken, cs, 1);
    let mid = sx + sw / 2;
    let neck = Rect::new(mid - 15, bezel.bottom(), 31, 8);
    c.fill_rect(neck, cs.button_face);
    c.edge_t(neck, EdgeStyle::ButtonRaised, cs, 1);
    let foot = Rect::new(mid - 40, neck.bottom(), 81, 8);
    c.fill_rect(foot, cs.button_face);
    c.edge_t(foot, EdgeStyle::ButtonRaised, cs, 1);
    c.clear_rect(Rect::new(sx, sy, sw, sh));
    c.resample_box((w * s) as u32, (h * s) as u32)
}

fn hue(deg: i32) -> Color {
    let sector = deg / 60;
    let t = ((deg % 60) * 255 / 60) as u8;
    let (r, g, b) = match sector {
        0 => (255, t, 0),
        1 => (255 - t, 255, 0),
        2 => (0, 255, t),
        3 => (0, 255 - t, 255),
        4 => (t, 0, 255),
        _ => (255, 0, 255 - t),
    };
    Color::rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_monitor_and_its_screen_are_pinned_in_a_light_and_a_dark_scheme() {
        let dark = ColorScheme { button_face: Color::rgb(40, 44, 52), ..ColorScheme::default() };
        let mut got = Vec::new();
        for (name, cs) in [("light", ColorScheme::default()), ("dark", dark)] {
            for s in [1, 2] {
                let hash = crate::pins::fnv(&monitor(&cs, s));
                got.push((format!("monitor, {name} {s}"), hash));
            }
        }
        crate::pins::check("classic/monitor", &got);
    }

    #[test]
    fn the_spectrum_is_153x13_design_px_and_sweeps_every_column() {
        for s in [1, 2] {
            let c = spectrum(s);
            let (w, h) = (153 * s, 13 * s);
            assert_eq!((c.width as i32, c.height as i32), (w, h));
            assert_eq!(c.get(0, h / 2), 0xffff_0000, "red at the left edge");
            assert_ne!(c.get(1, h / 2), c.get(0, h / 2), "each column has its own hue");
            assert_eq!(c.get(w / 2, h - 1), c.get(w / 2, 0), "a column is one colour");
        }
    }
}
