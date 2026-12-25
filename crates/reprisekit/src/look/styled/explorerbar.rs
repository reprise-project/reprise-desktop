//! An explorer bar through the style's [`Part::ExplorerBarHeader`], whose outset reaches over the
//! line under the strip, and [`Part::ExplorerBarClose`], whose frames carry the X.

use crate::look::styled::state;
use crate::pointer::Interaction;
use crate::raster::{Canvas, Rect};
use crate::style::{Part, State, Style};

pub fn draw_strip(st: &Style, c: &mut Canvas, header: Rect, s: i32) -> bool {
    if st.part(Part::ExplorerBarHeader).is_none() {
        return false;
    }
    st.draw(c, header, Part::ExplorerBarHeader, State::Normal, s);
    true
}

pub fn draw_close(st: &Style, c: &mut Canvas, r: Rect, ptr: Interaction, s: i32) -> bool {
    if st.part(Part::ExplorerBarClose).is_none() {
        return false;
    }
    st.draw(c, r, Part::ExplorerBarClose, state(true, ptr), s);
    true
}

#[cfg(test)]
mod tests {
    use crate::blue::Variant;
    use crate::controls::explorerbar::{ExplorerBar, layout};
    use crate::interfaces::blue_theme;
    use crate::look::styled::fixture::blue_paints;
    use crate::look::widgets::Interaction;
    use crate::look::widgets::explorerbar::{draw_close, draw_strip};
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

    #[test]
    fn a_blue_bar_lays_out_without_a_ring() {
        let cm = blue_theme(Variant::Blue).look.controls_at_100();
        let lay = layout(&ExplorerBar::new("Folders"), Rect::new(0, 83, 204, 300), &cm);
        assert_eq!(lay.header, Rect::new(0, 83, 200, 22));
        assert_eq!(lay.body, Rect::new(0, 106, 200, 277));
        assert_eq!(lay.close, Rect::new(179, 83, 20, 17));
    }
}
