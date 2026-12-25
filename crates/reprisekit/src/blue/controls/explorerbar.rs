//! The explorer bar's title strip with its closing line, and its close box.

use crate::blue::Tone;
use crate::blue::scheme::{Face, stops};
use crate::metrics::BarMetrics;
use crate::raster::{Canvas, Insets};
use crate::shape::{self, CLEAR, Px, Stops, centre, premul};
use crate::style::{Layout, Part, PartImage, State};
use crate::theme::Color;

const STRIP_W: i32 = 200;
const CLOSE_W: i32 = 20;
const CLOSE_H: i32 = 17;
const CLOSE_R: f64 = 3.5;
const X_TOP: f64 = 5.0;
const X_BOTTOM: f64 = 12.0;
const X_LEFT: f64 = 5.0;
const X_RIGHT: f64 = 14.0;
const X_ACROSS: f64 = 2.0;

pub(super) fn parts(v: Tone, d: i32) -> Vec<(Part, PartImage)> {
    let s = v.scheme();
    let head = PartImage::new(strip(&s.explorer_bar_header, d), &[State::Normal], Layout::Vertical)
        .sizing(Insets::new(0, 0, 1, 1))
        .outset(Insets::new(0, 0, 0, 1))
        .at_scale(d);
    vec![
        (Part::ExplorerBarHeader, head),
        (Part::ExplorerBarClose, close_sized(v, d, CLOSE_W, CLOSE_H)),
    ]
}

/// Its X grows as its height; the rim and corners keep their size.
pub(super) fn close_sized(v: Tone, d: i32, w: i32, h: i32) -> PartImage {
    let s = v.scheme();
    let (hot, pressed) = (&s.explorer_bar_close_hot, &s.explorer_bar_close_pressed);
    let atlas = close([None, Some(hot), Some(pressed)], hot.mark.unwrap_or(hot.rim), (w, h), d);
    PartImage::new(atlas, &[State::Normal, State::Hot, State::Pressed], Layout::Vertical)
        .at_scale(d)
}

fn along(v: i32, d: i32, len: i32) -> f64 {
    (centre(v, d) + 0.5) / f64::from(len)
}

fn strip(face: &Face, d: i32) -> Canvas {
    let across = stops(face.across);
    let line = premul(face.rim, 255);
    shape::draw(STRIP_W, 2, d, |x, y| {
        if (y as i32) < d { Stops(&across).at(along(x as i32, d, STRIP_W)) } else { line }
    })
}

fn close(faces: [Option<&Face>; 3], ink: Color, (w, h): (i32, i32), d: i32) -> Canvas {
    let k = f64::from(h * d) / f64::from(CLOSE_H);
    let bodies = faces.map(|f| f.map(|f| box_face(f, (w, h), d)));
    let mark = premul(ink, 255);
    shape::draw(w, h * 3, d, |x, y| {
        let i = (y as i32 / (h * d)) as usize;
        let fy = y - f64::from(i as i32 * h * d);
        let under = match &bodies[i] {
            Some(px) => px[(fy as i32 * w * d + x as i32) as usize],
            None => CLEAR,
        };
        let dx = if i == 2 { 1.0 } else { 0.0 };
        shape::over(shape::scale(mark, cross(x, fy, dx, k)), under)
    })
}

fn box_face(f: &Face, (w, h): (i32, i32), d: i32) -> Vec<Px> {
    let rim = premul(f.rim, 255);
    let down = stops(f.down);
    let across = stops(f.across);
    let mid = Stops(&across).at(0.5);
    let inside = |t: f64, len: i32| t.clamp(1.5 / f64::from(len), 1.0 - 1.5 / f64::from(len));
    shape::ringed(w, h, CLOSE_R, 1, d, |x, y, ring| {
        if ring == 0 {
            return rim;
        }
        let ty = inside((y + 0.5) / f64::from(h), h);
        let tx = inside((x + 0.5) / f64::from(w), w);
        let base = Stops(&down).at(ty);
        let off = Stops(&across).at(tx);
        (255.0, std::array::from_fn(|i| (base.1[i] + off.1[i] - mid.1[i]).clamp(0.0, 255.0)))
    })
}

fn cross(x: f64, y: f64, dx: f64, k: f64) -> f64 {
    let (top, bottom) = (X_TOP * k, X_BOTTOM * k);
    let (l, r, w) = ((X_LEFT + dx) * k, (X_RIGHT + dx) * k, X_ACROSS * k);
    if x + 1.0 <= l || x >= r || y + 1.0 <= top || y >= bottom {
        return 0.0;
    }
    let hit = |px: f64, py: f64| {
        let run = py - top;
        let down = px - (l + run);
        let up = (r - run) - px;
        (0.0..w).contains(&down) || (0.0..w).contains(&up)
    };
    let mut n = 0;
    for j in 0..8 {
        let py = y + (f64::from(j) + 0.5) / 8.0;
        if !(top..bottom).contains(&py) {
            continue;
        }
        for i in 0..8 {
            if hit(x + (f64::from(i) + 0.5) / 8.0, py) {
                n += 1;
            }
        }
    }
    f64::from(n) / 64.0
}

pub(super) fn metrics() -> BarMetrics {
    BarMetrics {
        ring: 0,
        header: 22,
        line: 1,
        title_x: 6,
        title_dy: 1,
        close_w: CLOSE_W,
        close_h: CLOSE_H,
        close_right: 21,
        close_top: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::pins::fnv;

    fn part(v: Tone, d: i32, which: Part) -> PartImage {
        parts(v, d).into_iter().find(|(p, _)| *p == which).map(|(_, img)| img).unwrap()
    }

    #[test]
    fn explorer_bar_pins_at_scale_1_and_2() {
        let mut got = Vec::new();
        for v in Tone::ALL {
            for d in [1, 2] {
                for p in [Part::ExplorerBarHeader, Part::ExplorerBarClose] {
                    got.push((format!("{v:?} {d} {p:?}"), fnv(&part(v, d, p).atlas)));
                }
            }
        }
        crate::pins::check("blue/explorer_bar", &got);
    }

    #[test]
    fn a_grown_close_box_keeps_its_rim_and_grows_its_x() {
        for v in Tone::ALL {
            let hot = &v.scheme().explorer_bar_close_hot;
            let ink = hot.mark.unwrap().argb();
            let a = close_sized(v, 1, 30, 26).atlas;
            assert_eq!((a.width, a.height), (30, 78));
            let inked = |y: i32| (0..30).filter(|&x| a.get(x, y) == ink).collect::<Vec<_>>();
            assert!((0..7).all(|y| inked(y).is_empty()), "{v:?}: over the X");
            assert!((9..17).all(|y| !inked(y).is_empty()), "{v:?}: the X");
            assert!((19..26).all(|y| inked(y).is_empty()), "{v:?}: under the X");
            assert_eq!(a.get(15, 26), hot.rim.argb(), "{v:?}: the rim");
            assert_ne!(a.get(15, 27), hot.rim.argb(), "{v:?}: 1 px wide");
        }
    }
}
