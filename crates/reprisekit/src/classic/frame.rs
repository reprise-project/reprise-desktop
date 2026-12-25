//! The frame drawn in the Classic look, over the shape and hit test of `crate::frame`.

use crate::art::glyph::Glyph as MenuGlyph;
use crate::classic::widgets::{
    CAPTION_RAMP_START, caption_colors, draw_caption, draw_caption_button, window_caption_ramp,
};
use crate::icon;
use crate::raster::{Canvas, EdgeStyle, Rect};
use crate::text::{Align, TextRenderer};
use crate::theme::Theme;

pub use crate::frame::{
    ButtonSet, CaptionButton, Chrome, Edges, FrameGeometry, FrameHit, FrameState, Glow, ICON_AREA,
    caption_buttons, frame_canvas_size,
};

pub const HUNG_VEIL: crate::frame::Veil = crate::frame::Veil::HALF_WHITE;

fn caption_glyph(kind: CaptionButton, restore: bool) -> MenuGlyph {
    match (kind, restore) {
        (CaptionButton::Minimize, _) => MenuGlyph::Minimize,
        (CaptionButton::Maximize, false) => MenuGlyph::Maximize,
        (CaptionButton::Maximize, true) => MenuGlyph::Restore,
        (CaptionButton::Close, _) => MenuGlyph::Close,
    }
}

/// The client rectangle is left transparent, so the client surface shows through; a `translated`
/// geometry paints one strip of the frame.
pub fn draw_frame(
    canvas: &mut Canvas,
    theme: &Theme,
    text: &TextRenderer,
    geom: &FrameGeometry,
    state: &FrameState,
) {
    let cs = &theme.colors;
    let s = theme.scale.max(1);
    let size = theme.fonts.size_px;
    let icon_px = theme.icon_size();
    let (w, h) = geom.total;
    let all = Rect::new(geom.origin.0, geom.origin.1, w, h);
    canvas.fill_rect(all, cs.button_face);
    if geom.frame > 0 {
        canvas.edge_t(all, EdgeStyle::WindowRaised, cs, s);
    }
    // A border strip is done here: the caption, its text and buttons would only be clipped away.
    if geom.caption.intersect(&canvas.bounds()).is_empty() {
        punch_client_hole(canvas, geom);
        return;
    }
    if !geom.chrome.icon {
        draw_dialog_caption(canvas, theme, text, geom, state);
        punch_client_hole(canvas, geom);
        return;
    }
    let (left, right, ink) = caption_colors(cs, state.active);
    canvas.fill_rect(geom.caption, right);
    canvas.hgradient_stepped(window_caption_ramp(geom.caption, geom.buttons[0].x, s), left, right);
    canvas.fill_rect(
        Rect::new(geom.caption.x, geom.caption.y, CAPTION_RAMP_START * s, geom.caption.height),
        left,
    );

    if state.tabbed {
        draw_buttons(canvas, cs, geom, state, s);
        punch_client_hole(canvas, geom);
        return;
    }

    let fallback;
    let grounded;
    let icon = match state.icon {
        Some(icon) => {
            grounded = icon::on_ground(icon, left, ink, s);
            &*grounded
        }
        None => {
            fallback = icon::fallback(theme, icon_px);
            &fallback
        }
    };
    let icon_y = geom.caption.y + (geom.caption.height - icon.height as i32) / 2;
    canvas.blit_canvas(geom.caption.x + 2 * s, icon_y, icon);

    let room = title_rect(geom, s, theme.metrics.icon_grow);
    let title = text.ellipsize(state.title, room.width, true, size);
    text.pinned(title.lang).draw(canvas, room, &title.text, true, ink, Align::Left, size);

    draw_buttons(canvas, cs, geom, state, s);
    punch_client_hole(canvas, geom);
}

/// `grow` is how many px the caption icon is past its 100% size.
pub(crate) fn title_rect(geom: &FrameGeometry, s: i32, grow: i32) -> Rect {
    let title_x = geom.caption.x + (4 + ICON_AREA) * s + grow;
    Rect::new(
        title_x,
        geom.caption.y,
        (geom.buttons[0].x - 2 * s - title_x).max(0),
        geom.caption.height,
    )
}

fn draw_buttons(
    canvas: &mut Canvas,
    cs: &crate::theme::ColorScheme,
    geom: &FrameGeometry,
    state: &FrameState,
    s: i32,
) {
    for (kind, b) in CaptionButton::ALL.into_iter().zip(geom.buttons) {
        if !geom.chrome.buttons.has(kind) {
            continue;
        }
        let pressed = state.pressed == Some(kind);
        let glyph = caption_glyph(kind, state.maximized);
        draw_caption_button(canvas, cs, b, glyph, pressed, s);
    }
}

/// A caption without an icon, for the compositor's own dialogs.
fn draw_dialog_caption(
    canvas: &mut Canvas,
    theme: &Theme,
    text: &TextRenderer,
    geom: &FrameGeometry,
    state: &FrameState,
) {
    let cs = &theme.colors;
    let s = theme.scale.max(1);
    let close = geom.chrome.buttons.has(CaptionButton::Close);
    let buttons: Vec<(Rect, MenuGlyph)> = close
        .then_some((geom.buttons[2], MenuGlyph::Close))
        .into_iter()
        .chain(geom.chrome.help.then_some((geom.help_box(), MenuGlyph::Help)))
        .collect();
    draw_caption(
        canvas,
        text,
        cs,
        geom.caption,
        state.title,
        state.active,
        &buttons,
        theme.fonts.size_px,
        s,
    );
    if close && state.pressed == Some(CaptionButton::Close) {
        draw_caption_button(canvas, cs, geom.buttons[2], MenuGlyph::Close, true, s);
    }
}

/// The canvas can be smaller than the frame; `clear_rect` cuts to it.
fn punch_client_hole(canvas: &mut Canvas, geom: &FrameGeometry) {
    canvas.clear_rect(geom.client);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raster::Canvas;
    use crate::text::TextRenderer;
    use crate::theme::Color;
    use crate::theme::{FontConfig, Theme};

    #[test]
    fn a_dark_caption_icon_reads_on_the_active_caption() {
        use crate::icon::testing::{
            GLYPH_GREY, READABLE_ICON_PIXELS, dark_glyph, dark_knob, readable_pixels,
        };
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let g = FrameGeometry::layout(&theme.metrics, 200, 100, false, Chrome::WINDOW);
        let draw = |icon: &Canvas| {
            let mut c = Canvas::new(g.total.0 as u32, g.total.1 as u32);
            let st = FrameState { icon: Some(icon), ..state("", true) };
            draw_frame(&mut c, &theme, &text, &g, &st);
            c
        };
        let ground = draw(&Canvas::new(16, 16));
        let mut two_heads = Canvas::new(16, 16);
        for r in [
            Rect::new(3, 2, 4, 4),
            Rect::new(1, 7, 8, 6),
            Rect::new(10, 3, 4, 4),
            Rect::new(9, 8, 7, 5),
        ] {
            two_heads.fill_rect(r, GLYPH_GREY);
        }
        for (name, icon) in [
            ("a flat grey glyph", two_heads),
            ("a dark grey square", dark_glyph(16, 1)),
            ("a shaded dark knob", dark_knob()),
        ] {
            let n = readable_pixels(&ground, &draw(&icon));
            assert!(
                n >= READABLE_ICON_PIXELS,
                "{name}: at least {READABLE_ICON_PIXELS} pixels read on the caption, got {n}"
            );
        }
    }

    fn state(title: &str, active: bool) -> FrameState<'_> {
        FrameState {
            title,
            active,
            maximized: false,
            pressed: None,
            glow: Glow::lit(None),
            icon: None,
            tabbed: false,
        }
    }

    #[test]
    fn frames_pin_at_scale_1_and_2() {
        let held = FrameState { pressed: Some(CaptionButton::Close), ..state("Test", true) };
        let maximized = FrameState { maximized: true, ..state("Test", true) };
        let mut got = Vec::new();
        for (name, width, chrome, st) in [
            ("window", 200, Chrome::WINDOW, state("Test", true)),
            ("window, inactive", 200, Chrome::WINDOW, state("Test", false)),
            ("window, close held", 200, Chrome::WINDOW, held),
            ("window, maximized", 1000, Chrome::WINDOW, maximized),
            ("dialog", 200, Chrome::DIALOG, state("Test", true)),
            ("dialog with help", 200, Chrome::HELP_DIALOG, state("Test", true)),
        ] {
            for s in [1, 2] {
                let theme = Theme::default().scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let (w, h) = (width * s, 100 * s);
                let g = FrameGeometry::layout(&theme.metrics, w, h, st.maximized, chrome);
                let mut c = Canvas::new(g.total.0 as u32, g.total.1 as u32);
                draw_frame(&mut c, &theme, &text, &g, &st);
                got.push((format!("{name} {s}"), crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("classic/frame", &got);
    }

    #[test]
    fn the_caption_icon_grows_centred_with_the_title_past_it_at_every_text_size() {
        let text = TextRenderer::load(&FontConfig::default());
        let mark = Color::rgb(255, 0, 255);
        for (pct, side) in [(100, 16), (125, 19), (150, 23), (200, 29)] {
            for s in [1, 2] {
                let theme = Theme::default().with_text_size(pct).scaled(s);
                let px = side * s;
                assert_eq!(theme.icon_size(), px, "{pct}% @{s}");
                let mut icon = Canvas::new(px as u32, px as u32);
                icon.fill_rect(icon.bounds(), mark);
                let g = FrameGeometry::layout(&theme.metrics, 200, 100, false, Chrome::WINDOW);
                let mut c = Canvas::new(g.total.0 as u32, g.total.1 as u32);
                let st = FrameState { icon: Some(&icon), ..state("Test", true) };
                draw_frame(&mut c, &theme, &text, &g, &st);
                let cap = g.caption;
                let rows: Vec<i32> = (cap.y..cap.bottom())
                    .filter(|&y| c.get(cap.x + 2 * s, y) == mark.argb())
                    .collect();
                let (top, bottom) = (rows[0] - cap.y, cap.bottom() - 1 - rows[rows.len() - 1]);
                assert_eq!(rows.len() as i32, px, "{pct}% @{s}");
                assert_eq!(top, (cap.height - px) / 2, "{pct}% @{s}: gap above");
                assert!(top >= s, "{pct}% @{s}: the icon keeps off the caption's edge");
                assert!(bottom - top <= 1, "{pct}% @{s}: {top} above, {bottom} below");
                let icon_right = cap.x + 2 * s + px;
                let room = title_rect(&g, s, theme.metrics.icon_grow);
                assert_eq!(room.x, icon_right + 6 * s, "{pct}% @{s}: the title's gap");
            }
        }
    }

    #[test]
    fn a_title_longer_than_the_caption_ends_in_dots_before_the_buttons() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let long = "A title far too long for so narrow a window";
        for chrome in [Chrome::WINDOW, Chrome::DIALOG] {
            let g = FrameGeometry::layout(&theme.metrics, 160, 40, false, chrome);
            let draw = |title: &str| {
                let mut c = Canvas::new(g.total.0 as u32, g.total.1 as u32);
                let st = state(title, true);
                draw_frame(&mut c, &theme, &text, &g, &st);
                c
            };
            let whole = draw(long);
            assert!(
                (1..long.len()).any(|n| draw(&format!("{}...", long[..n].trim_end())) == whole),
                "{chrome:?}: the long title draws as its start and three dots"
            );
        }
    }

    #[test]
    fn a_help_dialog_or_prompt_frame_is_the_dialog_frame() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        for (chrome, w, h, title) in [
            (Chrome::HELP_DIALOG, 390, 440, "Open With"),
            (Chrome::PROMPT, 413, 117, "Confirm File Delete"),
        ] {
            let g = FrameGeometry::layout(&theme.metrics, w, h, false, chrome);
            for active in [true, false] {
                let st = state(title, active);
                let mut c = Canvas::new(g.total.0 as u32, g.total.1 as u32);
                draw_frame(&mut c, &theme, &text, &g, &st);
                let mut dlg = Canvas::new(g.total.0 as u32, g.total.1 as u32);
                let idle = crate::pointer::Interaction::Idle;
                crate::look::draw_dialog_frame(&mut dlg, &theme, &text, &g, &st, idle);
                for y in 0..g.total.1 {
                    for x in 0..g.total.0 {
                        let want = if g.client.contains(x, y) { 0 } else { dlg.get(x, y) };
                        assert_eq!(c.get(x, y), want, "{title} ({x}, {y}), active {active}");
                    }
                }
            }
        }
    }

    #[test]
    fn strips_are_crops_of_the_whole_frame() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let st = FrameState { pressed: Some(CaptionButton::Close), ..state("Strips", true) };
        for (maximized, chrome) in [
            (false, Chrome::WINDOW),
            (false, Chrome::DIALOG),
            (false, Chrome::HELP_DIALOG),
            (false, Chrome::PROMPT),
            (true, Chrome::WINDOW),
        ] {
            let g = FrameGeometry::layout(&theme.metrics, 200, 100, maximized, chrome);
            let mut whole = Canvas::new(g.total.0 as u32, g.total.1 as u32);
            draw_frame(&mut whole, &theme, &text, &g, &st);
            let strips = g.strips();
            let mut covered = 0;
            for r in strips {
                if r.is_empty() {
                    continue;
                }
                covered += r.width * r.height;
                let mut c = Canvas::new(r.width as u32, r.height as u32);
                draw_frame(&mut c, &theme, &text, &g.translated(r.x, r.y), &st);
                for y in 0..r.height {
                    for x in 0..r.width {
                        assert_eq!(
                            c.get(x, y),
                            whole.get(r.x + x, r.y + y),
                            "strip {r:?} at ({x}, {y}), maximized {maximized}"
                        );
                    }
                }
            }
            assert_eq!(covered, g.total.0 * g.total.1 - g.client.width * g.client.height);
        }
    }

    #[test]
    fn high_contrast_captions_run_from_the_caption_colour_to_the_gradient() {
        crate::pins::fonts();
        let mut got = Vec::new();
        for name in ["High Contrast Black", "High Contrast White"] {
            for active in [true, false] {
                for s in [1, 2] {
                    let theme =
                        Theme { colors: crate::schemes::scheme(name).unwrap(), ..Theme::default() }
                            .scaled(s);
                    let text = TextRenderer::load(&theme.fonts);
                    let g = FrameGeometry::layout(&theme.metrics, 200, 100, false, Chrome::WINDOW);
                    let mut c = Canvas::new(g.total.0 as u32, g.total.1 as u32);
                    let st = state("Test", active);
                    draw_frame(&mut c, &theme, &text, &g, &st);
                    let (left, right, _) = caption_colors(&theme.colors, active);
                    let (y, end) = (g.caption.y, g.buttons[0].x - 2 * s);
                    let ramp = window_caption_ramp(g.caption, g.buttons[0].x, s);
                    let what = format!("{name} active={active} @{s}");
                    assert_eq!(c.get(ramp.x, y), left.argb(), "{what}: starts");
                    if left == right {
                        assert_eq!(c.get(ramp.right() - 1, y), right.argb(), "{what}: ends");
                    }
                    let between = |a: u8, b: u8, v: u32| (a.min(b)..=a.max(b)).contains(&(v as u8));
                    for x in g.caption.x..end {
                        let p = c.get(x, y);
                        assert!(
                            between(left.r, right.r, p >> 16)
                                && between(left.g, right.g, p >> 8)
                                && between(left.b, right.b, p),
                            "{what}: column {x} is {p:08x}"
                        );
                    }
                    got.push((format!("{name} active={active} @{s}"), crate::pins::fnv(&c)));
                }
            }
        }
        crate::pins::check("classic/high_contrast_captions", &got);
    }
}
