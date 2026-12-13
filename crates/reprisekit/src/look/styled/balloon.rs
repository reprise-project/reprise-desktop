//! A balloon drawn as a look's [`BalloonLook`] says: the bubble with its
//! stepped corners, shaded fill, tail and shadow, and the close cross
//! with its box under the pointer ([`Part::BalloonClose`]). The shadow is
//! cast by the outline at the output scale; the bubble keeps its steps.
//!
//! Rects are device px, already scaled by `s`; the look's steps are drawn
//! `s` px square.

use std::cell::RefCell;
use std::rc::Rc;

use crate::raster::{Canvas, Rect};
use crate::shape;
use crate::style::{BalloonLook, BalloonShadow, Part, State, Style};
use crate::theme::Color;

/// Where a bubble's tail goes: its straight side's column (device px),
/// whether the tail widens to the right of it (else to the left), and
/// whether it hangs under the bubble (else rises over it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tail {
    pub x: i32,
    pub right: bool,
    pub down: bool,
}

fn fill_at(b: &BalloonLook, y: i32, h: i32, s: i32) -> Color {
    let span = (h - 2 * s - 1).max(1);
    let k = ((y - s).clamp(0, span) * 255 + span / 2) / span;
    b.fill.0.toward(b.fill.1, k as u8)
}

/// How far the frame's outer edge stands in on logical row `y` of a
/// bubble `h` rows tall, and where the frame ends on that row (the row
/// nearer the edge's start, or the same for a straight row).
fn row_edge(b: &BalloonLook, y: i32, h: i32) -> (i32, i32) {
    let n = b.corner.len() as i32;
    let at = |y: i32| -> i32 {
        let from_edge = y.min(h - 1 - y);
        if from_edge < n {
            b.corner[from_edge as usize]
        } else {
            0
        }
    };
    let o = at(y);
    let from_edge = y.min(h - 1 - y);
    if from_edge == 0 {
        return (o, i32::MAX);
    }
    let outer = if y < h - 1 - y { at(y - 1) } else { at(y + 1) };
    (o, outer.max(o))
}

/// Draw `b`'s bubble filling `r` with its tail at `tail` and its shadow
/// past `r`'s right and bottom edges.
pub fn draw_bubble(b: &BalloonLook, c: &mut Canvas, r: Rect, tail: Tail, s: i32) {
    if let Some(sh) = &b.shadow {
        draw_shadow(b, sh, c, r, tail, s);
    }
    let (w, h) = (r.width / s, r.height / s);
    let cell = |c: &mut Canvas, x: i32, y: i32, color: Color| {
        c.fill_rect(Rect::new(r.x + x * s, r.y + y * s, s, s), color);
    };
    for y in 0..h {
        let (o, end) = row_edge(b, y, h);
        let end = end.min(w / 2);
        // The frame from the outer edge to `end` on either side, the
        // fill between, one device row at a time.
        let row = Rect::new(r.x + o * s, r.y + y * s, (w - 2 * o) * s, s);
        for dy in 0..s {
            let fill = fill_at(b, y * s + dy, r.height, s);
            c.fill_rect(Rect::new(row.x, row.y + dy, row.width, 1), fill);
        }
        for x in o..=end {
            cell(c, x, y, b.frame);
            cell(c, w - 1 - x, y, b.frame);
        }
    }

    // The tail: the frame row opens over its width less its two sides;
    // row k past the frame keeps its straight side, the fill, and the 2 px
    // slope closing in by one each row.
    let (_, tail_w, tail_h) = b.tail;
    let tx = (tail.x - r.x) / s;
    let dir = if tail.right { 1 } else { -1 };
    let (edge_y, step) = if tail.down { (h - 1, 1) } else { (0, -1) };
    let ink = fill_at(b, if tail.down { r.height - s - 1 } else { s }, r.height, s);
    for i in 1..tail_w - 1 {
        cell(c, tx + dir * i, edge_y, ink);
    }
    for k in 0..tail_h {
        let y = edge_y + step * (k + 1);
        let slope = tail_w - 2 - k;
        for i in 1..slope.max(1) {
            cell(c, tx + dir * i, y, ink);
        }
        cell(c, tx, y, b.frame);
        for i in [slope, slope + 1] {
            if i >= 0 {
                cell(c, tx + dir * i, y, b.frame);
            }
        }
    }
}

/// `sh` cast by the bubble filling `r` and its tail: their coverage at device px, moved, blurred
/// and laid in black from the outline's top-left to [`BalloonShadow::REACH`] past its right and
/// bottom. The corners round over as many px as the look's corner has steps.
fn draw_shadow(b: &BalloonLook, sh: &BalloonShadow, c: &mut Canvas, r: Rect, tail: Tail, s: i32) {
    let unit = s * c.scale();
    let d = f64::from(unit);
    let dev = r.scaled(c.scale());
    let (_, tail_w, tail_h) = b.tail;
    let (tail_dev, reach) = (tail_h * unit, BalloonShadow::REACH * unit);
    let top = if tail.down { dev.y } else { dev.y - tail_dev };
    let bottom = dev.bottom() + if tail.down { tail_dev } else { 0 } + reach;
    let (w, h) = (
        (dev.width + reach).max(0) as usize,
        (bottom - top).max(0) as usize,
    );
    // The outline from the bubble's top-left, device px: the tail's straight side on its column,
    // its far end `tail_w` along the bubble's edge, its one-px tip `tail_h` out.
    let (bw, bh) = (f64::from(dev.width), f64::from(dev.height));
    let side = f64::from(tail.x * c.scale() - dev.x);
    let (near, far) = match tail.right {
        true => (side, side + f64::from(tail_w) * d),
        false => (side + d, side + d - f64::from(tail_w) * d),
    };
    let (edge, point) = match tail.down {
        true => (bh, bh + f64::from(tail_dev)),
        false => (0.0, -f64::from(tail_dev)),
    };
    let key = ShadowKey {
        size: (dev.width, dev.height),
        side: tail.x * c.scale() - dev.x,
        right: tail.right,
        down: tail.down,
        unit,
        corner: b.corner.len(),
        tail: (tail_w, tail_h),
        shadow: *sh,
    };
    let mask = kept_mask(key, || {
        let tip = if tail.right { near + d } else { near - d };
        let wedge = [(near, edge), (far, edge), (tip, point), (near, point)];
        let radius = b.corner.len() as f64 * d;
        let (off, rise) = (sh.offset * d, f64::from(dev.y - top));
        let cover: Vec<f64> = (0..w * h)
            .map(|i| {
                let x = (i % w) as f64 - off;
                let y = (i / w) as f64 - rise - off;
                let body = shape::rounded(x, y, bw, bh, radius);
                (body + shape::polygon(x, y, &wedge)).min(1.0)
            })
            .collect();
        shape::blur(&cover, w, h, sh.blur * d)
            .iter()
            .map(|v| (v * sh.opacity * 255.0).round().clamp(0.0, 255.0) as u8)
            .collect()
    });
    let clip = c.bounds();
    c.blit_mask(dev.x, top, w, h, &mask, Color::rgb(0, 0, 0), true, clip);
}

/// What a balloon's shadow mask depends on: the bubble's device size, the tail's column from the
/// bubble's left and its direction, the device px per design px, and the look's corner, tail and
/// shadow.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ShadowKey {
    size: (i32, i32),
    side: i32,
    right: bool,
    down: bool,
    unit: i32,
    corner: usize,
    tail: (i32, i32),
    shadow: BalloonShadow,
}

const KEPT_SHADOWS: usize = 4;

thread_local! {
    static SHADOWS: RefCell<Vec<(ShadowKey, Rc<[u8]>)>> = const { RefCell::new(Vec::new()) };
}

/// The mask `make` draws for `key`, kept for the last few keys since a balloon tip over a text
/// field redraws with each key and caret blink.
fn kept_mask(key: ShadowKey, make: impl FnOnce() -> Vec<u8>) -> Rc<[u8]> {
    SHADOWS.with_borrow_mut(|kept| {
        if let Some((_, m)) = kept.iter().find(|(k, _)| *k == key) {
            return Rc::clone(m);
        }
        if kept.len() == KEPT_SHADOWS {
            kept.remove(0);
        }
        let m: Rc<[u8]> = make().into();
        kept.push((key, Rc::clone(&m)));
        m
    })
}

/// The close box `r` and its cross, each cross pixel `u` device px (the scale times the text's
/// growth for small controls).
pub fn draw_close(st: &Style, b: &BalloonLook, c: &mut Canvas, r: Rect, hot: bool, s: i32, u: i32) {
    if hot && st.part(Part::BalloonClose).is_some() {
        st.draw(c, r, Part::BalloonClose, State::Hot, s);
    }
    let ink = if hot { b.cross_ink.1 } else { b.cross_ink.0 };
    let (cx, cy) = (r.x + b.cross_at.0 * u, r.y + b.cross_at.1 * u);
    for (y, bits) in b.cross.iter().enumerate() {
        for x in 0..16 {
            if bits >> x & 1 == 1 {
                c.fill_rect(Rect::new(cx + x * u, cy + y as i32 * u, u, u), ink);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shadow_is_drawn_once_per_size_scale_and_stem() {
        let key = |w, right| ShadowKey {
            size: (w, 80),
            side: 40,
            right,
            down: true,
            unit: 1,
            corner: 3,
            tail: (18, 12),
            shadow: BalloonShadow {
                opacity: 0.3,
                blur: 1.2,
                offset: 2.0,
            },
        };
        let first = kept_mask(key(200, true), || vec![1, 2, 3]);
        let again = kept_mask(key(200, true), || unreachable!("drawn again"));
        assert!(Rc::ptr_eq(&first, &again));
        let other = kept_mask(key(200, false), || vec![4]);
        assert_eq!(&other[..], [4], "another stem draws its own");
        assert_eq!(
            &kept_mask(key(201, true), || vec![5])[..],
            [5],
            "another size too"
        );
    }
}
