use crate::classic;
use crate::look::Paint;
use crate::look::styled::rebar as styled;
use crate::raster::{Canvas, Rect};
use crate::style::Part;

/// `lines` are the tops of the band lines, top first.
pub fn draw(c: &mut Canvas, p: &Paint, r: Rect, lines: &[i32]) {
    if let Some(st) = p.look.style()
        && styled::draw(st, c, p, r, lines)
    {
        return;
    }
    classic::rebar::draw(c, p, r, lines)
}

/// The line that closes the rebar off; a style's rebar ends in its own bottom edge instead.
pub fn draw_closing_line(c: &mut Canvas, p: &Paint, x0: i32, x1: i32, y: i32) {
    if p.look
        .style()
        .is_some_and(|st| st.part(Part::Rebar).is_some())
    {
        return;
    }
    classic::rebar::draw_closing_line(c, p, x0, x1, y)
}
