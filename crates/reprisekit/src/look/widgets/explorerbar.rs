use crate::art::glyph::{Glyph, draw_glyph_strokes, mark_px};
use crate::look::Paint;
use crate::look::styled::state;
use crate::pointer::Interaction;
use crate::raster::{Canvas, EdgeStyle, Rect};
use crate::style::{Part, State};

pub fn draw_strip(c: &mut Canvas, p: &Paint, bar: Rect, header: Rect) {
    if p.part(c, header, Part::ExplorerBarHeader, State::Normal) {
        return;
    }
    let Paint { cs, s, .. } = *p;
    c.fill_rect(header, cs.button_face);
    c.etched_frame_t(bar, cs, s);
    let (x, y, w) = (bar.x, header.bottom(), bar.width);
    c.fill_rect(Rect::new(x + 2 * s, y, w - 3 * s, s), cs.button_shadow);
    c.fill_rect(Rect::new(x + s, y + s, w - 3 * s, s), cs.button_hilight);
}

/// Classic's box is 16x14 px at 100% text, its mark centred and grown by [`mark_px`]; a style's
/// part fills `r`.
pub fn draw_close(c: &mut Canvas, p: &Paint, r: Rect, ptr: Interaction) {
    if p.part(c, r, Part::ExplorerBarClose, state(true, ptr)) {
        return;
    }
    let Paint { cs, s, .. } = *p;
    if ptr != Interaction::Idle {
        c.edge_t(r, EdgeStyle::ThinRaised, cs, s);
    }
    let q = mark_px(r.height, 14, s);
    let (x, y) = (r.x + (r.width - 16 * q) / 2, r.y + (r.height - 14 * q) / 2);
    draw_glyph_strokes(c, x, y, q, Glyph::Close, cs.button_text, cs.button_face);
}

#[cfg(test)]
mod tests {
    use super::{draw_close, draw_strip};
    use crate::blue::Variant;
    use crate::interfaces::blue_theme;
    use crate::look::styled::fixture::blue_paints;
    use crate::pointer::Interaction;
    use crate::raster::{Canvas, Rect};
    use crate::style::{Part, State};
    use crate::theme::Color;

    #[test]
    fn a_blue_strip_ends_in_its_line_above_the_body() {
        let theme = blue_theme(Variant::Blue);
        let body = Color::rgb(1, 2, 3);
        let mut c = Canvas::new(300, 30);
        c.fill_rect(c.bounds(), body);
        let bar = Rect::new(0, 0, 300, 30);
        draw_strip(&mut c, &theme.paint(), bar, Rect::new(0, 0, 300, 22));
        assert_eq!(c.get(100, 22), Variant::Blue.scheme().explorer_bar_header.rim.argb());
        assert_eq!(c.get(100, 23), body.argb(), "the body is the host's");
    }

    #[test]
    fn a_blue_close_box_draws_the_frame_of_the_pointer() {
        let r = Rect::new(0, 0, 20, 17);
        for (ptr, state) in [
            (Interaction::Idle, State::Normal),
            (Interaction::Hot, State::Hot),
            (Interaction::Pressed, State::Pressed),
        ] {
            assert!(
                blue_paints(
                    20,
                    17,
                    |c, p| draw_close(c, p, r, ptr),
                    |c, st| st.draw(c, r, Part::ExplorerBarClose, state, 1),
                ),
                "{ptr:?} draws {state:?}"
            );
        }
    }
}
