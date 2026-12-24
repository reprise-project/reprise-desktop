use crate::raster::{Canvas, Insets, Rect};
use crate::style::{Part, State, Style};
use crate::theme::Color;

/// Design px: how far the text sits inside the box, and how far the box's shadow reaches past it.
pub fn insets(st: &Style) -> Option<(Insets, Insets)> {
    st.part(Part::Tooltip).map(|p| (p.content, p.outset))
}

/// `r` is device px at scale `s`. Returns the text's ink, the part's own or `fallback`.
pub fn draw_box(st: &Style, c: &mut Canvas, r: Rect, s: i32, fallback: Color) -> Option<Color> {
    st.part(Part::Tooltip)?;
    st.draw(c, r, Part::Tooltip, State::Normal, s);
    Some(
        st.text_color(Part::Tooltip, State::Normal)
            .unwrap_or(fallback),
    )
}
