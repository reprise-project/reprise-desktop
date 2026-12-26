//! The marquee through the style's [`crate::style::SelectionBox`].

use crate::raster::{Canvas, Rect};
use crate::style::Style;

/// The box over `r` (device px), its fill laid over what `c` holds. False when the style has none,
/// so the caller keeps the dotted marquee.
pub fn draw_marquee(st: &Style, c: &mut Canvas, r: Rect, s: i32) -> bool {
    let Some(b) = st.selection_box else {
        return false;
    };
    for (q, color, alpha) in b.rects(r, s) {
        match alpha {
            255 => c.fill_rect(q, color),
            _ => c.blend_rect(q, color, alpha),
        }
    }
    true
}
