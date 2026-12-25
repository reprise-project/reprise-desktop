//! The trackbar through the style's track and thumb parts, with flat ticks from
//! [`TrackMarks`](crate::style::TrackMarks). `st` is the style built at the layout's grown scale.

use crate::look::Paint;
use crate::pointer::Interaction;
use crate::raster::{Canvas, Rect};
use crate::style::{Part, State, Style};
use crate::trackbar::{Layout, boost_shade, boost_zone, vertical_ticks};

/// Horizontal only.
pub fn draw_trackbar(
    st: &Style,
    c: &mut Canvas,
    p: &Paint,
    lay: &Layout,
    enabled: bool,
    focused: bool,
    thumb: Interaction,
) -> bool {
    if !st.has_parts(&[Part::TrackbarTrack, Part::TrackbarThumb]) {
        return false;
    }
    let (s, k) = (p.s, lay.grow);
    let g = s * k;
    let m = st.track_marks;
    let state = if enabled { State::Normal } else { State::Disabled };
    let ch = lay.channel;
    let track = Rect::new(ch.x, ch.y + k * m.drop, ch.width, ch.height);
    st.draw(c, track.scaled(s), Part::TrackbarTrack, state, g);
    let base = lay.bounds.y + k * m.tick_y;
    for (i, &tx) in lay.ticks.iter().enumerate() {
        let end = i == 0 || i + 1 == lay.ticks.len();
        if !lay.ticked || (m.sparse && i % lay.tick_every != 0 && !end) {
            continue;
        }
        let len = if end { m.end_len } else { m.tick_len };
        c.fill_rect(Rect::new(tx * s, base * s, g, len * g), m.ink);
    }
    if let (Some(shade), Some(full)) = (boost_shade(lay), lay.full_at) {
        let ink = if enabled { m.boost } else { m.ink };
        let shade = Rect::new(shade.x, shade.y + k * m.drop, shade.width, shade.height);
        c.fill_rect(shade.scaled(s), ink);
        if lay.ticked {
            c.fill_rect(Rect::new(lay.ticks[full], base, k, k * m.end_len).scaled(s), ink);
        }
    }
    let thumb = thumb_state(p, enabled, focused, thumb);
    st.draw(c, lay.thumb.scaled(s), Part::TrackbarThumb, thumb, g);
    true
}

pub fn draw_vertical_trackbar(
    st: &Style,
    c: &mut Canvas,
    p: &Paint,
    lay: &Layout,
    enabled: bool,
    focused: bool,
    thumb: Interaction,
) -> bool {
    if !st.has_parts(&[Part::TrackbarTrackV, Part::TrackbarThumbV]) {
        return false;
    }
    let (s, g) = (p.s, p.s * lay.grow);
    let m = st.track_marks;
    let state = if enabled { State::Normal } else { State::Disabled };
    st.draw(c, lay.channel.scaled(s), Part::TrackbarTrackV, state, g);
    let every = if m.sparse { lay.tick_every } else { 1 };
    for tick in vertical_ticks(lay, every, m.tick_len, m.end_len_v) {
        c.fill_rect(tick.scaled(s), m.ink);
    }
    if let Some((shade, marks)) = boost_zone(lay, m.end_len_v) {
        let ink = if enabled { m.boost } else { m.ink };
        for r in std::iter::once(shade).chain(marks) {
            c.fill_rect(r.scaled(s), ink);
        }
    }
    let thumb = thumb_state(p, enabled, focused, thumb);
    st.draw(c, lay.thumb.scaled(s), Part::TrackbarThumbV, thumb, g);
    true
}

fn thumb_state(p: &Paint, enabled: bool, focused: bool, thumb: Interaction) -> State {
    match super::state(enabled, thumb) {
        State::Normal if focused && p.active => State::Focused,
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use crate::classic;
    use crate::interface::Interface;
    use crate::interfaces::theme_for;
    use crate::look::widgets::{draw_trackbar, draw_vertical_trackbar};
    use crate::pointer::Interaction;
    use crate::raster::Canvas;
    use crate::style::TrackMarks;
    use crate::style::{Part, State};
    use crate::theme::Color;
    use crate::trackbar;

    const SENTINEL: Color = Color::rgb(0x12, 0x34, 0x56);
    const TRACK_DROP: i32 = TrackMarks::LOW.drop;
    const TICK_Y: i32 = TrackMarks::LOW.tick_y;
    const TICK_LEN: i32 = TrackMarks::LOW.tick_len;
    const TICK: Color = crate::blue::scheme::NAVY.inks.track_tick;

    fn blue(enabled: bool) -> (Canvas, trackbar::Layout) {
        blue_lit(enabled, Interaction::Idle)
    }

    fn blue_lit(enabled: bool, thumb: Interaction) -> (Canvas, trackbar::Layout) {
        let theme = theme_for(Interface::Blue);
        let lay = trackbar::layout(&trackbar::TrackBar::new(13, 18), 69, 315, 71);
        let mut c = Canvas::new(200, 400);
        c.fill_rect(c.bounds(), SENTINEL);
        draw_trackbar(&mut c, &theme.paint(), &lay, enabled, false, thumb);
        (c, lay)
    }

    #[test]
    fn a_classic_look_paints_the_classic_painter() {
        let theme = theme_for(Interface::Classic);
        let tb = trackbar::TrackBar::new(13, 18);
        let lay = trackbar::layout(&tb, 4, 4, 71);
        for enabled in [true, false] {
            let (mut a, mut b) = (Canvas::new(90, 40), Canvas::new(90, 40));
            draw_trackbar(&mut a, &theme.paint(), &lay, enabled, false, Interaction::Idle);
            classic::trackbar::draw(&mut b, &theme.paint(), &lay, enabled);
            assert!(a == b, "a Classic look paints the Classic painter");
        }
    }

    fn lum(px: u32) -> u32 {
        ((px >> 16) & 0xFF) + ((px >> 8) & 0xFF) + (px & 0xFF)
    }

    #[test]
    fn a_blue_track_runs_one_row_under_the_channel() {
        let (c, lay) = blue(true);
        let ch = lay.channel;
        let y = ch.y + TRACK_DROP;
        assert_eq!(y, 323, "the track's top row is 323");
        assert_eq!(c.get(80, y - 1), SENTINEL.argb(), "nothing above the track");
        let rows: Vec<u32> = (0..4).map(|i| lum(c.get(80, y + i))).collect();
        assert!(rows[0] < 3 * 0xB0, "the top line is dark grey");
        assert!(rows[1] > 3 * 0xE0 && rows[2] > 3 * 0xE0, "two pale rows");
        assert!(rows[3] >= rows[1] && rows[3] >= rows[2], "the bottom row is the lightest");
        assert_eq!(c.get(80, y + 4), SENTINEL.argb(), "nothing below the track");
        assert!(lum(c.get(ch.x, y + 2)) < 3 * 0xB0, "the left end's edge is dark");
        let r = ch.right() - 1;
        assert!(lum(c.get(r, y + 1)) > 3 * 0xE0, "the right end's edge is light");
        assert_eq!(c.get(r + 1, y + 1), SENTINEL.argb(), "the track stops at the channel's right");
    }

    #[test]
    fn a_blue_trackbar_draws_short_grey_ticks() {
        let (c, lay) = blue(true);
        let top = lay.bounds.y + TICK_Y;
        assert_eq!(top, 338, "the ticks start on row 338");
        for (i, &tx) in lay.ticks.iter().enumerate() {
            assert_eq!(c.get(tx, top - 1), SENTINEL.argb(), "tick {i} starts on row 338");
            for dy in 0..TICK_LEN {
                assert_eq!(c.get(tx, top + dy), TICK.argb(), "tick {i} row {dy} is grey");
            }
            assert_eq!(c.get(tx, top + TICK_LEN), SENTINEL.argb(), "tick {i} is 3 rows long");
            assert_eq!(c.get(tx + 1, top), SENTINEL.argb(), "tick {i} is 1 px wide");
        }
        assert!(top + TICK_LEN <= lay.bounds.bottom(), "the ticks stay inside the trackbar");
    }

    #[test]
    fn a_blue_thumb_draws_the_frame_of_its_state_and_the_rest_stays() {
        let (rest, lay) = blue(true);
        for (enabled, ptr, state) in [
            (true, Interaction::Idle, State::Normal),
            (true, Interaction::Hot, State::Hot),
            (true, Interaction::Pressed, State::Pressed),
            (false, Interaction::Idle, State::Disabled),
            (false, Interaction::Hot, State::Disabled),
            (false, Interaction::Pressed, State::Disabled),
        ] {
            let mut want = rest.clone();
            want.fill_rect(lay.thumb, SENTINEL);
            crate::blue::style().draw(&mut want, lay.thumb, Part::TrackbarThumb, state, 1);
            assert!(blue_lit(enabled, ptr).0 == want, "enabled {enabled}, {ptr:?}: {state:?}");
        }
    }

    #[test]
    fn a_style_with_only_the_track_part_falls_back_to_classic_whole() {
        let look = crate::look::styled::fixture::one_part_look(Part::TrackbarTrack);
        let cs = crate::theme::ColorScheme::default();
        let p = crate::look::Paint {
            cs: &cs,
            look: &look,
            s: 1,
            back: crate::look::Backdrop::Face,
            active: true,
            access_keys: true,
            maximized: false,
            text: crate::theme::TextUnits::ONE,
        };
        let lay = trackbar::layout(&trackbar::TrackBar::new(13, 18), 4, 4, 71);
        let (mut a, mut b) = (Canvas::new(90, 40), Canvas::new(90, 40));
        draw_trackbar(&mut a, &p, &lay, true, false, Interaction::Idle);
        classic::trackbar::draw(&mut b, &p, &lay, true);
        assert!(a == b, "a style with no thumb part paints Classic's trackbar");
    }

    #[test]
    fn a_blue_trackbar_at_paint_scale_2_doubles_every_pixel() {
        let lay = trackbar::layout(&trackbar::TrackBar::new(13, 18), 4, 4, 71);
        let draw = |c: &mut Canvas, p: &crate::look::Paint| {
            draw_trackbar(c, p, &lay, true, false, Interaction::Hot);
        };
        assert!(
            crate::look::styled::fixture::blue_doubles_at_paint_scale_2(90, 40, draw),
            "a trackbar with its thumb Hot at s = 2 is its s = 1 pixels doubled"
        );
    }

    #[test]
    fn blues_upright_end_ticks_are_4_px() {
        let theme = theme_for(Interface::Blue);
        let lay = trackbar::layout_vertical_with(&trackbar::TrackBar::new(4, 3), 4, 4, 81, 22, 1);
        let mut c = Canvas::new(60, 100);
        c.fill_rect(c.bounds(), SENTINEL);
        draw_vertical_trackbar(&mut c, &theme.paint(), &lay, true, false, Interaction::Idle);
        let run =
            |y: i32, xs: std::ops::Range<i32>| xs.filter(|&x| c.get(x, y) == TICK.argb()).count();
        let (left, right) = (lay.bounds.x..lay.thumb.x, lay.thumb.right()..lay.bounds.right());
        for (i, len) in [(0, 4), (1, 3), (2, 4)] {
            let y = lay.ticks[i];
            assert_eq!(run(y, left.clone()), len, "tick {i}, left");
            assert_eq!(run(y, right.clone()), len, "tick {i}, right");
        }
        assert_eq!(TrackMarks::LOW.end_len, 3, "a horizontal end tick");
    }

    /// On a canvas of `n` device px each: 120 % of 150 % upright, as the speaker popup draws it, or
    /// 130 % flat, as the Sounds and Audio Devices sheet does.
    fn boosted(look: Interface, n: i32, flat: bool, enabled: bool) -> Canvas {
        let theme = theme_for(look);
        let look = theme.look.at_scale(n);
        let p = crate::look::Paint { s: 1, look: &look, ..theme.paint() };
        let (size, draw, lay): (_, fn(&mut Canvas, &_, &_, bool, bool, Interaction), _) = if flat {
            let tb = trackbar::TrackBar::new(26, 31).boosted(Some(20));
            ((140, 40), draw_trackbar, trackbar::layout(&tb, 4, 4, 130))
        } else {
            let tb = trackbar::TrackBar::new(24, 31).paged(4, 2).untick().boosted(Some(20));
            ((40, 150), draw_vertical_trackbar, trackbar::layout_vertical(&tb, 4, 4, 140))
        };
        let mut c = Canvas::with_scale(size.0, size.1, n);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        draw(&mut c, &p, &lay, enabled, false, Interaction::Idle);
        c
    }

    use crate::pins::fnv;

    #[test]
    fn a_boosted_volume_slider_is_shaded_past_100_in_every_look_at_scale_1_and_2() {
        for (flat, pin) in
            [(false, "look/boosted_volume_slider"), (true, "look/boosted_flat_volume_slider")]
        {
            let mut got = Vec::new();
            for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
                for n in [1, 2] {
                    let c = boosted(look, n, flat, true);
                    got.push((format!("{look:?} {n}"), fnv(&c)));
                    assert_ne!(
                        c,
                        boosted(look, n, flat, false),
                        "{look:?} x{n}, flat {flat}: greyed"
                    );
                }
            }
            crate::pins::check(pin, &got);
        }
    }
}
