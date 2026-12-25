//! Blue's taskbar band and notification area: vertical bands with a flat 1 design px line along the
//! top and foot, the shading between shaded per device row so a band at scale 2 is smooth.

use crate::blue::scheme::{Face, Scheme, stops};
use crate::raster::{Canvas, Insets};
use crate::shape::{Px, Stops, centre, draw};
use crate::style::{Layout, PartImage, State};

/// Atlas width in design px: one stretched column would do, a few leave the stretch room.
const BAND_WIDTH: i32 = 4;

/// The shade of device row `y` of an `h`-row band at `d`; `down` holds one stop per design row.
fn band(down: &Stops, h: i32, y: i32, d: i32) -> Px {
    let row = y / d;
    let at = if row == 0 || row == h - 1 {
        f64::from(row)
    } else {
        centre(y, d).clamp(1.0, f64::from(h - 2))
    };
    down.at((at + 0.5) / f64::from(h))
}

/// One frame, stretched to the screen's width; a top bar draws it turned over.
pub fn taskbar(s: &Scheme, d: i32) -> PartImage {
    let h = s.metrics.taskbar_height;
    let down = stops(s.taskbar.down);
    let down = Stops(&down);
    let c = draw(BAND_WIDTH, h, d, |_, y| band(&down, h, y as i32, d));
    PartImage::new(c, &[State::Normal], Layout::Vertical).at_scale(d)
}

/// One column of the tray's left edge: a line of its own colour, or a highlight following the band.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Edge {
    Line(Px),
    /// As light as the fill or lighter: the band's shading lifted by these levels down the middle rows.
    Lift([f64; 3]),
}

/// Outside in: `face.across` read at each of the `edge` columns, set against the fill column right
/// of them.
fn edges(face: &Face, edge: i32) -> Vec<Edge> {
    let across = stops(face.across);
    let across = Stops(&across);
    let w = f64::from(edge + 1);
    let at = |col: i32| across.at((f64::from(col) + 0.5) / w);
    let (_, fill) = at(edge);
    (0..edge)
        .map(|col| {
            let px @ (_, c) = at(col);
            let lift = [c[0] - fill[0], c[1] - fill[1], c[2] - fill[2]];
            if lift.iter().sum::<f64>() < 0.0 { Edge::Line(px) } else { Edge::Lift(lift) }
        })
        .collect()
}

/// One frame: its left edge (`Metrics::tray_edge` design px) stays put, and the column right of it
/// stretches to the tray's width. The highlights leave the top and foot lines whole.
pub fn tray_area(s: &Scheme, d: i32) -> PartImage {
    let h = s.metrics.taskbar_height;
    let edge = s.metrics.tray_edge;
    let face = &s.tray_area;
    let down = stops(face.down);
    let down = Stops(&down);
    let cols = edges(face, edge);
    let c: Canvas = draw(edge + 1, h, d, |x, y| {
        let (col, y) = (x as i32 / d, y as i32);
        let fill = band(&down, h, y, d);
        let row = y / d;
        match cols.get(col as usize) {
            Some(Edge::Line(px)) => *px,
            Some(Edge::Lift(k)) if row != 0 && row != h - 1 => {
                let (a, c) = fill;
                (a, [0, 1, 2].map(|i| (c[i] + k[i]).clamp(0.0, a)))
            }
            _ => fill,
        }
    });
    PartImage::new(c, &[State::Normal], Layout::Vertical)
        .sizing(Insets::new(edge, 0, 0, 0))
        .at_scale(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fnv(img: &PartImage) -> u64 {
        crate::pins::fnv(&img.atlas)
    }

    #[test]
    fn taskbar_pins_at_scale_1_and_2() {
        let got: Vec<_> = crate::blue::Tone::ALL
            .into_iter()
            .flat_map(|v| [1, 2].map(|d| (format!("{v:?} {d}"), fnv(&taskbar(v.scheme(), d)))))
            .collect();
        crate::pins::check("blue/taskbar", &got);
    }

    #[test]
    fn tray_area_pins_at_scale_1_and_2() {
        let got: Vec<_> = crate::blue::Tone::ALL
            .into_iter()
            .flat_map(|v| [1, 2].map(|d| (format!("{v:?} {d}"), fnv(&tray_area(v.scheme(), d)))))
            .collect();
        crate::pins::check("blue/tray_area", &got);
    }
}
