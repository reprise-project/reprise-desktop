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
    use crate::blue::Variant;
    use crate::interfaces;
    use crate::look::widgets::toolbar::{draw_button, state};
    use crate::raster::{Canvas, Rect};
    use crate::style::State;
    use crate::theme::Color;

    fn button(v: Variant, h: i32, state: State, split: Option<i32>) -> Canvas {
        let theme = interfaces::blue_theme(v);
        let mut c = Canvas::new(72, h as u32);
        c.fill_rect(c.bounds(), Color::rgb(1, 2, 3));
        draw_button(&mut c, &theme.paint(), Rect::new(0, 0, 72, h), split, state);
        c
    }

    fn rim(v: Variant, state: State) -> u32 {
        let f = &v.scheme().toolbar_button;
        let face = match state {
            State::Hot => &f.hot,
            State::Pressed => &f.pressed,
            State::Checked => &f.checked,
            _ => &f.checked_hot,
        };
        face.rim.argb()
    }

    fn clear(p: u32) -> bool {
        [16, 8, 0].iter().all(|&s| (p >> s) & 0xFF < 0x10)
    }

    #[test]
    fn a_split_button_draws_two_frames() {
        let c = button(Variant::Blue, 30, State::Hot, Some(60));
        let outline = rim(Variant::Blue, State::Hot);
        assert_eq!(c.get(59, 15), outline, "the main part's right outline");
        assert_eq!(c.get(60, 15), outline, "the drop part's left outline");
        assert!(clear(c.get(59, 0)), "the main part's corner");
    }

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
