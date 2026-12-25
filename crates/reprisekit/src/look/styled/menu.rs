//! Popup menus and menu bars through the style's menu parts. Rects are device px, already scaled by
//! `s`.

use crate::raster::{Canvas, Rect};
use crate::style::{MenuLook, Part, State, Style};
use crate::theme::Color;

/// `face` stands in for a look without a [`Part::MenuFrame`] or a face of its own.
pub fn draw_frame(st: &Style, m: &MenuLook, c: &mut Canvas, r: Rect, face: Color, s: i32) {
    if st.try_draw(c, r, Part::MenuFrame, State::Normal, s) {
        return;
    }
    c.fill_rect(r, m.face.unwrap_or(face));
    c.ring_t(r, m.frame, m.frame, s);
    if let Some(ring) = m.ring {
        for i in 1..3 {
            c.ring_t(r.inset(i * s), ring, ring, s);
        }
    }
}

#[expect(clippy::too_many_arguments)]
pub fn draw_check(
    st: &Style,
    m: &MenuLook,
    c: &mut Canvas,
    r: Rect,
    radio: bool,
    lit: bool,
    greyed: bool,
    s: i32,
) -> bool {
    let (mark, at) =
        if radio { (Part::MenuRadioMark, m.radio_at) } else { (Part::MenuCheckMark, m.check_at) };
    let Some(img) = st.part(mark) else {
        return false;
    };
    if !draw_check_box(st, c, r, lit, greyed, s) {
        return false;
    }
    let (w, h) = img.design_size(State::Normal);
    let to = Rect::new(r.x + at.0 * s, r.y + at.1 * s, w * s, h * s);
    let state = if greyed { State::Disabled } else { State::Normal };
    st.draw(c, to, mark, state, s);
    true
}

/// The box alone, under a checked row's icon; `false` when the style has none.
pub fn draw_check_box(
    st: &Style,
    c: &mut Canvas,
    r: Rect,
    lit: bool,
    greyed: bool,
    s: i32,
) -> bool {
    st.try_draw(c, r, Part::MenuCheck, row_state(lit, greyed), s)
}

fn row_state(lit: bool, greyed: bool) -> State {
    match (greyed, lit) {
        (true, _) => State::Disabled,
        (false, true) => State::Hot,
        (false, false) => State::Normal,
    }
}

/// `r` is the menu; the shadow falls past its right and bottom edges.
pub fn draw_shadow(m: &MenuLook, c: &mut Canvas, r: Rect, s: i32) {
    if let Some(sh) = m.shadow {
        super::combodrop::draw_drop_shadow(c, sh, r, s);
    }
}
