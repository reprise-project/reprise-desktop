//! Classic's rebar painter, reached through [`crate::look::widgets::rebar`].

use crate::paint::Paint;
use crate::raster::{Canvas, Rect};

/// `lines` are the bands' tops; all in device px.
pub fn draw(c: &mut Canvas, p: &Paint, r: Rect, lines: &[i32]) {
    let Paint { cs, s, .. } = *p;
    c.fill_rect(r, cs.button_face);
    for &y in lines {
        c.etched_hline_t(r.x, r.right(), y, cs, s);
    }
}

/// Closes the rebar off; all in device px.
pub fn draw_closing_line(c: &mut Canvas, p: &Paint, x0: i32, x1: i32, y: i32) {
    c.etched_hline_t(x0, x1, y, p.cs, p.s);
}
