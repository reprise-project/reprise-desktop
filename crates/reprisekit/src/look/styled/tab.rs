//! The tab strip through [`Part::TabItem`]. The open tab is 2 px taller and wider each side than a
//! closed one and draws one row further down.

use crate::classic::widgets::{RingInk, draw_focus_ring_screen, ring_origin};
use crate::look::Paint;
use crate::look::styled::disabled_ink;
use crate::raster::{Canvas, Rect};
use crate::style::{Part, State, Style};
use crate::text::{Align, TextRenderer};

const GROWN: i32 = 2;

#[expect(clippy::too_many_arguments)]
pub fn draw_tab(
    st: &Style,
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    r: Rect,
    label: &str,
    open: bool,
    hot: bool,
    enabled: bool,
    page: Rect,
    px: u32,
) -> bool {
    if st.part(Part::TabItem).is_none() {
        return false;
    }
    let s = p.s;
    let (state, frame) = if open {
        let h = if page.y == r.bottom() { r.height + s } else { r.height };
        (State::Checked, Rect::new(r.x, r.y, r.width, h))
    } else if hot && enabled {
        (State::Hot, r)
    } else {
        (State::Normal, r)
    };
    let greyed = st.part(Part::TabItem).is_some_and(|t| t.states.contains(&State::Disabled));
    let state = if !enabled && greyed { State::Disabled } else { state };
    st.draw(c, frame, Part::TabItem, state, p.s);
    let content = label_rect(st, Part::TabItem, r, open, s);
    let (text, ink) = match enabled {
        true => (text, p.cs.button_text),
        false => (text.inked(), disabled_ink(st, Part::TabItem, p)),
    };
    text.draw(c, content, label, false, ink, Align::Center, px);
    true
}

/// An open tab's label sits where the closed one's does, 2 px higher.
pub fn label_rect(st: &Style, part: Part, r: Rect, open: bool, s: i32) -> Rect {
    let g = GROWN * s;
    let closed = if open { Rect::new(r.x + g, r.y, r.width - 2 * g, r.height - g) } else { r };
    st.content_rect(part, closed, s)
}

/// The ring XORs the pixels under it with `button_face`, as the push button's; under High Contrast
/// it is solid in the label's ink.
pub fn draw_tab_focus(st: &Style, c: &mut Canvas, p: &Paint, ring: Rect) -> bool {
    if st.part(Part::TabItem).is_none() {
        return false;
    }
    let ink = match st.high_contrast {
        true => RingInk::Solid(p.cs.button_text),
        false => RingInk::Xor(p.cs.button_face),
    };
    draw_focus_ring_screen(c, ring, p.s, ink, ring_origin(ring, p.s));
    true
}

#[cfg(test)]
mod tests {
    use crate::classic;
    use crate::interface::Interface;
    use crate::interfaces::theme_for;
    use crate::look::widgets::{draw_page, draw_tab};
    use crate::raster::{Canvas, Rect};
    use crate::style::{Part, State};
    use crate::text::TextRenderer;
    use crate::theme::{Color, Theme};

    const FACE: Color = Color::rgb(0xEC, 0xE9, 0xD8);

    fn blue(w: i32, h: i32, draw: impl Fn(&mut Canvas, &Theme)) -> Canvas {
        let theme = theme_for(Interface::Blue);
        let mut c = Canvas::new(w as u32, h as u32);
        c.fill_rect(Rect::new(0, 0, w, h), FACE);
        draw(&mut c, &theme);
        c
    }

    #[test]
    fn a_classic_look_paints_the_classic_painter() {
        let theme = theme_for(Interface::Classic);
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        let r = Rect::new(2, 2, 60, 20);
        let page = Rect::new(2, 22, 200, 100);
        let (mut a, mut b) = (Canvas::new(210, 130), Canvas::new(210, 130));
        draw_tab(&mut a, &text, &theme.paint(), r, "Tab", true, false, true, page, px);
        classic::widgets::draw_tab(&mut b, &text, &theme.paint(), r, "Tab", true, true, page, px);
        draw_page(&mut a, &theme.paint(), page);
        classic::widgets::draw_page(&mut b, &theme.paint(), page);
        assert!(a == b, "a Classic look paints the Classic painter");
    }

    #[test]
    fn a_blue_closed_tab_draws_its_hot_frame_under_the_pointer_unless_greyed() {
        let r = Rect::new(2, 2, 52, 18);
        let page = Rect::new(0, r.bottom(), 60, 10);
        for (hot, enabled, state) in
            [(false, true, State::Normal), (true, true, State::Hot), (true, false, State::Normal)]
        {
            let (w, h) = (r.right() + 2, r.bottom() + 2);
            let tab = blue(w, h, |c, theme| {
                let text = TextRenderer::load(&theme.fonts);
                let px = theme.fonts.size_px;
                draw_tab(c, &text, &theme.paint(), r, "", false, hot, enabled, page, px);
            });
            let want = blue(w, h, |c, _| crate::blue::style().draw(c, r, Part::TabItem, state, 1));
            assert!(tab == want, "hot {hot}, enabled {enabled}: {state:?}");
        }
    }

    #[test]
    fn a_blue_tab_and_page_at_paint_scale_2_keep_their_layout() {
        let theme = theme_for(Interface::Blue);
        let text = TextRenderer::load(&theme.fonts);
        let draw = |s: i32| {
            let mut t = theme.clone();
            t.scale = s;
            let p = t.paint();
            let mut c = Canvas::new((62 * s) as u32, (63 * s) as u32);
            c.fill_rect(Rect::new(0, 0, 62 * s, 63 * s), FACE);
            let page = Rect::new(1, 22, 60, 40).scaled(s);
            draw_page(&mut c, &p, page);
            let tab = Rect::new(3, 2, 40, 21).scaled(s);
            draw_tab(&mut c, &text, &p, tab, "", true, false, true, page, 11 * s as u32);
            c
        };
        let (one, two) = (draw(1), draw(2));
        for (x, y) in [(1, 22), (1, 40), (58, 40), (20, 10), (3, 10), (42, 10)] {
            for (ox, oy) in [(0, 0), (1, 1)] {
                assert_eq!(
                    two.get(2 * x + ox, 2 * y + oy),
                    one.get(x, y),
                    "({x}, {y}) lands doubled"
                );
            }
        }
    }
}
