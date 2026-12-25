//! The check box through [`Part::CheckBox`]; the label and focus ring stay the caller's.

use crate::classic::widgets::CheckState;
use crate::look::Paint;
use crate::raster::{Canvas, Rect};
use crate::style::{Check, Part, State, Style};

pub fn draw_checkbox(
    st: &Style,
    c: &mut Canvas,
    p: &Paint,
    b: Rect,
    check: CheckState,
    state: State,
) -> bool {
    if st.part(Part::CheckBox).is_none() {
        return false;
    }
    let check = match check {
        CheckState::Off => Check::Unchecked,
        CheckState::On => Check::Checked,
        CheckState::Mixed => Check::Mixed,
    };
    st.draw_check(c, b, Part::CheckBox, check, state, p.s);
    true
}

#[cfg(test)]
mod tests {
    use crate::classic;
    use crate::classic::widgets::CheckState;
    use crate::interface::Interface;
    use crate::interfaces::theme_for;
    use crate::look::Paint;
    use crate::look::styled::fixture::blue_paints;
    use crate::look::widgets::{
        draw_checkbox, draw_checkbox_disabled, draw_checkbox_state, draw_checkbox_state_disabled,
    };
    use crate::pointer::Interaction;
    use crate::raster::{Canvas, Rect};
    use crate::style::{Check, Part, State};

    const B: Rect = Rect::new(2, 2, 13, 13);

    #[test]
    fn a_classic_check_box_paints_the_classic_painter() {
        let theme = theme_for(Interface::Classic);
        for state in [CheckState::Off, CheckState::On, CheckState::Mixed] {
            let (mut a, mut c) = (Canvas::new(17, 17), Canvas::new(17, 17));
            draw_checkbox_state(&mut a, &theme.paint(), B, state, Interaction::Idle);
            classic::widgets::draw_checkbox_state(&mut c, &theme.paint(), B, state);
            assert!(a == c, "a Classic {state:?} check box paints Classic's box");
        }
    }

    #[test]
    fn a_blue_check_box_paints_the_frame_of_its_check_and_state() {
        for (check, art) in [
            (CheckState::Off, Check::Unchecked),
            (CheckState::On, Check::Checked),
            (CheckState::Mixed, Check::Mixed),
        ] {
            for (ptr, state) in [
                (Some(Interaction::Idle), State::Normal),
                (Some(Interaction::Hot), State::Hot),
                (Some(Interaction::Pressed), State::Pressed),
                (None, State::Disabled),
            ] {
                let paints = |draw: &dyn Fn(&mut Canvas, &Paint)| {
                    blue_paints(17, 17, draw, |c, st| {
                        st.draw_check(c, B, Part::CheckBox, art, state, 1)
                    })
                };
                assert!(
                    paints(&|c, p| match ptr {
                        Some(ptr) => draw_checkbox_state(c, p, B, check, ptr),
                        None => draw_checkbox_state_disabled(c, p, B, check),
                    }),
                    "{check:?} {state:?}"
                );
                let on = check == CheckState::On;
                assert!(
                    check == CheckState::Mixed
                        || paints(&|c, p| match ptr {
                            Some(ptr) => draw_checkbox(c, p, B, on, ptr),
                            None => draw_checkbox_disabled(c, p, B, on),
                        }),
                    "ticked {on}, {state:?}"
                );
            }
        }
    }

    #[test]
    fn a_greyed_classic_check_box_shows_mixed_empty() {
        let theme = theme_for(Interface::Classic);
        for (state, checked) in
            [(CheckState::Off, false), (CheckState::On, true), (CheckState::Mixed, false)]
        {
            let (mut a, mut c) = (Canvas::new(17, 17), Canvas::new(17, 17));
            draw_checkbox_state_disabled(&mut a, &theme.paint(), B, state);
            classic::widgets::draw_checkbox_disabled(&mut c, &theme.paint(), B, checked);
            assert!(a == c, "a greyed Classic {state:?} box ticked {checked}");
        }
    }
}
