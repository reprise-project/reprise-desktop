//! Reprise Blue's Start pill: flat on the left, its right end rounded, shaded down and across by
//! its scheme's faces.

use crate::blue::scheme::{Face, Metrics, Scheme, stops};
use crate::raster::{Canvas, Insets};
use crate::shape::{self, CLEAR, Px, Stops};
use crate::style::{Layout, PartImage, State};

/// How far in and down each right corner's curve reaches on a 20 px cap, design px.
const END_NARROW: (f64, f64) = (5.5, 15.0);

/// On a 22 px right cap: a short straight run is left in the middle.
const END_WIDE: (f64, f64) = (6.0, 12.0);

fn end(m: &Metrics) -> (f64, f64) {
    if m.start_right > 20 { END_WIDE } else { END_NARROW }
}

const STATES: [State; 3] = [State::Normal, State::Hot, State::Pressed];

/// One [`Metrics::start_width`] x `taskbar_height` frame per state, at `d` device px per design px.
pub fn start_button(s: &Scheme, d: i32) -> PartImage {
    start_button_sized(s, d, s.metrics.start_width(), s.metrics.taskbar_height)
}

/// `w` x `h` design px, for a bar grown with the text: the middle takes the extra width; the
/// rounded end and the shading grow with the height.
pub fn start_button_sized(s: &Scheme, d: i32, w: i32, h: i32) -> PartImage {
    let m = s.metrics;
    let (rx, ry) = end(&m);
    let k = f64::from(h) / f64::from(m.taskbar_height);
    let end = (rx * k, ry * k);
    let faces = [&s.start_button.normal, &s.start_button.hot, &s.start_button.pressed];
    let mut a = Canvas::new((w * d) as u32, (h * d) as u32 * faces.len() as u32);
    for (i, f) in faces.into_iter().enumerate() {
        a.blit_over(0, i as i32 * h * d, &frame(f, &m, (w, h), end, d));
    }
    PartImage::new(a, &STATES, Layout::Vertical)
        .sizing(Insets::new(m.start_left, 0, m.start_right, 0))
        .at_scale(d)
}

/// `(rx, ry)` is the end's curve. The caps shade across as they do at `m`'s own width; the middle
/// takes the extra width.
fn frame(f: &Face, m: &Metrics, (w, h): (i32, i32), (rx, ry): (f64, f64), d: i32) -> Canvas {
    let w0 = f64::from(m.start_width());
    let extra = f64::from(w) - w0;
    let k = f64::from(d);
    let (down, across) = (stops(f.down), stops(f.across));
    let (down, across) = (Stops(&down), Stops(&across));
    // `across` shades the face relative to the middle, so the middle stays `down` alone.
    let mid = f64::from(m.start_left + m.start_middle / 2) + 0.5;
    let level = across.at(mid / w0);
    let (left, right) = (f64::from(m.start_left), f64::from(m.start_left + m.start_middle) + extra);
    let rim = shape::premul(f.rim, 255);
    let (fw, fh) = (f64::from(w) * k, f64::from(h) * k);
    shape::draw(w, h, d, |x, y| {
        let outer = pill(x, y, fw, fh, rx * k, ry * k);
        if outer == 0.0 {
            return CLEAR;
        }
        let inner = pill(x, y - k, fw - k, fh - 2.0 * k, (rx - 1.0) * k, (ry - 1.0) * k);
        let cx = shape::centre(x as i32, d) + 0.5;
        let cy = shape::centre(y as i32, d) + 0.5;
        // The rim draws the end itself, so `across` stops at the column inside it.
        let side = if (left..=right).contains(&cx) {
            level
        } else {
            let x = if cx < left { cx } else { cx - extra };
            across.at(x.min(w0 - 1.5) / w0)
        };
        let fill = shade(down.at(cy / f64::from(h)), side, level);
        shape::shares(&[(rim, outer - inner), (fill, inner)])
    })
}

fn shade(base: Px, across: Px, level: Px) -> Px {
    (255.0, std::array::from_fn(|i| (base.1[i] + across.1[i] - level.1[i]).clamp(0.0, 255.0)))
}

/// Coverage of the device pixel at (`x`, `y`) by a `w` x `h` bar flat on the left, its right
/// corners ellipses of `rx` by `ry`. The bar is convex, so a pixel with four corners inside is
/// whole.
fn pill(x: f64, y: f64, w: f64, h: f64, rx: f64, ry: f64) -> f64 {
    if x >= w || y >= h || x + 1.0 <= 0.0 || y + 1.0 <= 0.0 {
        return 0.0;
    }
    let inside = |px: f64, py: f64| {
        if px < 0.0 || py < 0.0 || px > w || py > h {
            return false;
        }
        let ex = px - (w - rx);
        let ey = if py < ry {
            ry - py
        } else if py > h - ry {
            py - (h - ry)
        } else {
            0.0
        };
        ex <= 0.0 || ey <= 0.0 || (ex / rx).powi(2) + (ey / ry).powi(2) <= 1.0
    };
    if [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)]
        .iter()
        .all(|&(dx, dy)| inside(x + dx, y + dy))
    {
        return 1.0;
    }
    let mut n = 0;
    for j in 0..8 {
        for i in 0..8 {
            if inside(x + (f64::from(i) + 0.5) / 8.0, y + (f64::from(j) + 0.5) / 8.0) {
                n += 1;
            }
        }
    }
    f64::from(n) / 64.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blue::Variant;
    use crate::raster::Rect;

    fn frame_of(img: &PartImage, state: State) -> (i32, i32, Vec<u32>) {
        let r: Rect = img.frame(state);
        let c = img.atlas.copy_rect(r);
        (r.width, r.height, c.pixels)
    }

    #[test]
    fn start_pill_middle_stretches_cleanly() {
        for v in Variant::ALL {
            let m = v.scheme().metrics;
            for d in [1, 2] {
                let img = start_button(v.scheme(), d);
                for st in STATES {
                    let (w, h, px) = frame_of(&img, st);
                    for y in 0..h {
                        let row = &px[(y * w) as usize..((y + 1) * w) as usize];
                        let first = row[(m.start_left * d) as usize];
                        for x in m.start_left * d..(m.start_left + m.start_middle) * d {
                            assert_eq!(row[x as usize], first, "{v:?} {st:?} d={d} ({x}, {y})");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn start_pill_pins_at_scale_1_and_2() {
        let mut got = Vec::new();
        for v in crate::blue::Tone::ALL {
            for d in [1, 2] {
                let img = start_button(v.scheme(), d);
                for st in STATES {
                    let frame = img.atlas.copy_rect(img.frame(st));
                    got.push((format!("{v:?} {d} {st:?}"), crate::pins::fnv(&frame)));
                }
            }
        }
        crate::pins::check("blue/start_pill", &got);
    }
}
