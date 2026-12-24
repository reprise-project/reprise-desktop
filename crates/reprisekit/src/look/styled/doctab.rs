//! A document tab's parts in a styled look: over the frame's glass ([`Part::GlassTab`]) or off it
//! ([`Part::DocTab`]).

use crate::look::Paint;
use crate::look::styled::tab::label_rect;
use crate::pointer::Interaction;
use crate::raster::{Canvas, Rect};
use crate::shape::{self, Glyph};
use crate::style::{Part, State, Style};
use crate::theme::Color;

/// Alpha of the ink under a lit close box's or new-tab part's glyph.
const WASH_HOT: u8 = 0x26;
const WASH_HELD: u8 = 0x4C;
const WASH_RADIUS: f64 = 2.0;

/// `r` and `page` are device px; an open tab's frame runs down to `page`'s bottom, to meet what
/// lies under the strip. Returns the rect its label is centred in.
#[expect(clippy::too_many_arguments)]
pub fn draw_tab_frame(
    st: &Style,
    part: Part,
    c: &mut Canvas,
    p: &Paint,
    r: Rect,
    open: bool,
    hot: bool,
    page: Rect,
) -> Rect {
    let (state, frame) = match (open, hot) {
        (true, _) => (
            State::Checked,
            Rect::new(r.x, r.y, r.width, page.bottom() - r.y),
        ),
        (false, true) => (State::Hot, r),
        (false, false) => (State::Normal, r),
    };
    st.draw(c, frame, part, state, p.s);
    label_rect(st, part, r, open, p.s)
}

/// `b` is in device px.
pub fn draw_wash(c: &mut Canvas, b: Rect, ptr: Interaction, ink: Color, s: i32) {
    let alpha = match ptr {
        Interaction::Idle => return,
        Interaction::Hot => WASH_HOT,
        Interaction::Pressed => WASH_HELD,
    };
    let k = f64::from(s);
    let (w, h) = (b.width / s, b.height / s);
    let (dw, dh) = (f64::from(w) * k, f64::from(h) * k);
    let px = shape::premul(ink, alpha);
    let wash = shape::draw(w, h, s, |x, y| {
        shape::scale(px, shape::rounded(x, y, dw, dh, WASH_RADIUS * k))
    });
    c.blit_over(b.x, b.y, &wash);
}

/// `size` is in design px, `b` in device px.
pub fn draw_glyph(c: &mut Canvas, b: Rect, g: Glyph, size: i32, ink: Color, s: i32) {
    let img = shape::glyph(g, size, s, 2.0, shape::premul(ink, 0xFF));
    let n = size * s;
    c.blit_over(b.x + (b.width - n) / 2, b.y + (b.height - n) / 2, &img);
}
