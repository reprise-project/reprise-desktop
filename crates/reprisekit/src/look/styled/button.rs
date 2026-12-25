//! The push button through [`Part::PushButton`]. Its frame is the first that holds of Disabled,
//! Pressed, Hot, Default, Focused and Normal: the pointer outranks the rings only while on the
//! button.

use crate::classic::widgets::{RingInk, draw_button_label, draw_focus_ring_screen, draw_label};
use crate::look::Paint;
use crate::pointer::Interaction;
use crate::raster::{Canvas, Rect};
use crate::style::{Part, State, Style};
use crate::text::{Align, TextRenderer};

const FOCUS_INSET: i32 = 3;
/// A High Contrast default button's inner ring runs on the [`FOCUS_INSET`] line, so its dots sit
/// further in.
const CONTRAST_DEFAULT_FOCUS_INSET: i32 = 4;
/// Relative luminance above which a label is light, so the face under it is dark.
const LIGHT_INK: f64 = 0.18;

/// `shield` puts the administrator shield before the label.
#[expect(clippy::too_many_arguments)]
pub fn draw_button(
    st: &Style,
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    r: Rect,
    label: &str,
    shield: bool,
    default: bool,
    ptr: Interaction,
    enabled: bool,
    focus: bool,
    px: u32,
) -> bool {
    let part = Part::PushButton;
    draw_part_button_with_shield(
        st, part, c, text, p, r, label, shield, default, ptr, enabled, focus, px,
    )
}

/// [`draw_button`] through `part`, which may lack some states (they draw its first frame) and may
/// name its own label ink.
#[expect(clippy::too_many_arguments)]
pub fn draw_part_button(
    st: &Style,
    part: Part,
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    r: Rect,
    label: &str,
    default: bool,
    ptr: Interaction,
    enabled: bool,
    focus: bool,
    px: u32,
) -> bool {
    draw_part_button_with_shield(
        st, part, c, text, p, r, label, false, default, ptr, enabled, focus, px,
    )
}

#[expect(clippy::too_many_arguments)]
fn draw_part_button_with_shield(
    st: &Style,
    part: Part,
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    r: Rect,
    label: &str,
    shield: bool,
    default: bool,
    ptr: Interaction,
    enabled: bool,
    focus: bool,
    px: u32,
) -> bool {
    if st.part(part).is_none() {
        return false;
    }
    let state = if !enabled {
        State::Disabled
    } else if ptr == Interaction::Pressed {
        State::Pressed
    } else if ptr == Interaction::Hot {
        State::Hot
    } else if default {
        State::Default
    } else if focus {
        State::Focused
    } else {
        State::Normal
    };
    st.draw(c, r, part, state, p.s);
    if state == State::Default {
        pulse(st, c, r, part, p.s);
    }
    let ink = if enabled {
        held_ink(st, part, ptr)
            .or_else(|| st.text_color(part, State::Normal))
            .unwrap_or(p.cs.button_text)
    } else {
        st.text_color(part, State::Disabled)
            .or_else(|| st.text_color(Part::PushButton, State::Disabled))
            .unwrap_or(p.cs.gray_text)
    };
    let content = st.content_rect(part, r, p.s);
    if shield {
        draw_button_label(c, text, p, content, label, Some(ink), true, enabled, px);
    } else {
        draw_label(c, text, content, label, false, ink, Align::Center, px, p.s);
    }
    let inset = match st.high_contrast && state == State::Default && part == Part::PushButton {
        true => CONTRAST_DEFAULT_FOCUS_INSET,
        false => FOCUS_INSET,
    };
    let ring = r.inset(inset * p.s);
    if focus && !ring.is_empty() {
        // Puts the button's own top-left on an even dot.
        let s = p.s.max(1);
        let origin = (-r.x.div_euclid(s), -r.y.div_euclid(s));
        // High Contrast dots stay a scheme colour, and XOR would leave them dark on a dark face.
        let ink = match st.high_contrast || ink.luminance() > LIGHT_INK {
            true => RingInk::Solid(ink),
            false => RingInk::Xor(p.cs.button_face),
        };
        draw_focus_ring_screen(c, ring, p.s, ink, origin);
    }
    true
}

pub fn held_ink(st: &Style, part: Part, ptr: Interaction) -> Option<crate::theme::Color> {
    (ptr == Interaction::Pressed).then(|| st.text_color(part, State::Pressed)).flatten()
}

/// A default button breathing towards its style's [`State::Pulse`] frame while the host's clock
/// runs ([`Canvas::pulse_light`]).
fn pulse(st: &Style, c: &mut Canvas, r: Rect, part: Part, s: i32) {
    let Some((light, next)) = c.pulse_light() else {
        return;
    };
    if !st.part(part).is_some_and(|img| img.states.contains(&State::Pulse)) {
        return;
    }
    let lit = (light * 255.0).round() as u32;
    if lit > 0 {
        let mut face = c.scratch(r.width.max(0) as u32, r.height.max(0) as u32);
        let at = Rect::new(0, 0, r.width, r.height);
        st.draw(&mut face, at, part, State::Pulse, s);
        c.blit_over_faded(r.x, r.y, &face, lit, 255);
    }
    match next {
        Some(after) => c.ask_frame(after, r),
        None => c.report_rest(r),
    }
}

pub fn draw_button_face(
    st: &Style,
    c: &mut Canvas,
    r: Rect,
    enabled: bool,
    ptr: Interaction,
    s: i32,
) -> bool {
    if st.part(Part::PushButton).is_none() {
        return false;
    }
    st.draw(c, r, Part::PushButton, super::state(enabled, ptr), s);
    true
}

#[cfg(test)]
mod tests {
    use crate::blue::{self, Variant};
    use crate::classic;
    use crate::interface::Interface;
    use crate::interfaces;
    use crate::interfaces::theme_for;
    use crate::look::Paint;
    use crate::look::styled::fixture::solid_frames;
    use crate::look::widgets::draw_button;
    use crate::pointer::Interaction;
    use crate::raster::{Canvas, Rect};
    use crate::style::{Layout, Part, PartImage, State};
    use crate::text::TextRenderer;
    use crate::theme::{Color, ColorScheme, FontConfig, Theme};

    #[test]
    fn a_classic_look_paints_the_classic_painter() {
        let theme = Theme { access_keys: true, ..theme_for(Interface::Classic) };
        let text = TextRenderer::load(&theme.fonts);
        let r = Rect::new(0, 0, 75, 23);
        let (mut a, mut b) = (Canvas::new(80, 30), Canvas::new(80, 30));
        draw_button(
            &mut a,
            &text,
            &theme.paint(),
            r,
            "&OK",
            true,
            Interaction::Idle,
            true,
            true,
            theme.fonts.size_px,
        );
        classic::widgets::draw_button(
            &mut b,
            &text,
            &theme.paint(),
            r,
            "&OK",
            true,
            false,
            true,
            true,
            theme.fonts.size_px,
        );
        assert!(a == b, "a Classic push button paints the Classic painter");
    }

    type Flags = (bool, Interaction, bool, bool);

    const NORMAL: Flags = (false, Interaction::Idle, true, false);
    const DEFAULT: Flags = (true, Interaction::Idle, true, false);
    const HOT: Flags = (false, Interaction::Hot, true, false);
    const PRESSED: Flags = (false, Interaction::Pressed, true, false);
    const DISABLED: Flags = (false, Interaction::Idle, false, false);
    const FOCUSED: Flags = (false, Interaction::Idle, true, true);

    fn blue() -> Theme {
        Theme { access_keys: true, ..theme_for(Interface::Blue) }
    }

    fn filled(mut c: Canvas, bg: Color) -> Canvas {
        c.fill_rect(Rect::new(0, 0, c.width as i32, c.height as i32), bg);
        c
    }

    fn dialog(w: u32, h: u32) -> Canvas {
        filled(Canvas::new(w, h), blue().colors.button_face)
    }

    fn button_on(size: (i32, i32), label: &str, flags: Flags) -> Canvas {
        let mut c = dialog(size.0 as u32, size.1 as u32);
        let theme = blue();
        let text = TextRenderer::load(&theme.fonts);
        let (default, ptr, enabled, focus) = flags;
        draw_button(
            &mut c,
            &text,
            &theme.paint(),
            Rect::new(0, 0, size.0, size.1),
            label,
            default,
            ptr,
            enabled,
            focus,
            theme.fonts.size_px,
        );
        c
    }

    fn button(label: &str, flags: Flags) -> Canvas {
        button_on((75, 23), label, flags)
    }

    #[test]
    fn a_push_button_draws_the_frame_of_its_state() {
        let r = Rect::new(0, 0, 100, 30);
        for (flags, state) in [
            (NORMAL, State::Normal),
            (HOT, State::Hot),
            (PRESSED, State::Pressed),
            (DISABLED, State::Disabled),
            (DEFAULT, State::Default),
            ((true, Interaction::Hot, true, false), State::Hot),
            ((false, Interaction::Hot, false, false), State::Disabled),
            ((false, Interaction::Pressed, false, false), State::Disabled),
        ] {
            let mut want = dialog(100, 30);
            blue::style().draw(&mut want, r, Part::PushButton, state, 1);
            assert!(button_on((100, 30), "", flags) == want, "{flags:?} draws {state:?}");
            let (default, ptr, enabled, _) = flags;
            if !default {
                let mut c = dialog(100, 30);
                crate::look::widgets::draw_button_face(&mut c, &blue().paint(), r, enabled, ptr);
                assert!(c == want, "a bare face, {flags:?}, draws {state:?}");
            }
        }
        let (hot, focused_hot) =
            (button("", HOT), button("", (false, Interaction::Hot, true, true)));
        for (x, y) in [(7, 2), (3, 20)] {
            assert_eq!(focused_hot.get(x, y), hot.get(x, y), "the hot ring at ({x}, {y})");
        }
    }

    #[test]
    fn a_focused_button_has_the_blue_ring_and_a_dotted_ring_3_px_in() {
        let c = button("", FOCUSED);
        assert!(button("", (true, Interaction::Idle, true, true)) == c, "the default button too");
        let ring = button("", DEFAULT);
        let face = blue().colors.button_face.argb() & 0xFF_FFFF;
        for (x, y) in [(2, 2), (3, 3), (5, 3), (11, 19), (4, 10)] {
            assert_eq!(c.get(x, y), ring.get(x, y), "no dot at ({x}, {y})");
        }
        for (x, y) in [(4, 3), (3, 4), (71, 4), (10, 19), (3, 10)] {
            assert_eq!(c.get(x, y), ring.get(x, y) ^ face, "a dot at ({x}, {y})");
        }
    }

    #[test]
    fn a_focused_button_on_a_dark_face_dots_its_ring_in_the_label_ink() {
        let theme = interfaces::blue_theme_in(Variant::Blue, true);
        let st = theme.look.style().expect("Blue is styled");
        let ink =
            (st.text_color(Part::PushButton, State::Normal)).unwrap_or(theme.colors.button_text);
        assert!(ink.luminance() > super::LIGHT_INK, "dark Blue's label is light");
        let text = TextRenderer::load(&theme.fonts);
        let draw = |focus| {
            let mut c = filled(Canvas::new(75, 23), theme.colors.button_face);
            let r = Rect::new(0, 0, 75, 23);
            let (p, px) = (theme.paint(), theme.fonts.size_px);
            draw_button(&mut c, &text, &p, r, "", false, Interaction::Idle, true, focus, px);
            c
        };
        let focused = draw(true);
        for (x, y) in [(4, 3), (3, 4), (71, 4), (10, 19), (3, 10)] {
            assert_eq!(focused.get(x, y), ink.argb(), "a dot at ({x}, {y})");
        }
        for (x, y) in [(3, 3), (5, 3), (11, 19)] {
            assert_ne!(focused.get(x, y), ink.argb(), "no dot at ({x}, {y})");
        }
    }

    fn inked(c: &Canvas, ink: Color) -> Vec<(i32, i32)> {
        (0..c.height as i32)
            .flat_map(|y| (0..c.width as i32).map(move |x| (x, y)))
            .filter(|&(x, y)| c.get(x, y) == ink.argb())
            .collect()
    }

    #[test]
    fn a_held_button_keeps_its_label_in_place() {
        let black = blue().colors.button_text;
        let at_rest = inked(&button("Cancel", NORMAL), black);
        assert!(!at_rest.is_empty(), "the label inks button_text");
        assert_eq!(
            inked(&button("Cancel", PRESSED), black),
            at_rest,
            "the held label inks the same pixels"
        );
    }

    #[test]
    fn a_greyed_label_is_flat() {
        let cs = blue().colors;
        let c = button("Apply", DISABLED);
        assert!(
            !inked(&c, crate::blue::Variant::Blue.scheme().inks.greyed_label).is_empty(),
            "the greyed label inks the greyed label ink"
        );
        assert!(inked(&c, cs.gray_text).is_empty(), "the greyed label inks no gray_text");
        assert!(inked(&c, cs.button_hilight).is_empty(), "the greyed label has no white etch");
    }

    fn ink_rows(c: &Canvas, ink: Color) -> Vec<i32> {
        let mut rows: Vec<i32> = inked(c, ink).into_iter().map(|(_, y)| y).collect();
        rows.dedup();
        rows
    }

    #[test]
    fn the_label_sits_a_pixel_below_the_middle() {
        let theme = blue();
        crate::pins::fonts();
        let black = theme.colors.button_text;
        let c = button("&Cancel", NORMAL);
        let want: Vec<i32> = (7..=15).chain([17]).collect();
        assert_eq!(
            ink_rows(&c, black),
            want,
            "the glyphs ink rows 7 to 15 (baseline 15) and the underline row 17"
        );
        let underline: Vec<i32> =
            inked(&c, black).into_iter().filter(|&(_, y)| y == 17).map(|(x, _)| x).collect();
        assert_eq!(underline, (21..=27).collect::<Vec<i32>>(), "the C's underline runs x 21 to 27");
    }

    type Shape = Vec<(i32, i32)>;

    fn label_on_button_and_free(label: &str) -> (Shape, Shape) {
        let theme = blue();
        let text = TextRenderer::load(&theme.fonts);
        let black = theme.colors.button_text;
        let mut free = Canvas::new(200, 23);
        classic::widgets::draw_label(
            &mut free,
            &text,
            Rect::new(10, 1, 180, 22),
            label,
            false,
            black,
            crate::text::Align::Left,
            theme.fonts.size_px,
            1,
        );
        let shape = |c: &Canvas| {
            let ink = inked(c, black);
            let x0 = ink.iter().map(|&(x, _)| x).min().unwrap_or(0);
            let mut v: Vec<(i32, i32)> = ink.into_iter().map(|(x, y)| (x - x0, y)).collect();
            v.sort_unstable();
            v
        };
        (shape(&button(label, NORMAL)), shape(&free))
    }

    #[test]
    fn a_75_px_button_shows_a_67_px_label_whole_and_clips_a_wider_one() {
        let theme = blue();
        let text = TextRenderer::load(&theme.fonts);
        crate::pins::fonts();
        let px = theme.fonts.size_px;
        let width = |l: &str| l.chars().map(|ch| text.advance(ch, false, px)).sum::<i32>();
        assert_eq!(width("Clock Settings"), 67);
        let (on, free) = label_on_button_and_free("Clock Settings");
        assert_eq!(on, free, "a 67 px label draws whole");
        assert_eq!(width("Apply Settings"), 69);
        let (on, free) = label_on_button_and_free("Apply Settings");
        assert!(on.len() < free.len(), "a 69 px label loses its outer columns");
    }

    #[test]
    fn a_label_moves_by_its_content_margins_times_the_paint_scale() {
        let cs = ColorScheme::default();
        let text = TextRenderer::load(&FontConfig::default().scaled(2));
        let ink_at = |content: crate::raster::Insets| {
            let img = PartImage::new(
                solid_frames(&[Color::rgb(10, 0, 0)]),
                &[State::Normal],
                Layout::Vertical,
            )
            .content(content);
            let look = crate::look::styled::fixture::one_part_look_with(Part::PushButton, img);
            let p = Paint {
                cs: &cs,
                look: &look,
                s: 2,
                back: crate::look::Backdrop::Face,
                active: true,
                access_keys: true,
                maximized: false,
                text: crate::theme::TextUnits::ONE,
            };
            let mut c = Canvas::new(150, 46);
            let r = Rect::new(0, 0, 150, 46);
            draw_button(&mut c, &text, &p, r, "Ab", false, Interaction::Idle, true, false, 22);
            let ink = inked(&c, cs.button_text);
            let x = ink.iter().map(|&(x, _)| x).min().expect("the label inks");
            let y = ink.iter().map(|&(_, y)| y).min().expect("the label inks");
            (x, y)
        };
        let (x0, y0) = ink_at(crate::raster::Insets::ZERO);
        let (x1, y1) = ink_at(crate::raster::Insets::new(12, 6, 4, 2));
        assert_eq!(
            (x1 - x0, y1 - y0),
            (8, 4),
            "margins 12, 6, 4 and 2 move the centred label 4 px right and 2 px down, 8 and 4 device px at s = 2"
        );
    }

    #[test]
    fn a_glass_default_button_pulses_at_the_clock() {
        use crate::anim::{PULSE_PERIOD, pulse_frame};
        let text = TextRenderer::load(&theme_for(Interface::Glass).fonts);
        let mut got = Vec::new();
        for s in [1, 2] {
            let theme = theme_for(Interface::Glass).scaled(s);
            let draw = |clock: Option<std::time::Duration>, active: bool| {
                let p = Paint { active, ..theme.paint() };
                let mut c = Canvas::new((80 * s) as u32, (30 * s) as u32);
                c.fill_rect(c.bounds(), p.cs.button_face);
                c.set_clock(clock);
                let r = Rect::new(2, 2, 75, 23).scaled(s);
                draw_button(&mut c, &text, &p, r, "", true, Interaction::Idle, true, false, 11);
                c
            };
            let at = [std::time::Duration::ZERO, PULSE_PERIOD / 4, PULSE_PERIOD / 2];
            let [mut rest, mut quarter, mut peak] = at.map(|t| draw(Some(t), true));
            assert_ne!(rest.pixels, peak.pixels, "{s}: the peak's face differs from the rest's");
            assert_ne!(quarter.pixels, peak.pixels, "{s}: a quarter in is half lit");
            let mid = (40 * s, 18 * s);
            assert_eq!(rest.get(3 * s, 12 * s), peak.get(3 * s, 12 * s), "{s}: the ring holds");
            assert_ne!(rest.get(mid.0, mid.1), peak.get(mid.0, mid.1), "{s}: the face lights");
            let ask = peak.take_frame_ask().expect("a pulsing button asks for its next frame");
            assert_eq!(ask.after, pulse_frame(PULSE_PERIOD / 2));
            assert_eq!(ask.rects, vec![Rect::new(2, 2, 75, 23).scaled(s)]);
            assert!(rest.take_frame_ask().is_some(), "{s}: at rest it still pulses on");
            quarter.take_frame_ask();
            let mut still = draw(None, true);
            assert_eq!(still.pixels, rest.pixels, "{s}: no clock draws the rest");
            assert_eq!(still.take_frame_ask(), None, "{s}: no clock, no frames");
            let mut inactive = draw(Some(PULSE_PERIOD / 2), false);
            assert_eq!(inactive.take_frame_ask(), None, "{s}: an inactive window asks nothing");
            for (name, c) in [("rest", &rest), ("quarter", &quarter), ("peak", &peak)] {
                got.push((format!("{name} {s}"), crate::pins::fnv(c)));
            }
        }
        crate::pins::check("glass/default_pulse", &got);
    }

    /// It draws a frame once the light has moved a step, so the slow ends take few.
    #[test]
    fn a_glass_default_button_draws_a_breath_in_sixteen_frames_a_light_step_apart() {
        use crate::anim::{PULSE_PERIOD, pulse};
        let text = TextRenderer::stub(11, |_| 6);
        let theme = theme_for(Interface::Glass);
        let p = Paint { active: true, ..theme.paint() };
        let mut t = std::time::Duration::ZERO;
        let mut lit = vec![pulse(t)];
        while t < PULSE_PERIOD {
            let mut c = Canvas::new(80, 30);
            c.set_clock(Some(t));
            let r = Rect::new(2, 2, 75, 23);
            draw_button(&mut c, &text, &p, r, "", true, Interaction::Idle, true, false, 11);
            t += c.take_frame_ask().expect("each frame asks for the next").after;
            lit.push(pulse(t));
        }
        assert_eq!(lit.len() - 1, 16, "frames in one breath");
        for w in lit.windows(2) {
            assert!(
                (w[1] - w[0]).abs() <= 0.13,
                "a frame moves the light by at most a step: {w:?}"
            );
        }
        let peak = lit.iter().copied().fold(0.0, f64::max);
        assert!(peak > 0.999, "the peak is drawn, got {peak}");
    }

    #[test]
    fn a_rested_glass_default_button_holds_the_lit_peak_until_stirred() {
        use crate::anim::{PULSE_PERIOD, Pulse};
        use std::time::Duration;
        let text = TextRenderer::stub(11, |_| 6);
        for s in [1, 2] {
            let theme = theme_for(Interface::Glass).scaled(s);
            let p = Paint { active: true, ..theme.paint() };
            let r = Rect::new(2, 2, 75, 23).scaled(s);
            let draw = |clock: Duration, pulse: Option<Pulse>| {
                let mut c = Canvas::new((80 * s) as u32, (30 * s) as u32);
                c.fill_rect(c.bounds(), p.cs.button_face);
                c.set_clock(Some(clock));
                if let Some(pulse) = pulse {
                    c.set_pulse(pulse);
                }
                draw_button(&mut c, &text, &p, r, "", true, Interaction::Idle, true, false, 11);
                c
            };
            let peak = draw(PULSE_PERIOD / 2, None);
            let idle = Duration::from_secs(600);
            let mut pulse = Pulse::new(Duration::ZERO);
            let mut rested = draw(idle, Some(pulse));
            assert!(rested.pixels == peak.pixels, "{s}: rests on the lit peak");
            assert_eq!(rested.take_frame_ask(), None, "{s}: a rested pulse asks nothing");
            assert_eq!(rested.take_rests(), vec![r], "{s}: and says where it rests");

            assert!(pulse.stir(idle), "{s}: the stir wakes a rested pulse");
            let mut stirred = draw(idle + PULSE_PERIOD / 4, Some(pulse));
            assert!(stirred.pixels != peak.pixels, "{s}: it breathes out again");
            assert!(stirred.take_frame_ask().is_some(), "{s}: asking frames");
            assert!(stirred.take_rests().is_empty(), "{s}: no longer resting");
        }
    }

    #[test]
    fn under_reduce_motion_a_glass_default_button_keeps_its_resting_face_and_asks_no_frames() {
        use crate::anim::PULSE_PERIOD;
        let text = TextRenderer::load(&theme_for(Interface::Glass).fonts);
        let theme = theme_for(Interface::Glass);
        let p = theme.paint();
        let draw = |clock: std::time::Duration, reduce: bool| {
            let mut c = Canvas::new(80, 30);
            c.fill_rect(c.bounds(), p.cs.button_face);
            c.set_clock(Some(clock));
            c.set_reduce_motion(reduce);
            let r = Rect::new(2, 2, 75, 23);
            draw_button(&mut c, &text, &p, r, "", true, Interaction::Idle, true, false, 11);
            c
        };
        let rest = draw(std::time::Duration::ZERO, false);
        for t in [std::time::Duration::ZERO, PULSE_PERIOD / 4, PULSE_PERIOD / 2] {
            let mut c = draw(t, true);
            assert_eq!(c.pixels, rest.pixels, "{t:?}: the resting face");
            assert_eq!(c.take_frame_ask(), None, "{t:?}: no frames asked");
        }
    }
}
