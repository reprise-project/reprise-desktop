//! A toolbar through the style's toolbar parts. A button draws nothing at rest or greyed; a split
//! button draws its main and drop parts as two frames.

use crate::look::Paint;
use crate::raster::{Canvas, Rect};
use crate::style::{Part, State, Style};
use crate::text::{Align, TextRenderer};

pub fn draw_button(
    st: &Style,
    c: &mut Canvas,
    p: &Paint,
    r: Rect,
    split: Option<i32>,
    state: State,
) -> bool {
    if !st.has_parts(&[Part::ToolbarButton, Part::ToolbarDrop]) {
        return false;
    }
    match split {
        Some(x) => {
            let main = Rect::new(r.x, r.y, x - r.x, r.height);
            let drop = Rect::new(x, r.y, r.right() - x, r.height);
            st.draw(c, main, Part::ToolbarButton, state, p.s);
            st.draw(c, drop, Part::ToolbarDrop, state, p.s);
        }
        None => st.draw(c, r, Part::ToolbarButton, state, p.s),
    }
    true
}

pub fn draw_separator(st: &Style, c: &mut Canvas, p: &Paint, r: Rect) -> bool {
    if st.part(Part::ToolbarSeparator).is_none() {
        return false;
    }
    st.draw(c, r, Part::ToolbarSeparator, State::Normal, p.s);
    true
}

#[expect(clippy::too_many_arguments)]
pub fn draw_label(
    st: &Style,
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    r: Rect,
    label: &str,
    state: State,
    px: u32,
) -> bool {
    if st.part(Part::ToolbarButton).is_none() {
        return false;
    }
    let own = st.text_color(Part::ToolbarButton, state);
    if state == State::Disabled {
        let s = p.s;
        let etch = Rect::new(r.x + s, r.y + s, r.width, r.height);
        text.draw(c, etch, label, false, p.cs.button_hilight, Align::Left, px);
        let ink = own.unwrap_or(p.cs.gray_text);
        text.draw(c, r, label, false, ink, Align::Left, px);
    } else {
        let ink = own.unwrap_or(p.cs.button_text);
        text.draw(c, r, label, false, ink, Align::Left, px);
    }
    true
}

#[cfg(test)]
mod tests {
    use crate::look::widgets::toolbar::state;
    use crate::style::State;

    #[test]
    fn state_orders_greyed_held_latched_hot() {
        assert_eq!(state(false, true, true, true), State::Disabled);
        assert_eq!(state(true, true, true, true), State::Pressed);
        assert_eq!(state(true, true, false, true), State::CheckedHot);
        assert_eq!(state(true, false, false, true), State::Checked);
        assert_eq!(state(true, true, false, false), State::Hot);
        assert_eq!(state(true, false, false, false), State::Normal);
    }
}
