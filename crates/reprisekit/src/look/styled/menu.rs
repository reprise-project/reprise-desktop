//! Popup menus and menu bars through the style's menu parts. Each drawer returns `false` when the style lacks its part, so the caller keeps Classic's (or the flat) look. Rects are device px, already scaled by `s`.

use crate::raster::{Canvas, Rect};
use crate::style::{MenuLook, Part, State, Style};
use crate::theme::Color;

/// The menu's face, frame and ring over `r`: the style's [`Part::MenuFrame`] when it has one,
/// else `m`'s colours, `face` standing in for a look without its own.
pub fn draw_frame(st: &Style, m: &MenuLook, c: &mut Canvas, r: Rect, face: Color, s: i32) {
    if st.part(Part::MenuFrame).is_some() {
        st.draw(c, r, Part::MenuFrame, State::Normal, s);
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

pub fn draw_lit_row(st: &Style, c: &mut Canvas, r: Rect, greyed: bool, s: i32) -> bool {
    if st.part(Part::MenuItem).is_none() {
        return false;
    }
    let state = if greyed { State::Disabled } else { State::Hot };
    st.draw(c, r, Part::MenuItem, state, s);
    true
}

/// A checked row's box and mark over `r`; a `greyed` row draws both in their Disabled frames.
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
    let (mark, at) = if radio {
        (Part::MenuRadioMark, m.radio_at)
    } else {
        (Part::MenuCheckMark, m.check_at)
    };
    let Some(img) = st.part(mark) else {
        return false;
    };
    if !draw_check_box(st, c, r, lit, greyed, s) {
        return false;
    }
    // The mark's size in design px: its atlas holds it at its own scale.
    let f = img.frame(State::Normal);
    let (w, h) = (f.width / img.scale, f.height / img.scale);
    let to = Rect::new(r.x + at.0 * s, r.y + at.1 * s, w * s, h * s);
    let state = if greyed {
        State::Disabled
    } else {
        State::Normal
    };
    st.draw(c, to, mark, state, s);
    true
}

/// The style's [`Part::MenuCheck`] box over `r` without its mark, under a checked row's icon;
/// `false` when the style has none.
pub fn draw_check_box(
    st: &Style,
    c: &mut Canvas,
    r: Rect,
    lit: bool,
    greyed: bool,
    s: i32,
) -> bool {
    if st.part(Part::MenuCheck).is_none() {
        return false;
    }
    st.draw(c, r, Part::MenuCheck, row_state(lit, greyed), s);
    true
}

/// A greyed row's check stays greyed while lit.
fn row_state(lit: bool, greyed: bool) -> State {
    match (greyed, lit) {
        (true, _) => State::Disabled,
        (false, true) => State::Hot,
        (false, false) => State::Normal,
    }
}

pub fn draw_bar(st: &Style, c: &mut Canvas, r: Rect, s: i32) -> bool {
    if st.part(Part::MenuBar).is_none() {
        return false;
    }
    st.draw(c, r, Part::MenuBar, State::Normal, s);
    true
}

pub fn draw_title(st: &Style, c: &mut Canvas, r: Rect, state: State, s: i32) -> bool {
    if st.part(Part::MenuBarItem).is_none() {
        return false;
    }
    st.draw(c, r, Part::MenuBarItem, state, s);
    true
}

/// Shadow cast by a menu filling `r`, past its right and bottom edges; nothing for a look without one.
pub fn draw_shadow(m: &MenuLook, c: &mut Canvas, r: Rect, s: i32) {
    if let Some(sh) = m.shadow {
        super::combodrop::draw_drop_shadow(c, sh, r, s);
    }
}
