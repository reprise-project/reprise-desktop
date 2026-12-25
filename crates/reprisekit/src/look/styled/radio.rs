use crate::look::Paint;
use crate::pointer::Interaction;
use crate::raster::{Canvas, Rect};
use crate::style::{Check, Part, State, Style};

pub fn draw_radio(
    st: &Style,
    c: &mut Canvas,
    p: &Paint,
    b: Rect,
    checked: bool,
    ptr: Interaction,
) -> bool {
    radio(st, c, p, b, checked, super::state(true, ptr))
}

pub fn draw_radio_disabled(st: &Style, c: &mut Canvas, p: &Paint, b: Rect, checked: bool) -> bool {
    radio(st, c, p, b, checked, State::Disabled)
}

fn radio(st: &Style, c: &mut Canvas, p: &Paint, b: Rect, checked: bool, state: State) -> bool {
    if st.part(Part::Radio).is_none() {
        return false;
    }
    let check = if checked { Check::Checked } else { Check::Unchecked };
    st.draw_check(c, b, Part::Radio, check, state, p.s);
    true
}

#[cfg(test)]
mod tests {
    use crate::classic;
    use crate::interface::Interface;
    use crate::interfaces::theme_for;
    use crate::look::Paint;
    use crate::look::styled::fixture::blue_paints;
    use crate::look::widgets::{draw_radio, draw_radio_disabled};
    use crate::metrics::ControlMetrics;
    use crate::pointer::Interaction;
    use crate::raster::{Canvas, Rect};
    use crate::style::{Check, Part, State, Style};

    #[test]
    fn a_classic_look_paints_the_classic_radio_button() {
        let theme = theme_for(Interface::Classic);
        let side = ControlMetrics::CLASSIC.radio;
        let b = Rect::new(2, 2, side, side);
        let (mut a, mut c) = (Canvas::new(20, 20), Canvas::new(20, 20));
        draw_radio(&mut a, &theme.paint(), b, true, Interaction::Idle);
        classic::widgets::draw_radio(&mut c, &theme.paint(), b, true);
        assert!(a == c, "a Classic checked radio button is the Classic painter's");
    }

    #[test]
    fn a_blue_radio_button_draws_the_frame_of_its_check_and_state() {
        let b = Rect::new(2, 2, 13, 13);
        for (checked, check) in [(false, Check::Unchecked), (true, Check::Checked)] {
            for (ptr, state) in [
                (Some(Interaction::Idle), State::Normal),
                (Some(Interaction::Hot), State::Hot),
                (Some(Interaction::Pressed), State::Pressed),
                (None, State::Disabled),
            ] {
                let draw = |c: &mut Canvas, p: &Paint| match ptr {
                    Some(ptr) => draw_radio(c, p, b, checked, ptr),
                    None => draw_radio_disabled(c, p, b, checked),
                };
                let want =
                    |c: &mut Canvas, st: &Style| st.draw_check(c, b, Part::Radio, check, state, 1);
                assert!(blue_paints(20, 20, draw, want), "{check:?} {state:?}");
            }
        }
    }
}
