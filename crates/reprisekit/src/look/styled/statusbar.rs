use crate::look::Paint;
use crate::raster::{Canvas, Rect};
use crate::style::{Part, State, Style};

pub fn draw_bar(st: &Style, c: &mut Canvas, p: &Paint, r: Rect) -> bool {
    if st.part(Part::StatusBar).is_none() {
        return false;
    }
    st.draw(c, r, Part::StatusBar, State::Normal, p.s);
    true
}

pub fn has_pane(st: &Style) -> bool {
    st.part(Part::StatusPane).is_some()
}

/// Returns the content rect: the text box starts at its top, the icon centres in it.
pub fn draw_pane(st: &Style, c: &mut Canvas, p: &Paint, r: Rect) -> Option<Rect> {
    if !has_pane(st) {
        return None;
    }
    st.draw(c, r, Part::StatusPane, State::Normal, p.s);
    Some(st.content_rect(Part::StatusPane, r, p.s))
}
