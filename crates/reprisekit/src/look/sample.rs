//! The Appearance and Themes tabs' preview: sample windows drawn in the pending colour scheme.
//! A skinned look hands in its own frame painter ([`Frames`]); sample coordinates count from the
//! sunken box's inner top-left. The Appearance sample is laid out in 100% px grown by the theme's
//! [`TextUnits`]; bevels and caption buttons keep the theme's own sizes, and the scrollbar grows as
//! a small control does ([`Paint::small`]).

use crate::art::glyph::Glyph;
use crate::classic::frame::{Chrome, caption_buttons};
use crate::classic::widgets::{Arrow, DROP_W, draw_caption, draw_disabled_label};
use crate::look::styled;
use crate::look::widgets::{
    dialog_banded, draw_arrow_button, draw_button, draw_dialog_band, draw_field_frame,
    draw_menu_title_lit, draw_scrollbar,
};
use crate::paint::Paint;
use crate::pointer::Interaction;
use crate::raster::{Canvas, EdgeStyle, Rect};
use crate::style::{Part, State};
use crate::text::{Align, TextRenderer};
use crate::theme::{Color, TextUnits, Theme};
use crate::wallpapers::{self, Builtin};
use std::cell::RefCell;

pub type Frames<'a> = &'a dyn Fn(&mut Canvas, Rect, &str, bool, Chrome) -> Rect;

#[allow(clippy::too_many_arguments)]
pub fn draw_window(
    c: &mut Canvas,
    theme: &Theme,
    text: &TextRenderer,
    frame: Rect,
    title: &str,
    active: bool,
    menubar: bool,
    client: bool,
    frames: Option<Frames>,
) {
    let m = &theme.metrics;
    let p = &theme.paint();
    let (cs, s) = (p.cs, p.s);
    let px = theme.fonts.size_px;
    let u = |v: i32| theme.text.len(v) * s;
    let f = frame.scaled(s);
    let inner = match frames {
        Some(paint) => paint(c, f, title, active, Chrome::WINDOW),
        None => {
            c.fill_rect(f, cs.button_face);
            c.edge_t(f, EdgeStyle::WindowRaised, cs, s);
            let b = m.frame_width;
            let caption = Rect::new(f.x + b, f.y + b, f.width - 2 * b, m.caption_height);
            let [min, max, close] = caption_buttons(m, caption, 2 * s);
            let buttons = [
                (min, Glyph::Minimize),
                (max, Glyph::Maximize),
                (close, Glyph::Close),
            ];
            draw_caption(c, text, cs, caption, title, active, &buttons, px, s);
            let top = caption.bottom();
            Rect::new(caption.x, top, caption.width, f.bottom() - b - top)
        }
    };
    let mut y = inner.y;
    if menubar {
        let bar = Rect::new(inner.x, y, inner.width, u(19));
        c.fill_rect(bar, cs.menu);
        let row = |x: i32| Rect::new(x, bar.y + u(2), u(80), u(13));
        let (normal, disabled, selected) = (
            tr!("sample-normal"),
            tr!("sample-disabled"),
            tr!("sample-selected"),
        );
        let mut x = f.x + u(10);
        text.draw(c, row(x), &normal, false, cs.menu_text, Align::Left, px);
        x += text.measure(&normal, false, px) + u(12);
        draw_disabled_label(c, text, p, row(x), &disabled, Align::Left, px);
        x += text.measure(&disabled, false, px) + u(12);
        let w = text.measure(&selected, false, px) + u(2 * SELECTED_PAD);
        let lit = Rect::new(x - u(SELECTED_PAD), bar.y + u(1), w, u(17));
        let ink = draw_selected(c, p, lit);
        text.draw(c, row(x), &selected, false, ink, Align::Left, px);
        y = bar.bottom();
    }
    if client {
        let cl = Rect::new(inner.x, y, inner.width, inner.bottom() - y);
        c.fill_rect(cl, cs.window);
        draw_field_frame(c, p, cl, cs.window);
        let inner = cl.inset(2 * s);
        if p.look.style().is_some() {
            draw_sample_scrollbar(c, p, inner);
        } else {
            let look = p.small_look(c);
            let g = &p.small(&look);
            let w = DROP_W * g.s;
            let sb = Rect::new(inner.right() - w, inner.y, w, inner.height);
            c.fill_rect(sb, cs.button_face);
            let up = Rect::new(sb.x, sb.y, sb.width, w);
            let down = Rect::new(sb.x, sb.bottom() - w, sb.width, w);
            draw_arrow_button(c, g, up, Arrow::Up, true);
            draw_arrow_button(c, g, down, Arrow::Down, true);
        }
        let tr = Rect::new(inner.x + u(2), inner.y + u(2), inner.width, u(13));
        let label = tr!("sample-window-text");
        text.draw(c, tr, &label, true, cs.window_text, Align::Left, px);
    }
}

/// How far the menu bar's Selected highlight reaches past its text on each side, px at 100%.
const SELECTED_PAD: i32 = 6;

/// The highlight behind the menu bar's Selected item, drawn as the look lights a menu bar title;
/// the ink for its text.
fn draw_selected(c: &mut Canvas, p: &Paint, r: Rect) -> Color {
    if let Some(st) = p.look.style()
        && styled::menu::draw_title(st, c, r, State::Hot, p.s)
    {
        let lit = st.text_color(Part::MenuBarItem, State::Hot);
        return lit.unwrap_or(p.cs.menu_text);
    }
    draw_menu_title_lit(c, p, r);
    p.cs.hilight_text
}

fn draw_sample_scrollbar(c: &mut Canvas, p: &Paint, inner: Rect) {
    let w = p.small_k() * p.look.controls_at_100().scroll * p.s;
    let sb = Rect::new(inner.right() - w, inner.y, w, inner.height);
    let track = (sb.height - 2 * w).max(0) as usize;
    draw_scrollbar(c, p, sb, 0, w as usize, track, None);
}

/// The least gap between the message box's client area and its text, px: Classic's at 100%.
const TEXT_GAP: i32 = 3;

/// Under a look with a button band, the sample's band starts this far under where OK would sit
/// without one.
const BAND_GAP: i32 = 1;
/// How far the sample's band starts over OK: shallower than a dialog's, so the box grows little
/// and still clears the Active Window's text.
const BAND_OVER_OK: i32 = 3;

/// The sample's message box: a 3 px frame with a caption and X, the text and a plain OK. With
/// `frames` the frame is the look's, and the text keeps at least [`TEXT_GAP`] inside its client
/// area. The box grows by however much taller its frame's top is than Classic's 21 px at 100% text, so
/// the text and OK keep their place under the caption. OK sits 12 px under the caption, or under
/// the text's ink where that reaches further, the box growing to match, and stays centred in a
/// box widened for its title. Under a look with a button band OK sits on the band, which starts
/// [`BAND_GAP`] under where OK would be, and the box grows to hold it.
pub fn draw_message_box(
    c: &mut Canvas,
    theme: &Theme,
    text: &TextRenderer,
    frame: Rect,
    frames: Option<Frames>,
) {
    let p = &theme.paint();
    let (cs, s) = (p.cs, p.s);
    let px = theme.fonts.size_px;
    let m = &theme.metrics;
    let f = frame.scaled(s);
    let f = Rect::new(f.x, f.y, f.width, f.height + message_growth(theme, text));
    let client = match frames {
        Some(paint) => paint(c, f, &message_title(), true, Chrome::DIALOG),
        None => {
            c.fill_rect(f, cs.button_face);
            c.edge_t(f, EdgeStyle::WindowRaised, cs, s);
            let b = m.dialog_frame_width;
            let caption = Rect::new(f.x + b, f.y + b, f.width - 2 * b, m.caption_height);
            let close = caption_buttons(m, caption, 2 * s)[2];
            let buttons = [(close, Glyph::Close)];
            draw_caption(
                c,
                text,
                cs,
                caption,
                &message_title(),
                true,
                &buttons,
                px,
                s,
            );
            let top = caption.bottom();
            Rect::new(caption.x, top, caption.width, f.bottom() - b - top)
        }
    };
    let banded = dialog_banded(p);
    let (body, ok) = message_parts(text, theme.text, px, s, f.x, client.y, banded);
    draw_dialog_band(c, p, client, ok.y - theme.text.len(BAND_OVER_OK) * s);
    let body = Rect {
        x: body.x.max(client.x + TEXT_GAP * s),
        ..body
    };
    let wider = f.width - theme.text.len(MESSAGE_W) * s;
    let ok = Rect {
        x: ok.x + wider / 2,
        ..ok
    };
    text.draw(c, body, &message(), false, cs.button_text, Align::Left, px);
    draw_button(
        c,
        text,
        p,
        ok,
        &tr!("ok"),
        false,
        Interaction::Idle,
        true,
        false,
        px,
    );
}

/// The message box's text row and OK button, device px, in a box whose left edge is `x` and
/// whose caption ends at `top`: the row a line of the font tall (13 px at least), OK [`OK_X`] in
/// and 12 px down or under the text's ink, `banded` on a band under it. The px are 100% px grown
/// by `u`.
fn message_parts(
    text: &TextRenderer,
    u: TextUnits,
    px: u32,
    s: i32,
    x: i32,
    top: i32,
    banded: bool,
) -> (Rect, Rect) {
    let u = |v: i32| u.len(v) * s;
    let line = text
        .line(Rect::new(0, 0, 0, 0), false, px)
        .map_or(0, |(_, h)| h);
    let body = Rect::new(x + u(6), top + u(3), u(201), line.max(u(13)));
    let ink = text.ink_box(body, &message(), false, px, 1);
    let ok_y = (top + u(12)).max(ink.bottom());
    let ok_y = match banded {
        true => ok_y + u(BAND_GAP) + u(BAND_OVER_OK),
        false => ok_y,
    };
    (body, Rect::new(x + u(OK_X), ok_y, u(72), u(24)))
}

/// How much taller than its frame the message box draws, device px: its caption's growth past
/// Classic's 21 px frame top and OK's move under the text, both against their place at 100% px
/// grown by the text size. Negative where the caption grew less than the text.
fn message_growth(theme: &Theme, text: &TextRenderer) -> i32 {
    let (m, s, u) = (&theme.metrics, theme.scale.max(1), theme.text);
    let banded = dialog_banded(&theme.paint());
    let caption = m.dialog_frame_width + m.caption_height - u.len(21) * s;
    let ok = message_parts(text, u, theme.fonts.size_px, s, 0, 0, banded)
        .1
        .y
        - u.len(12) * s;
    caption + ok
}

fn message() -> String {
    tr!("sample-message")
}
pub fn message_title() -> String {
    tr!("sample-message-title")
}
/// The message box's width at 100% text, and OK's left edge in it.
const MESSAGE_W: i32 = 207;
const OK_X: i32 = 67;

pub const APPEARANCE_SIZE: (i32, i32) = (346, 184);
pub const THEMES_SIZE: (i32, i32) = (346, 218);

/// The Appearance sample at `size` (logical px, no lower than its grown [`APPEARANCE_SIZE`]), its
/// message box no narrower than `message_w`: the width at which `frames` show the box's title
/// whole, 0 for Classic's. Narrower than that size, the two windows narrow with it, down to the
/// width that keeps the message box whole. The windows lie on `desktop` drawn to the sample's
/// size, else on the theme's desktop colour.
pub fn draw_appearance(
    theme: &Theme,
    text: &TextRenderer,
    frames: Option<Frames>,
    size: (i32, i32),
    message_w: i32,
    desktop: Option<Builtin>,
) -> Canvas {
    let (s, u) = (theme.scale.max(1), theme.text);
    let least = (u.len(APPEARANCE_SIZE.0), u.len(APPEARANCE_SIZE.1));
    let grown = |r: Rect, dw: i32, dh: i32| {
        let r = u.rect(r);
        Rect::new(r.x, r.y, r.width + dw, r.height + dh)
    };
    let message = grown(Rect::new(28, 110, MESSAGE_W, 63), 0, 0);
    let message = Rect {
        width: message.width.max(message_w),
        ..message
    };
    let narrowest = least.0.min(message.right() + u.len(8));
    let (w, h) = (size.0.max(narrowest), size.1.max(least.1));
    let (dw, dh) = (w - least.0, h - least.1);
    let (cw, ch) = ((w * s) as u32, (h * s) as u32);
    let mut c = match desktop {
        Some(b) => desktop_picture(b, cw, ch),
        None => {
            let mut c = Canvas::new(cw, ch);
            c.fill_rect(c.bounds(), theme.colors.background);
            c
        }
    };
    // The message box rises where it would run within 6 px of the bottom.
    let message_h = message.height + (message_growth(theme, text) + s - 1) / s;
    draw_window(
        &mut c,
        theme,
        text,
        grown(Rect::new(16, 8, 305, 139), dw, dh),
        &tr!("sample-inactive-window"),
        false,
        false,
        false,
        frames,
    );
    draw_window(
        &mut c,
        theme,
        text,
        grown(Rect::new(20, 31, 323, 121), dw, dh),
        &tr!("sample-active-window"),
        true,
        true,
        true,
        frames,
    );
    let message = Rect {
        y: (message.y + dh).min(h - u.len(6) - message_h),
        ..message
    };
    draw_message_box(&mut c, theme, text, message, frames);
    c
}

/// `b` drawn `w` x `h` device px. A wallpaper takes tens of ms to draw and the sample redraws on
/// every pick, so the last two (the light and dark faces) are kept.
fn desktop_picture(b: Builtin, w: u32, h: u32) -> Canvas {
    type Kept = (Builtin, u32, u32);
    thread_local! {
        static KEPT: RefCell<Vec<(Kept, Canvas)>> = const { RefCell::new(Vec::new()) };
    }
    KEPT.with_borrow_mut(|kept| {
        let key = (b, w, h);
        let at = match kept.iter().position(|(k, _)| *k == key) {
            Some(at) => at,
            None => {
                kept.truncate(1);
                kept.push((key, wallpapers::render(b, w, h, wallpapers::SEED)));
                kept.len() - 1
            }
        };
        let hit = kept.remove(at);
        kept.insert(0, hit);
        kept[0].1.clone()
    })
}

pub fn draw_themes(
    theme: &Theme,
    text: &TextRenderer,
    icon: Option<&Canvas>,
    frames: Option<Frames>,
) -> Canvas {
    let s = theme.scale.max(1);
    let (w, h) = THEMES_SIZE;
    let mut c = Canvas::new((w * s) as u32, (h * s) as u32);
    c.fill_rect(c.bounds(), theme.colors.background);
    draw_window(
        &mut c,
        theme,
        text,
        Rect::new(22, 31, 231, 113),
        &tr!("sample-active-window"),
        true,
        true,
        true,
        frames,
    );
    if let Some(ic) = icon {
        c.blit_over(294 * s, 178 * s, ic);
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classic::widgets::caption_ramp;
    use crate::theme::FontConfig;

    #[test]
    fn appearance_sample_puts_the_windows_on_their_pixels() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let c = draw_appearance(&theme, &text, None, APPEARANCE_SIZE, 0, None);
        assert_eq!(c.get(5, 5), cs.background.argb());
        assert_eq!(c.get(17, 9), cs.button_hilight.argb());
        assert_eq!(c.get(20, 16), cs.inactive_title.argb());
        assert_eq!(c.get(24, 38), cs.active_title.argb());
        assert_eq!(c.get(321, 37), cs.button_hilight.argb());
        assert_eq!(c.get(342, 36), cs.button_dk_shadow.argb());
        assert_eq!(c.get(100, 56), cs.menu.argb());
        assert_eq!(c.get(26, 74), cs.window.argb());
        assert_eq!(c.get(328, 80), cs.button_text.argb());
        assert_eq!(c.get(328, 106), cs.button_face.argb());
        assert_eq!(c.get(31, 116), cs.active_title.argb());
        let below = message_parts(&text, theme.text, theme.fonts.size_px, 1, 0, 0, false)
            .1
            .y
            - 12;
        assert_eq!(below, 5, "Tahoma's g reaches 17 px under the caption");
        assert_eq!(c.get(95, 143 + below), cs.button_hilight.argb());
        assert_eq!(c.get(166, 166 + below), cs.button_dk_shadow.argb());
    }

    #[test]
    fn a_narrower_appearance_sample_narrows_its_windows_to_fit() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let c = draw_appearance(&theme, &text, None, (330, APPEARANCE_SIZE.1), 0, None);
        assert_eq!(c.width, 330);
        assert_eq!(
            c.get(326, 36),
            cs.button_dk_shadow.argb(),
            "the active window's right edge sits 4 px inside the sample"
        );
        assert_eq!(c.get(328, 36), cs.background.argb());
        let least = draw_appearance(&theme, &text, None, (100, APPEARANCE_SIZE.1), 0, None);
        assert_eq!(least.width, 243, "the message box stays whole");
    }

    #[test]
    fn the_menu_bars_selected_item_is_lit_as_the_looks_menu_bar_title() {
        use crate::interface::Interface;
        use crate::interfaces::theme_for;
        let text = TextRenderer::load(&FontConfig::default());
        let onyx_black = crate::glass::Settings {
            style: crate::glass::Style::Onyx,
            contrast: Some(crate::glass::contrast::Contrast::Black),
            ..Default::default()
        };
        let onyx_black =
            crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &onyx_black);
        for (name, theme) in [
            ("classic", Theme::default()),
            ("blue", theme_for(Interface::Blue)),
            ("glass", theme_for(Interface::Glass)),
            ("onyx high contrast", onyx_black),
        ] {
            let cs = &theme.colors;
            let ink = match name {
                "glass" => cs.menu_text,
                _ => cs.hilight_text,
            };
            let c = draw_appearance(&theme, &text, None, APPEARANCE_SIZE, 0, None);
            let bar = (40..100)
                .find(|&y| (60..100).all(|x| c.get(x, y) == cs.menu.argb()))
                .expect("the menu bar");
            // The highlight's top row runs over the bar, above the text.
            let lit = |x: i32| c.get(x, bar + 1) != cs.menu.argb();
            let first = (60..c.width as i32)
                .find(|&x| lit(x))
                .unwrap_or_else(|| panic!("{name}: no highlight on the menu bar"));
            let last = (first..c.width as i32)
                .take_while(|&x| lit(x))
                .last()
                .unwrap();
            assert!(first > 100, "{name}: only Selected is lit, from x {first}");
            assert!(last - first > 40, "{name}: the highlight spans the word");
            if name == "onyx high contrast" {
                let mid = c.get((first + last) / 2, bar + 1);
                assert_eq!(
                    mid,
                    cs.hilight.argb(),
                    "{name}: the highlight is the scheme's"
                );
            }
            let inked = (first..=last).any(|x| (bar..bar + 19).any(|y| c.get(x, y) == ink.argb()));
            assert!(inked, "{name}: Selected is inked in {ink:?}");
        }
    }

    #[test]
    fn the_message_boxs_ok_sits_under_its_text_at_every_text_size() {
        let text = TextRenderer::load(&FontConfig::default());
        for pct in [100, 125, 150, 200] {
            for s in [1, 2] {
                let theme = Theme::default().with_text_size(pct).scaled(s);
                let px = theme.fonts.size_px;
                let (body, ok) = message_parts(&text, theme.text, px, s, 0, 0, false);
                let ink = text.ink_box(body, &message(), false, px, 1);
                assert!(
                    ink.bottom() <= ok.y,
                    "{pct}% @{s}: ink to {}, OK from {}",
                    ink.bottom(),
                    ok.y
                );
                assert!(ok.y >= 12 * s, "{pct}% @{s}");
            }
        }
    }

    /// Inside a frame thicker than Classic's the message text keeps 3 px inside the client area,
    /// and the box takes the width its title asks for.
    #[test]
    fn the_message_text_keeps_inside_a_thick_frames_client_area() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let face = theme.colors.button_face.argb();
        let boxes = std::cell::RefCell::new(Vec::new());
        let frames = |c: &mut Canvas, f: Rect, title: &str, _: bool, _: Chrome| {
            c.fill_rect(f, theme.colors.button_face);
            boxes.borrow_mut().push((title.to_string(), f));
            Rect::new(f.x + 8, f.y + 30, f.width - 16, f.height - 38)
        };
        let c = draw_appearance(&theme, &text, Some(&frames), APPEARANCE_SIZE, 260, None);
        let f = boxes
            .borrow()
            .iter()
            .find(|(t, _)| t == &message_title())
            .map(|b| b.1)
            .expect("the message box's frame");
        assert_eq!((f.x, f.width), (28, 260), "the box takes its title's width");
        let row = f.y + 33..f.y + 46;
        let ink = (f.x..f.right()).find(|&x| row.clone().any(|y| c.get(x, y) != face));
        assert!(
            ink.is_some_and(|x| x >= f.x + 8 + TEXT_GAP),
            "the text starts 3 px inside the client, at {ink:?}"
        );
    }

    #[test]
    fn at_200_percent_the_sample_shows_both_titles_and_the_whole_message_box() {
        let text = TextRenderer::load(&FontConfig::default());
        for s in [1, 2] {
            let theme = Theme::default().with_text_size(200).scaled(s);
            let cs = &theme.colors;
            let c = draw_appearance(&theme, &text, None, APPEARANCE_SIZE, 0, None);
            let (_, h) = c.device_size();
            let u = theme.text;
            let caption_x = u.len(16) * s + theme.metrics.frame_width;
            let titled = (0..u.len(31) * s)
                .filter(|&y| c.get(caption_x, y) == cs.inactive_title.argb())
                .count() as i32;
            assert_eq!(
                titled, theme.metrics.caption_height,
                "@{s}: the inactive caption shows whole"
            );
            let ok_right = (u.len(28) + u.len(67) + u.len(72) - 1) * s - 1;
            let ok_bottom = (0..h as i32)
                .rev()
                .find(|&y| c.get(ok_right, y) == cs.button_dk_shadow.argb());
            assert!(
                ok_bottom.is_some_and(|y| y < h as i32 - 6 * s),
                "@{s}: OK ends inside the sample, at {ok_bottom:?} of {h}"
            );
        }
    }

    #[test]
    fn a_blue_sample_draws_the_looks_scrollbar() {
        use crate::interface::Interface;
        use crate::interfaces::theme_for;
        use crate::look::draw_sample;
        let theme = theme_for(Interface::Blue);
        let text = TextRenderer::load(&FontConfig::default());
        let p = theme.paint();
        for (themes, sb) in [
            (true, Rect::new(230, 82, 17, 56)),
            (false, Rect::new(320, 82, 17, 64)),
        ] {
            let c = draw_sample(themes, &theme, 1, &text, None);
            let (w, h) = c.device_size();
            let mut want = Canvas::new(w, h);
            let track = (sb.height - 34) as usize;
            draw_scrollbar(&mut want, &p, sb, 0, 17, track, None);
            for y in sb.y..sb.bottom() {
                for x in sb.x..sb.right() {
                    assert_eq!(c.get(x, y), want.get(x, y), "themes {themes}: ({x}, {y})");
                }
            }
            let mid = sb.x + 8;
            let art = |part, x, y| {
                crate::look::styled::fixture::blue_pixel(part, crate::style::State::Normal, x, y)
            };
            use crate::style::Part::{ScrollThumbV, ScrollTrackV};
            assert_eq!(
                c.get(mid, sb.y + 33),
                art(ScrollThumbV, 8, 21),
                "the thumb's base line"
            );
            assert_eq!(
                c.get(mid, sb.y + 34),
                art(ScrollTrackV, 8, 0),
                "the track's middle"
            );
            let edge = art(ScrollTrackV, 0, 0);
            assert!(
                (sb.y..sb.bottom()).all(|y| c.get(sb.x, y) == edge),
                "the bar's left edge is the track's edge all the way down"
            );
        }
    }

    #[test]
    fn long_sample_title_stops_where_the_caption_ramp_ends() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let mut c = Canvas::new(240, 60);
        let frame = Rect::new(0, 0, 231, 60);
        draw_window(
            &mut c,
            &theme,
            &text,
            frame,
            &"W".repeat(40),
            true,
            false,
            false,
            None,
        );
        let caption = Rect::new(4, 4, 223, 18);
        let buttons = caption_buttons(&theme.metrics, caption, 2);
        let ramp_end = caption.x + caption_ramp(caption.width, 3, 1);
        assert_eq!(ramp_end, 175);
        for x in ramp_end..caption.right() {
            for y in caption.y..caption.bottom() {
                if buttons.iter().any(|b| b.contains(x, y)) {
                    continue;
                }
                assert_ne!(
                    c.get(x, y),
                    cs.title_text.argb(),
                    "no title ink at ({x}, {y})"
                );
            }
        }
    }

    #[test]
    fn scaled_sample_caption_is_the_scaled_caption_height() {
        let theme = Theme::default().scaled(2);
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let c = draw_appearance(&theme, &text, None, APPEARANCE_SIZE, 0, None);
        assert_eq!(c.get(48, 70), cs.active_title.argb());
        assert_eq!(c.get(48, 105), cs.active_title.argb());
        assert_eq!(c.get(48, 106), cs.menu.argb());
    }

    /// Under Glass the message box holds OK on a band under a rule, its text on the window
    /// colour above, the box grown to hold it; Classic and Blue keep one face.
    #[test]
    fn under_glass_the_message_boxs_ok_sits_on_a_band() {
        use crate::glass::{Mode, Settings};
        use crate::interface::Interface;
        use crate::interfaces::{theme_for, theme_with};
        let dark = Settings {
            mode: Mode::Dark,
            ..Settings::default()
        };
        let themes = [
            ("glass", theme_for(Interface::Glass)),
            (
                "glass dark",
                theme_with(Interface::Glass, Default::default(), false, &dark),
            ),
            ("classic", Theme::default()),
            ("blue", theme_for(Interface::Blue)),
        ];
        let mut got = Vec::new();
        for (name, theme) in themes {
            let banded = dialog_banded(&theme.paint());
            assert_eq!(banded, name.starts_with("glass"), "{name}");
            for s in [1, 2] {
                let theme = theme.scaled(s);
                let (cs, px) = (&theme.colors, theme.fonts.size_px);
                let text = TextRenderer::load(&theme.fonts);
                let face = cs.button_face;
                let frame = |c: &mut Canvas, r: Rect, _: &str, _: bool, _: Chrome| {
                    c.fill_rect(r, face);
                    Rect::new(
                        r.x + 3 * s,
                        r.y + 21 * s,
                        r.width - 6 * s,
                        r.height - 24 * s,
                    )
                };
                let h = 63 * s + message_growth(&theme, &text);
                let mut c = Canvas::new((MESSAGE_W * s) as u32, h as u32);
                draw_message_box(
                    &mut c,
                    &theme,
                    &text,
                    Rect::new(0, 0, MESSAGE_W, 63),
                    Some(&frame),
                );
                got.push((format!("{name} {s}"), crate::pins::hash(&c)));
                let (body, ok) = message_parts(&text, theme.text, px, s, 0, 21 * s, banded);
                let rule = ok.y - theme.text.len(BAND_OVER_OK) * s;
                let at = |y: i32| c.get(4 * s, y);
                let tag = format!("{name} {s}");
                assert_eq!(at(ok.y), face.argb(), "{tag}: OK's row");
                assert_eq!(at(h - 3 * s - 1), face.argb(), "{tag}: the client's foot");
                match theme.look.style().and_then(|st| st.dialog_band) {
                    Some(ink) => {
                        let text_ink = text.ink_box(body, &message(), false, px, 1);
                        assert!(text_ink.bottom() < rule, "{tag}: the text over the rule");
                        assert_eq!(at(21 * s), cs.window.argb(), "{tag}: the content");
                        assert_eq!(at(rule - 1), cs.window.argb(), "{tag}: the content's foot");
                        assert_eq!(at(rule), ink.argb(), "{tag}: the rule");
                        assert_eq!(at(rule + s), face.argb(), "{tag}: the band");
                        assert!(ok.bottom() < h - 3 * s, "{tag}: OK on the band");
                    }
                    None => {
                        assert_eq!(at(21 * s), face.argb(), "{tag}: one face");
                    }
                }
            }
        }
        crate::pins::check("look/sample_message_band", &got);
    }
}
