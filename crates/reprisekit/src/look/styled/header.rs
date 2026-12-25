//! A list header through the style's [`Part::HeaderItem`], [`Part::HeaderFiller`] and
//! [`Part::HeaderSortArrow`]. Rects are device px, already scaled by `p.s`.

use crate::look::Paint;
use crate::pointer::Interaction;
use crate::raster::Canvas;
use crate::raster::Rect;
use crate::style::{Part, State, Style};

pub fn draw_strip(st: &Style, c: &mut Canvas, p: &Paint, r: Rect) -> bool {
    if st.part(Part::HeaderFiller).is_none() {
        return false;
    }
    st.draw(c, r, Part::HeaderFiller, State::Normal, p.s);
    true
}

/// How much further in a sorted column's title sits, for its arrow.
const SORTED_DX: i32 = 3;

/// A `sorted` column at rest wears the part's Checked frame where it has one. Returns
/// [`title_rect`].
pub fn draw_item(
    st: &Style,
    c: &mut Canvas,
    p: &Paint,
    r: Rect,
    ptr: Interaction,
    sorted: bool,
) -> Option<Rect> {
    let img = st.part(Part::HeaderItem)?;
    let state = item_state(img.states.contains(&State::Checked), ptr, sorted);
    st.draw(c, r, Part::HeaderItem, state, p.s);
    title_rect(st, p, r, ptr, sorted)
}

pub fn title_rect(st: &Style, p: &Paint, r: Rect, ptr: Interaction, sorted: bool) -> Option<Rect> {
    let img = st.part(Part::HeaderItem)?;
    let state = item_state(img.states.contains(&State::Checked), ptr, sorted);
    let t = st.content_rect(Part::HeaderItem, r, p.s);
    let push = if state == State::Pressed { p.s } else { 0 };
    let after = sorted && !p.look.controls_at_100().header_arrow_over;
    let dx = if after { SORTED_DX * p.s } else { 0 };
    Some(Rect::new(t.x + push + dx, t.y + push, t.width - dx, t.height))
}

fn item_state(has_checked: bool, ptr: Interaction, sorted: bool) -> State {
    match super::state(true, ptr) {
        State::Normal if sorted && has_checked => State::Checked,
        s => s,
    }
}

pub fn sort_arrow_width(st: &Style) -> Option<i32> {
    st.part(Part::HeaderSortArrow).map(|img| img.frame(State::Normal).width / img.scale)
}

/// `x` is the arrow's left edge. The part's frame is as tall as a header at 100% text and carries
/// the arrow on its rows, rising in Normal and falling in Checked. A taller header centres it, but
/// an arrow over the title keeps to the top.
pub fn draw_sort_arrow(
    st: &Style,
    c: &mut Canvas,
    p: &Paint,
    x: i32,
    header: Rect,
    asc: bool,
    ptr: Interaction,
) -> bool {
    let Some(img) = st.part(Part::HeaderSortArrow) else {
        return false;
    };
    let state = if asc { State::Normal } else { State::Checked };
    let f = img.frame(state);
    let (w, h) = (f.width / img.scale * p.s, f.height / img.scale * p.s);
    let dy = match p.look.controls_at_100().header_arrow_over {
        true => 0,
        false => ((header.height - h) / p.s).max(0) / 2 * p.s,
    };
    let r = Rect::new(x, header.y + dy, w, h);
    match super::button::held_ink(st, Part::HeaderItem, ptr) {
        Some(ink) => {
            let k = c.scale();
            let mut arrow = Canvas::with_scale(r.width as u32, r.height as u32, k);
            let at = Rect::new(0, 0, r.width, r.height);
            st.draw(&mut arrow, at, Part::HeaderSortArrow, state, p.s);
            c.blit_alpha(r.x * k, r.y * k, &arrow, ink);
        }
        None => st.draw(c, r, Part::HeaderSortArrow, state, p.s),
    }
    true
}

#[cfg(test)]
mod tests {
    use crate::blue::Variant;
    use crate::interface::Interface;
    use crate::interfaces::{blue_theme, theme_for};
    use crate::look::Paint;
    use crate::look::styled::fixture::blue_paints;
    use crate::look::widgets::header::{draw_item, item_title_rect};
    use crate::pointer::Interaction;
    use crate::raster::{Canvas, EdgeStyle, Rect};
    use crate::style::{Part, State, Style};

    /// Every Blue header frame's height.
    const H: i32 = 20;

    #[test]
    fn a_classic_column_is_a_raised_button_at_rest_and_under_the_pointer() {
        let theme = theme_for(Interface::Classic);
        let p = theme.paint();
        let r = Rect::new(0, 0, 60, 17);
        let mut want = Canvas::new(60, 17);
        want.fill_rect(r, p.cs.button_face);
        want.edge_t(r, EdgeStyle::ButtonRaised, p.cs, 1);
        for ptr in [Interaction::Idle, Interaction::Hot] {
            let mut c = Canvas::new(60, 17);
            assert_eq!(draw_item(&mut c, &p, r, ptr, true), r, "the title's box");
            assert!(c == want, "{ptr:?} draws the raised button");
        }
    }

    #[test]
    fn a_blue_column_draws_the_frame_of_its_state() {
        for w in [20, 180] {
            let r = Rect::new(0, 0, w, H);
            for (ptr, state) in [
                (Interaction::Idle, State::Normal),
                (Interaction::Hot, State::Hot),
                (Interaction::Pressed, State::Pressed),
            ] {
                let draw = |c: &mut Canvas, p: &Paint| {
                    draw_item(c, p, r, ptr, false);
                };
                let want = |c: &mut Canvas, st: &Style| st.draw(c, r, Part::HeaderItem, state, 1);
                assert!(blue_paints(w as u32, H as u32, draw, want), "{w} px, {ptr:?}");
            }
        }
    }

    #[test]
    fn a_blue_columns_title_has_its_schemes_box_and_moves_a_pixel_when_held() {
        let r = Rect::new(0, 0, 120, H);
        let theme = blue_theme(Variant::Blue);
        let title = |ptr, sorted| item_title_rect(&theme.paint(), r, ptr, sorted);
        let rest = title(Interaction::Idle, false);
        assert_eq!(rest, Rect::new(3, 2, 117, 17));
        assert_eq!(title(Interaction::Pressed, false), Rect::new(4, 3, 117, 17), "held");
        assert_eq!(title(Interaction::Idle, true).x, rest.x + 3, "beside the sort arrow");
        for v in Variant::ALL {
            let theme = blue_theme(v);
            let rest = item_title_rect(&theme.paint(), r, Interaction::Idle, false);
            let want = match v {
                Variant::Blue | Variant::Olive | Variant::Silver | Variant::Steel => (3, 117, 17),
                Variant::Ember => (3, 117, 15),
                _ => (0, 120, 17),
            };
            assert_eq!(rest, Rect::new(want.0, 2, want.1, want.2), "{v:?}");
        }
    }
}
