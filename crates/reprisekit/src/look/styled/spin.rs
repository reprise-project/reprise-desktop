//! The spinner's buttons through [`Part::SpinUp`] and [`Part::SpinDown`]. A rect larger than 15x8
//! repeats the atlas's plain seam column or row, never part of the chevron.

use crate::classic::widgets::Arrow;
use crate::look::Paint;
use crate::pointer::{Lit, lit_of};
use crate::raster::{Canvas, Rect};
use crate::style::{Part, Style};

/// The white well and the gap row between the halves belong to [`super::field::draw_spin_field`].
pub fn draw_spin_buttons(
    st: &Style,
    c: &mut Canvas,
    p: &Paint,
    up: Rect,
    down: Rect,
    enabled: bool,
    lit: Lit<Arrow>,
) -> bool {
    if !st.has_parts(&[Part::SpinUp, Part::SpinDown]) {
        return false;
    }
    let state = |a| super::state(enabled, lit_of(lit, a));
    let (up, down) = (up.scaled(p.s), down.scaled(p.s));
    let look = p.small_look(c);
    let p = &p.small(&look);
    let st = p.look.style().unwrap_or(st);
    st.draw(c, up, Part::SpinUp, state(Arrow::Up), p.s);
    st.draw(c, down, Part::SpinDown, state(Arrow::Down), p.s);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blue;
    use crate::classic;
    use crate::interface::Interface;
    use crate::interfaces::theme_for;
    use crate::look::widgets::draw_spin_buttons as look_draw_spin_buttons;
    use crate::pointer::Interaction;
    use crate::style::State;

    #[test]
    fn a_classic_look_paints_the_classic_spin_buttons() {
        let theme = theme_for(Interface::Classic);
        let up = Rect::new(2, 2, 15, 8);
        let down = Rect::new(2, 10, 15, 8);
        for enabled in [true, false] {
            let (mut a, mut b) = (Canvas::new(20, 20), Canvas::new(20, 20));
            look_draw_spin_buttons(
                &mut a,
                &theme.paint(),
                up,
                down,
                enabled,
                Some((Arrow::Up, Interaction::Pressed)),
            );
            classic::widgets::draw_spin_buttons(&mut b, &theme.paint(), up, down, enabled);
            assert!(
                a == b,
                "a Classic spinner (enabled {enabled}) paints Classic's own buttons, the only ones Classic has"
            );
        }
    }

    fn px(part: Part, state: State, x: i32, y: i32) -> u32 {
        let s = blue::style();
        let p = s.part(part).unwrap();
        let f = p.frame(state);
        p.atlas.get(f.x + x, f.y + y)
    }

    /// Read from the middle of the chevron's solid core.
    fn ink(part: Part, state: State) -> u32 {
        match part {
            Part::SpinUp => px(part, state, 7, 3),
            _ => px(part, state, 7, 4),
        }
    }

    #[test]
    fn the_lit_blue_spin_button_takes_its_hot_or_pressed_frame() {
        let theme = theme_for(Interface::Blue);
        let (up, down) = (Rect::new(2, 2, 15, 8), Rect::new(2, 11, 15, 8));
        let draw = |enabled, lit| {
            let mut c = Canvas::new(20, 22);
            look_draw_spin_buttons(&mut c, &theme.paint(), up, down, enabled, lit);
            c
        };
        let frame_of = |c: &Canvas, r: Rect, part: Part, state: State| {
            (0..8).all(|y| (0..15).all(|x| c.get(r.x + x, r.y + y) == px(part, state, x, y)))
        };
        for (arrow, how, state) in [
            (Arrow::Up, Interaction::Hot, State::Hot),
            (Arrow::Up, Interaction::Pressed, State::Pressed),
            (Arrow::Down, Interaction::Hot, State::Hot),
            (Arrow::Down, Interaction::Pressed, State::Pressed),
        ] {
            let c = draw(true, Some((arrow, how)));
            let (lit, rest, lit_part, rest_part) = match arrow {
                Arrow::Up => (up, down, Part::SpinUp, Part::SpinDown),
                _ => (down, up, Part::SpinDown, Part::SpinUp),
            };
            assert!(frame_of(&c, lit, lit_part, state), "{arrow:?} {how:?}: its frame");
            assert!(
                frame_of(&c, rest, rest_part, State::Normal),
                "{arrow:?} {how:?}: the other at rest"
            );
        }
        let greyed = draw(false, None);
        for lit in [Some((Arrow::Up, Interaction::Hot)), Some((Arrow::Down, Interaction::Pressed))]
        {
            assert!(draw(false, lit) == greyed, "a greyed spinner under {lit:?}");
        }
    }

    /// Offsets from the `ink` pixels' own top-left, so draws at different sizes compare shapes
    /// alone.
    fn ink_shape(c: &Canvas, r: Rect, ink: u32) -> std::collections::BTreeSet<(i32, i32)> {
        let hits: Vec<(i32, i32)> = (r.y..r.y + r.height)
            .flat_map(|y| (r.x..r.x + r.width).map(move |x| (x, y)))
            .filter(|&(x, y)| c.get(x, y) == ink)
            .collect();
        let min_x = hits.iter().map(|&(x, _)| x).min().unwrap();
        let min_y = hits.iter().map(|&(_, y)| y).min().unwrap();
        hits.into_iter().map(|(x, y)| (x - min_x, y - min_y)).collect()
    }

    #[test]
    fn the_chevron_keeps_its_shape_at_every_buddy_size() {
        let s = blue::style();
        for part in [Part::SpinUp, Part::SpinDown] {
            for state in [State::Normal, State::Disabled] {
                let shape = |w, h| {
                    let r = Rect::new(2, 2, w, h);
                    let mut c = Canvas::new(24, 16);
                    s.draw(&mut c, r, part, state, 1);
                    ink_shape(&c, r, ink(part, state))
                };
                // A buddy column is a pixel wider than a spinner, a year field's taller too.
                for (w, h) in [(16, 8), (16, 9), (16, 10)] {
                    assert_eq!(shape(w, h), shape(15, 8), "{part:?} {state:?} {w}x{h}");
                }
            }
        }
    }

    /// Two 8 px buttons with a gap row, as a 21 px field splits its 17 px column.
    #[test]
    fn the_field_wells_the_buttons_with_a_face_gap_row() {
        let theme = theme_for(Interface::Blue);
        let p = theme.paint();
        let (white, face) = (p.cs.window.argb(), p.cs.button_face.argb());
        let (up, down) = (Rect::new(3, 3, 15, 8), Rect::new(3, 12, 15, 8));
        let field = Rect::new(0, 0, 21, 23);
        for enabled in [true, false] {
            let mut c = Canvas::new(22, 24);
            c.fill_rect(c.bounds(), crate::theme::Color::rgb(1, 2, 3));
            crate::look::widgets::draw_spin_field(&mut c, &p, field, up, down, enabled);
            look_draw_spin_buttons(&mut c, &p, up, down, enabled, None);
            for x in 2..19 {
                assert_eq!(c.get(x, 2), white, "well top at x {x}");
                assert_eq!(c.get(x, 20), white, "well bottom at x {x}");
                assert_eq!(c.get(x, 11), face, "gap row at x {x}");
            }
            for y in (3..11).chain(12..20) {
                assert_eq!(c.get(2, y), white, "well left at y {y}");
                assert_eq!(c.get(18, y), white, "well right at y {y}");
            }
        }
    }

    #[test]
    fn the_buttons_draw_nothing_outside_their_rects() {
        let theme = theme_for(Interface::Blue);
        let p = theme.paint();
        let (up, down) = (Rect::new(3, 3, 15, 8), Rect::new(3, 12, 15, 8));
        let under = crate::theme::Color::rgb(1, 2, 3).argb();
        for enabled in [true, false] {
            let mut c = Canvas::new(22, 24);
            c.fill_rect(c.bounds(), crate::theme::Color::rgb(1, 2, 3));
            look_draw_spin_buttons(&mut c, &p, up, down, enabled, None);
            for y in 0..24 {
                for x in 0..22 {
                    if !up.contains(x, y) && !down.contains(x, y) {
                        assert_eq!(c.get(x, y), under, "({x}, {y}) is untouched");
                    }
                }
            }
        }
    }

    #[test]
    fn a_style_with_only_the_up_part_falls_back_to_classic_whole() {
        let look = crate::look::styled::fixture::one_part_look(Part::SpinUp);
        let cs = crate::theme::ColorScheme::default();
        let p = Paint {
            cs: &cs,
            look: &look,
            s: 1,
            back: crate::look::Backdrop::Face,
            active: true,
            access_keys: true,
            maximized: false,
            text: crate::theme::TextUnits::ONE,
        };
        let (up, down) = (Rect::new(2, 2, 15, 8), Rect::new(2, 10, 15, 8));
        let (mut a, mut b) = (Canvas::new(20, 20), Canvas::new(20, 20));
        look_draw_spin_buttons(&mut a, &p, up, down, true, None);
        classic::widgets::draw_spin_buttons(&mut b, &p, up, down, true);
        assert!(a == b, "a style with no down part paints Classic's spinner");
    }
}
