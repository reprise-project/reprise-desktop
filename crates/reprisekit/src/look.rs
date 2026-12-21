//! Which look paints a surface: Classic's own draw code, or a [`Style`] for a skinned look.

use crate::art::glyph::Glyph;
use crate::classic;
use crate::frame::{ButtonSet, CaptionButton, Chrome, FrameGeometry, FrameState, Glow, Veil};
use crate::pointer::Interaction;
use crate::raster::{Canvas, EdgeStyle, Rect};
use crate::style::{Style, frame as style_frame, taskbar as style_taskbar};
use crate::taskbar::{StateDamage, TaskbarLayout, TaskbarState};
use crate::text::TextRenderer;
use crate::theme::{Color, FontConfig, Theme};
use crate::wallpapers::Builtin;
use std::cell::RefCell;
use std::rc::Rc;

#[cfg(test)]
pub(crate) use crate::paint::classic_paint;
pub use crate::paint::{Backdrop, Look, Paint};

/// A floating panel drawn as glass under a look with glass.
pub mod panel;
pub mod sample;
/// Each common widget painted through a style's parts; `widgets` falls back to Classic when a style lacks the part.
pub(crate) mod styled;
pub mod widgets;

/// Dispatch a window frame to Classic or a skinned [`Style`]. `text` is Classic's renderer, unused by a styled look, which draws through `caption_text`. A `chrome.help` frame gets the ? box as [`draw_dialog_frame`] draws it, never lit.
pub fn draw_frame(
    canvas: &mut Canvas,
    theme: &Theme,
    text: &TextRenderer,
    caption_text: &TextRenderer,
    geom: &FrameGeometry,
    state: &FrameState,
) {
    match &theme.look {
        Look::Classic => classic::frame::draw_frame(canvas, theme, text, geom, state),
        Look::Styled(s) => {
            style_frame::draw_frame(canvas, s, theme, caption_text, geom, state);
            if geom.chrome.help {
                draw_styled_help(canvas, s, theme, geom, state, Interaction::Idle);
            }
        }
    }
}

/// The wash over a hung window's client area in `theme`'s look.
pub fn hung_veil(theme: &Theme) -> Veil {
    theme
        .look
        .style()
        .map_or(classic::frame::HUNG_VEIL, |s| s.hung_veil)
}

/// How a window a peek hides is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sheet {
    /// The frame's glass over the whole window, blurring what lies behind: a peek at another window.
    Glass,
    /// The window's outline round a faint wash, leaving what lies behind readable: a desktop peek.
    Outline,
}

impl Sheet {
    fn part(self) -> crate::style::Part {
        match self {
            Sheet::Glass => crate::style::Part::WindowSheet,
            Sheet::Outline => crate::style::Part::WindowOutline,
        }
    }
}

/// Width of `sheet`'s fixed edges in `theme`'s look, logical (the plain middle may stretch from one pixel); None in a look that draws no sheet ([`draw_sheet`]).
pub fn sheet_edge(theme: &Theme, sheet: Sheet) -> Option<i32> {
    let p = theme.look.style()?.part(sheet.part())?;
    Some(p.sizing.left)
}

/// Draw a window a peek hides as `sheet` over `r` (canvas pixels at the theme's scale), unfocused. Nothing in a look without one.
pub fn draw_sheet(canvas: &mut Canvas, theme: &Theme, r: Rect, sheet: Sheet) {
    use crate::style::State;
    if let Some(s) = theme.look.style() {
        s.draw(canvas, r, sheet.part(), State::Inactive, theme.scale.max(1));
    }
}

/// Whether point (`x`, `y`) of a `size` sheet (logical, from its top left) takes the pointer:
/// the clear pixels of its rounded corners pass through. False in a look without a sheet.
pub fn sheet_takes(look: &Look, sheet: Sheet, size: (i32, i32), x: i32, y: i32) -> bool {
    use crate::style::State;
    let r = Rect::new(0, 0, size.0, size.1);
    look.style()
        .is_some_and(|s| s.opaque_at(sheet.part(), State::Inactive, r, 1, x, y))
}

/// The frame's plain glass where it runs down under a client's top
/// ([`FrameGeometry::glass_top`]), focused or not, as one premultiplied pixel; None in a look
/// whose frame never does.
pub fn client_glass(theme: &Theme, active: bool) -> Option<u32> {
    use crate::style::{Part, State};
    let p = theme.look.style()?.part(Part::MaxClientGlass)?;
    let f = p.frame(if active {
        State::Normal
    } else {
        State::Inactive
    });
    Some(p.atlas.get(f.x, f.y))
}

/// Draw the frame's glass under a client's top into `band` (canvas pixels at the theme's
/// scale): the client's rect from its top, as deep as the glass runs, a restored frame's sheen
/// carried down it from the caption's ends and in from its side borders down a client
/// `client_h` tall. Nothing in a look without [`client_glass`].
pub fn draw_client_glass(
    canvas: &mut Canvas,
    theme: &Theme,
    band: Rect,
    client_h: i32,
    maximized: bool,
) {
    let Some(s) = theme.look.style() else {
        return;
    };
    let state = match theme.active {
        true => crate::style::State::Normal,
        false => crate::style::State::Inactive,
    };
    let scale = theme.scale.max(1);
    style_frame::draw_client_glass(canvas, s, band, client_h, maximized, state, scale);
}

/// The caption title's ink, by whether the window is active, for labels drawn over clear
/// [`client_glass`]; a maximized window's title ink while [`Theme::maximized`] in a look whose
/// maximized frame has its own. None in a look without client glass.
pub fn ink_on_glass(theme: &Theme) -> Option<Color> {
    client_glass(theme, true)?;
    let st = theme.look.style()?;
    if let Some(([focused, unfocused], _)) = st.max_title.filter(|_| theme.maximized) {
        return Some(if theme.active { focused } else { unfocused });
    }
    let t = &st.caption_text;
    Some(if theme.active { t.color } else { t.inactive })
}

/// The glow laid under labels over clear [`client_glass`]: the look's label glow, or a maximized
/// window's title glow while `p` is maximized in a look whose maximized frame has its own.
fn label_glow(p: &Paint) -> Option<crate::style::TitleGlow> {
    let st = p.look.style()?;
    match st.max_title.filter(|_| p.maximized) {
        Some((_, glow)) => glow,
        None => st.label_glow,
    }
}

/// `ink` greyed for a disabled label or arrow over clear [`client_glass`]: 3/5 of the way from
/// the look's label glow, which reads over a bright backdrop where the dialog grey and its etch
/// fade into the glow; `ink` itself in a look without a glow.
pub fn greyed_on_glass(p: &Paint, ink: Color) -> Color {
    let Some(glow) = label_glow(p) else {
        return ink;
    };
    let mix = |i: u8, g: u8| ((3 * u32::from(i) + 2 * u32::from(g) + 2) / 5) as u8;
    let g = glow.color;
    Color::rgb(mix(ink.r, g.r), mix(ink.g, g.g), mix(ink.b, g.b))
}

/// How much of a disabled icon shows over clear [`client_glass`] (num, den): more than a
/// dialog's half, as the glow under it follows its coverage.
pub const GREYED_ICON_ON_GLASS: (u32, u32) = (2, 3);

/// Lay the look's label glow (or halo) under whatever is drawn in `r` over clear
/// [`client_glass`], so labels and icons there read on any tint; nothing in a look without one.
pub fn glow_on_glass(canvas: &mut Canvas, theme: &Theme, r: Rect) {
    glow_under(canvas, &theme.paint(), r)
}

/// [`glow_on_glass`] for a widget painting with `p`.
pub fn glow_under(canvas: &mut Canvas, p: &Paint, r: Rect) {
    let Some(glow) = label_glow(p) else {
        return;
    };
    let ink = canvas.copy_rect(r);
    let (w, h) = ink.device_size();
    let (w, h) = (w as usize, h as usize);
    let coverage: Vec<u8> = ink.pixels.iter().map(|&px| (px >> 24) as u8).collect();
    let s = canvas.scale();
    let alpha = (glow.alpha)(&crate::style::GlowMask {
        coverage: &coverage,
        width: w,
        height: h,
        rows: (0, h),
        active: p.active,
        scale: p.s * s,
    });
    canvas.clear_rect(r);
    canvas.blit_mask(r.x * s, r.y * s, w, h, &alpha, glow.color, true, r);
    canvas.blit_over(r.x, r.y, &ink);
}

/// Dispatch the taskbar to Classic or a skinned [`Style`]. `text` renders every run; `start_text` the Start label. The keyboard's item (`state.focus`) gets a dotted ring; the tray arrow lights instead.
pub fn draw_taskbar(
    canvas: &mut Canvas,
    theme: &Theme,
    text: &TextRenderer,
    start_text: &TextRenderer,
    layout: &TaskbarLayout,
    state: &TaskbarState,
) {
    draw_taskbar_on(canvas, theme, text, start_text, layout, state, false);
}

/// [`draw_taskbar`]; with `replace` a styled bar replaces what the canvas holds inside its clip,
/// its background copied from the one kept for its size.
#[allow(clippy::too_many_arguments)]
fn draw_taskbar_on(
    canvas: &mut Canvas,
    theme: &Theme,
    text: &TextRenderer,
    start_text: &TextRenderer,
    layout: &TaskbarLayout,
    state: &TaskbarState,
    replace: bool,
) {
    let s = theme.scale.max(1);
    let ring =
        (state.focus).and_then(|h| crate::taskbarfocus::focus_ring(layout, h, s).map(|r| (h, r)));
    match &theme.look {
        Look::Classic => {
            classic::taskbar::draw_taskbar(canvas, theme, text, layout, state);
            if let Some((h, r)) = ring
                && h != crate::taskbar::TaskbarHit::Start
            {
                classic::widgets::draw_focus_ring(canvas, r, s, theme.colors.button_text);
            }
        }
        Look::Styled(st) => {
            style_taskbar::draw_taskbar_on(
                canvas, st, theme, text, start_text, layout, state, replace,
            );
            if let Some((_, r)) = ring {
                classic::widgets::draw_focus_ring(canvas, r, s, st.bar_text);
            }
        }
    }
}

/// Redraw `r` of `canvas`, a bar [`draw_taskbar`] drew on `layout`, for `state`: the whole bar,
/// or the [`taskbar_damage`] between the state it was drawn for and `state`.
pub fn redraw_taskbar_within(
    canvas: &mut Canvas,
    theme: &Theme,
    text: &TextRenderer,
    start_text: &TextRenderer,
    layout: &TaskbarLayout,
    state: &TaskbarState,
    r: Rect,
) {
    canvas.with_clip(r, |c| {
        // A styled bar's background is copied over the whole of `r`.
        if theme.look.style().is_none() {
            c.clear_rect(r);
        }
        draw_taskbar_on(c, theme, text, start_text, layout, state, true);
    });
}

/// Px along the bar, times the scale, that damage reaches past a changed cell: a part's outset
/// lays art past its cell.
const DAMAGE_PAD: i32 = 4;

/// The rect of a bar redrawn on `layout` that [`TaskbarState::damage`]'s `d` reaches, across the
/// bar's whole thickness; None when nothing changed.
pub fn taskbar_damage(
    theme: &Theme,
    text: &TextRenderer,
    layout: &TaskbarLayout,
    d: StateDamage,
) -> Option<Rect> {
    let start = d.start.then(|| start_damage(theme, text, layout));
    let r = match (start, d.cells) {
        (Some(a), Some(b)) => a.union(&b),
        (a, b) => a.or(b)?,
    };
    let pad = DAMAGE_PAD * theme.scale.max(1);
    let across = if layout.edge.is_side() {
        Rect::new(0, r.y - pad, layout.width, r.height + 2 * pad)
    } else {
        Rect::new(r.x - pad, 0, r.width + 2 * pad, layout.height)
    };
    Some(across.intersect(&Rect::new(0, 0, layout.width, layout.height)))
}

/// The bar's rect that [`TaskbarState`]'s Start fields reach: Start's cell, the orb's rows and
/// Classic's focus ring.
fn start_damage(theme: &Theme, text: &TextRenderer, layout: &TaskbarLayout) -> Rect {
    let cell = layout.start_orb(true).unwrap_or(layout.start);
    match theme.look {
        Look::Classic => [false, true].into_iter().fold(cell, |r, pressed| {
            r.union(&classic::taskbar::start_ring(theme, text, layout, pressed))
        }),
        Look::Styled(_) => cell,
    }
}

/// Dispatch the orb's own buffer (`layout.start_orb`) to a skinned [`Style`]; `canvas` is sized to it. Classic's Start stays inside its bar.
pub fn draw_start_above(
    canvas: &mut Canvas,
    theme: &Theme,
    layout: &TaskbarLayout,
    state: &TaskbarState,
) {
    if let Look::Styled(s) = &theme.look {
        style_taskbar::draw_start_above(canvas, s, layout, state, theme.scale.max(1));
    }
}

/// The renderer for `style`'s caption font, loaded once per thread. A dialog and the Appearance sample get only the body renderer from their host, so they take this one.
pub fn caption_text(style: &Style) -> Rc<TextRenderer> {
    loaded(style.caption_text.font())
}

thread_local! {
    static LOADED: RefCell<Option<(FontConfig, u64, Rc<TextRenderer>)>> =
        const { RefCell::new(None) };
}

/// Drops this thread's caption renderer unless a host still holds it.
pub(crate) fn forget_text() {
    LOADED.with_borrow_mut(|slot| slot.take_if(|(_, _, t)| Rc::strong_count(t) == 1));
}

/// A renderer for `font`, loaded once per thread while the font stays the same and no font read
/// under home lands ([`crate::text::fonts_landed`]).
fn loaded(font: FontConfig) -> Rc<TextRenderer> {
    let landed = crate::text::fonts_landed();
    LOADED.with_borrow_mut(|slot| match slot {
        Some((f, at, t)) if *f == font && *at == landed => t.clone(),
        _ => {
            let t = Rc::new(TextRenderer::load(&font));
            *slot = Some((font, landed, t.clone()));
            t
        }
    })
}

/// The narrowest client width at which `theme`'s caption shows `title` whole beside `chrome`'s
/// caption buttons, at scale 1.
pub fn caption_fit(theme: &Theme, title: &str, chrome: Chrome) -> i32 {
    if !chrome.decorated {
        return 0;
    }
    // The buttons sit at the caption's right, so the title's room grows one for one with the width.
    const PROBE: i32 = 1000;
    let g = FrameGeometry::layout(&theme.metrics, PROBE, 1, false, chrome);
    let (room, need) = match &theme.look {
        Look::Classic => {
            let room = if chrome.icon {
                classic::frame::title_rect(&g, 1, theme.metrics.icon_grow)
            } else {
                let n = [CaptionButton::Minimize, CaptionButton::Close]
                    .into_iter()
                    .filter(|&b| chrome.buttons.has(b))
                    .count() as i32
                    + i32::from(chrome.help);
                classic::widgets::caption_title_rect(g.caption, n, 1)
            };
            let text = loaded(theme.fonts.clone());
            (room.width, text.measure(title, true, theme.fonts.size_px))
        }
        Look::Styled(s) => {
            let (left, right) = style_frame::title_span(s, &g, 1, theme.metrics.icon_grow);
            let spec = &s.caption_text;
            let need = caption_text(s).measure(title, spec.bold, spec.size_px);
            (right - left, need)
        }
    };
    PROBE - room + need
}

/// A dialog's frame over a client of button face: border, caption, the minimize and close boxes `geom.chrome` has, and the ? box left of close when `geom.chrome.help`, lit for `help`. Classic's dialog caption has no icon and its ? box ignores the pointer; a styled look draws its usual frame and help button part, else Classic's ? box.
pub fn draw_dialog_frame(
    c: &mut Canvas,
    theme: &Theme,
    text: &TextRenderer,
    geom: &FrameGeometry,
    state: &FrameState,
    help: Interaction,
) {
    let cs = &theme.colors;
    let s = theme.scale.max(1);
    let help_box = geom.chrome.help.then(|| (geom.help_box(), Glyph::Help));
    match &theme.look {
        Look::Classic => {
            let all = Rect::new(geom.origin.0, geom.origin.1, geom.total.0, geom.total.1);
            c.fill_rect(all, cs.button_face);
            c.edge_t(all, EdgeStyle::WindowRaised, cs, s);
            let shown = [
                (CaptionButton::Minimize, Glyph::Minimize),
                (CaptionButton::Close, Glyph::Close),
            ]
            .into_iter()
            .filter(|&(b, _)| geom.chrome.buttons.has(b));
            let buttons: Vec<(Rect, Glyph, CaptionButton)> =
                shown.map(|(b, g)| (geom.button_rect(b), g, b)).collect();
            let drawn: Vec<(Rect, Glyph)> = (buttons.iter().map(|&(r, g, _)| (r, g)))
                .chain(help_box)
                .collect();
            classic::widgets::draw_caption(
                c,
                text,
                cs,
                geom.caption,
                state.title,
                state.active,
                &drawn,
                theme.fonts.size_px,
                s,
            );
            for (r, g, _) in buttons.iter().filter(|b| state.pressed == Some(b.2)) {
                classic::widgets::draw_caption_button(c, cs, *r, *g, true, s);
            }
        }
        Look::Styled(style) => {
            style_frame::draw_frame(c, style, theme, &caption_text(style), geom, state);
            c.fill_rect(geom.client, cs.button_face);
            if geom.chrome.help {
                draw_styled_help(c, style, theme, geom, state, help);
            }
        }
    }
}

/// A styled caption's ? box, lit for `ptr`: the style's help part (across the close box when the style joins them), or Classic's ? box when it has none.
fn draw_styled_help(
    c: &mut Canvas,
    style: &Style,
    theme: &Theme,
    geom: &FrameGeometry,
    state: &FrameState,
    ptr: Interaction,
) {
    let s = theme.scale.max(1);
    let close = CaptionButton::Close;
    let held = state.pressed == Some(close);
    // Only a dialog's lone close box joins the ? box.
    let close = (geom.chrome.buttons == ButtonSet::Close).then_some((
        geom.buttons[2],
        held,
        state.glow.of(close),
    ));
    let r = geom.help_box();
    let grown = style.at_button_side(crate::frame::button_side(&theme.metrics) / s);
    let style = grown.as_deref().unwrap_or(style);
    if !styled::help::draw_help_button(style, c, r, state.active, ptr, close, s) {
        classic::widgets::draw_caption_button(c, &theme.colors, r, Glyph::Help, false, s);
    }
}

/// The Themes or Appearance sample in `theme`'s look at scale `s`. Classic draws it whole; a styled look draws each window's frame, scrollbar and message box button through its style, and the menu bar and text stay Classic's.
pub fn draw_sample(
    themes: bool,
    theme: &Theme,
    s: i32,
    text: &TextRenderer,
    icon: Option<&Canvas>,
) -> Canvas {
    draw_sample_at(themes, theme, s, text, icon, sample::APPEARANCE_SIZE, None)
}

/// [`draw_sample`] with the Appearance sample at `size` (logical px) on `desktop`; the Themes sample keeps its own size and the desktop colour.
pub fn draw_sample_at(
    themes: bool,
    theme: &Theme,
    s: i32,
    text: &TextRenderer,
    icon: Option<&Canvas>,
    size: (i32, i32),
    desktop: Option<Builtin>,
) -> Canvas {
    use sample::Frames;
    let s = s.max(1);
    let scaled = theme.scaled(s);
    let draw = |frames: Option<Frames>, message_w: i32| {
        if themes {
            sample::draw_themes(&scaled, text, icon, frames)
        } else {
            sample::draw_appearance(&scaled, text, frames, size, message_w, desktop)
        }
    };
    let Some(style) = theme.look.style() else {
        return draw(None, 0);
    };
    let caption_text = caption_text(style);
    let message_w = {
        let spec = &style.caption_text;
        let at = |n: i32| {
            caption_text.measure(&sample::message_title(), spec.bold, spec.size_px * n as u32)
        };
        // A title set at scale `s` can run wider than `s` times its scale-1 width.
        let wider = ((at(s) + s - 1) / s - at(1)).max(0);
        let fit = caption_fit(theme, &sample::message_title(), Chrome::DIALOG) + wider;
        FrameGeometry::layout(&theme.metrics, fit, 1, false, Chrome::DIALOG)
            .total
            .0
    };
    let paint = |c: &mut Canvas, outer: Rect, title: &str, active: bool, chrome: Chrome| {
        let m = &theme.metrics;
        let (w, h) = FrameGeometry::client_size_for_total(
            m,
            outer.width / s,
            outer.height / s,
            false,
            chrome,
        );
        let g = FrameGeometry::layout(m, w, h, false, chrome).scaled(s);
        let state = FrameState {
            title,
            active,
            maximized: false,
            pressed: None,
            glow: Glow::lit(None),
            icon: None,
            tabbed: false,
        };
        // Drawn apart and laid over, so the rounded corners show the sample's desktop.
        let mut pic = Canvas::new(g.total.0 as u32, g.total.1 as u32);
        style_frame::draw_frame(&mut pic, style, &scaled, &caption_text, &g, &state);
        if let Some(glass) = style.glass {
            glass.lift[usize::from(!active)].under(c, outer.x, outer.y, &pic);
        }
        c.blit_over(outer.x, outer.y, &pic);
        let client = Rect::new(
            outer.x + g.client.x,
            outer.y + g.client.y,
            g.client.width,
            g.client.height,
        );
        c.fill_rect(client, scaled.colors.button_face);
        client
    };
    draw(Some(&paint), message_w)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::Interface;
    use crate::interfaces::theme_for;
    use crate::taskbar::TaskbarShape;
    use crate::theme::Theme;

    #[test]
    fn the_caption_renderer_is_loaded_again_once_a_font_under_home_lands() {
        let font = FontConfig::default;
        let (at, first) = (crate::text::fonts_landed(), loaded(font()));
        let again = loaded(font());
        if crate::text::fonts_landed() == at {
            assert!(Rc::ptr_eq(&first, &again), "kept while nothing lands");
        }
        crate::fontcache::land();
        assert!(
            !Rc::ptr_eq(&again, &loaded(font())),
            "loaded again after a landing"
        );
    }

    /// `title`'s caption fit in `i` leaves it exactly its room, `dialog` and `prompt` px wide in
    /// the caption's own face.
    fn fits_its_room(i: Interface, dialog: i32, prompt: i32) {
        let title = "User Accounts";
        let theme = theme_for(i);
        let fit = caption_fit(&theme, title, Chrome::DIALOG);
        let g = FrameGeometry::layout(&theme.metrics, fit, 1, false, Chrome::DIALOG);
        let room = match &theme.look {
            Look::Classic => classic::frame::title_rect(&g, 1, theme.metrics.icon_grow).width,
            Look::Styled(s) => {
                let (left, right) = style_frame::title_span(s, &g, 1, theme.metrics.icon_grow);
                right - left
            }
        };
        let (need, face) = match &theme.look {
            Look::Classic => {
                let t = loaded(theme.fonts.clone());
                (t.measure(title, true, theme.fonts.size_px), true)
            }
            Look::Styled(s) => {
                let font = s.caption_text.font();
                let t = caption_text(s);
                let need = t.measure(title, s.caption_text.bold, s.caption_text.size_px);
                (need, t.has_face(&font.family[0]))
            }
        };
        assert_eq!(room, need, "{i:?}: the title fills its room at the fit");
        if !face {
            return;
        }
        assert_eq!(fit, dialog, "{i:?} dialog caption");
        assert_eq!(
            caption_fit(&theme, title, Chrome::PROMPT),
            prompt,
            "{i:?} prompt caption"
        );
    }

    #[test]
    fn caption_fit_leaves_a_classic_title_exactly_its_room() {
        crate::pins::fonts();
        fits_its_room(Interface::Classic, 159, 103);
        let undecorated = Chrome {
            decorated: false,
            ..Chrome::DIALOG
        };
        assert_eq!(
            caption_fit(&Theme::default(), "User Accounts", undecorated),
            0
        );
    }

    /// Their caption faces are system fonts; the widths are checked where those are installed.
    #[test]
    fn caption_fit_leaves_a_blue_or_glass_title_exactly_its_room() {
        fits_its_room(Interface::Blue, 133, 133);
        fits_its_room(Interface::Glass, 145, 145);
    }

    /// The Appearance sample's message box leaves the Active Window's "Window Text" whole in
    /// every look, at 100% and 200% text and scale 1 and 2: every fully inked pixel of the label
    /// drawn alone is in the sample.
    #[test]
    fn the_samples_message_box_leaves_the_window_text_whole() {
        let mark = crate::theme::Color::rgb(255, 0, 255);
        let marked = |c: &Canvas| c.pixels.iter().filter(|&&p| p == mark.argb()).count();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [100, 200] {
                for s in [1, 2] {
                    let mut theme = theme_for(i).with_text_size(pct);
                    theme.colors.window_text = mark;
                    let scaled = theme.scaled(s);
                    let (px, text) = (scaled.fonts.size_px, TextRenderer::load(&scaled.fonts));
                    let mut alone = Canvas::new(400 * s as u32, 60 * s as u32);
                    let r = Rect::new(0, 0, 400 * s, 60 * s);
                    text.draw(
                        &mut alone,
                        r,
                        "Window Text",
                        true,
                        mark,
                        crate::text::Align::Left,
                        px,
                    );
                    assert!(marked(&alone) > 0, "{i:?} {pct}% @{s}: the label inks");
                    let c = draw_sample(false, &theme, s, &text, None);
                    assert_eq!(marked(&c), marked(&alone), "{i:?} {pct}% @{s}");
                }
            }
        }
    }

    /// At 100% text the Appearance sample's message box under Blue and Glass is wide enough for
    /// its title and keeps its text inside the frame, at scale 1 and 2.
    #[test]
    fn the_appearance_samples_message_box_fits_its_title_in_blue_and_glass() {
        let mut got = Vec::new();
        for i in [Interface::Blue, Interface::Glass] {
            let theme = theme_for(i);
            let fit = caption_fit(&theme, &sample::message_title(), Chrome::DIALOG);
            let total = FrameGeometry::layout(&theme.metrics, fit, 1, false, Chrome::DIALOG).total;
            assert!(
                28 + total.0 <= sample::APPEARANCE_SIZE.0,
                "{i:?}: the widened box stays in the sample"
            );
            for s in [1, 2] {
                let text = TextRenderer::load(&theme.scaled(s).fonts);
                let c = draw_sample(false, &theme, s, &text, None);
                got.push((format!("{i:?}@{s}"), crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("look/appearance_sample_100", &got);
    }

    /// Blue draws its controls hot and held; Classic and Glass draw them the same whatever the pointer does, so hover asks them for no redraw.
    #[test]
    fn only_a_look_with_lit_control_art_lights_the_pointer() {
        assert!(theme_for(Interface::Blue).look.lights_pointer());
        assert!(!theme_for(Interface::Classic).look.lights_pointer());
        assert!(theme_for(Interface::Glass).look.lights_pointer());
        let bare = crate::look::styled::fixture::one_part_look(crate::style::Part::Caption);
        assert!(!bare.lights_pointer(), "a style with no lit control art");
    }

    #[test]
    fn ink_on_glass_glows_in_the_titles_glow_and_keeps_its_own_pixels() {
        let ink = |c: &mut Canvas| {
            c.fill_rect(Rect::new(20, 8, 10, 4), crate::theme::Color::rgb(0, 0, 0))
        };
        let band = Rect::new(0, 0, 60, 20);
        let mut c = Canvas::new(60, 20);
        ink(&mut c);
        glow_on_glass(&mut c, &theme_for(Interface::Glass), band);
        assert_eq!(c.get(25, 10), 0xFF00_0000, "the ink stays");
        let halo = c.get(25, 6);
        assert!(halo >> 24 > 0, "a glow just above it: {halo:08X}");
        assert_eq!(halo & 0xFF, halo >> 24, "white, premultiplied");
        assert_eq!(c.get(55, 18), 0, "clear far from it");

        let mut classic = Canvas::new(60, 20);
        ink(&mut classic);
        let before = classic.pixels.clone();
        glow_on_glass(&mut classic, &theme_for(Interface::Classic), band);
        assert_eq!(classic.pixels, before, "no glow in a look without one");
    }

    #[test]
    fn only_glass_draws_a_hidden_window_as_a_sheet() {
        for sheet in [Sheet::Glass, Sheet::Outline] {
            assert_eq!(sheet_edge(&theme_for(Interface::Glass), sheet), Some(8));
            assert_eq!(sheet_edge(&theme_for(Interface::Classic), sheet), None);
            assert_eq!(sheet_edge(&theme_for(Interface::Blue), sheet), None);
            let theme = theme_for(Interface::Glass);
            let mut c = Canvas::new(1, 1);
            draw_sheet(&mut c, &theme, Rect::new(-50, -40, 100, 80), sheet);
            let style = theme.look.style().unwrap();
            let p = style.part(sheet.part()).unwrap();
            let f = p.frame(crate::style::State::Inactive);
            assert_eq!(
                c.get(0, 0),
                p.atlas.get(f.x + 8, f.y + 8),
                "{sheet:?}: the middle is the unfocused sheet's plain middle"
            );
        }
    }

    #[test]
    fn a_sheet_takes_the_pointer_but_its_clear_corners_pass_it() {
        let glass = theme_for(Interface::Glass).look;
        let size = (100, 80);
        for sheet in [Sheet::Glass, Sheet::Outline] {
            for (x, y) in [(50, 40), (8, 0), (0, 40), (99, 40), (50, 79)] {
                assert!(
                    sheet_takes(&glass, sheet, size, x, y),
                    "{sheet:?}: ({x}, {y}) is on the sheet"
                );
            }
            for (x, y) in [(0, 0), (99, 0), (0, 79), (99, 79)] {
                assert!(
                    !sheet_takes(&glass, sheet, size, x, y),
                    "{sheet:?}: corner ({x}, {y}) is clear"
                );
            }
        }
        let classic = theme_for(Interface::Classic).look;
        assert!(
            !sheet_takes(&classic, Sheet::Glass, size, 50, 40),
            "no sheet in Classic"
        );
    }

    #[test]
    fn a_theme_paints_at_scale_one_or_more() {
        let theme = Theme {
            scale: 0,
            ..Theme::default()
        };
        assert_eq!(theme.paint().s, 1, "a theme with scale 0 paints at scale 1");
    }

    #[test]
    fn a_theme_paints_on_the_face_until_given_a_page() {
        let theme = theme_for(Interface::Blue);
        assert_eq!(theme.paint().back, Backdrop::Face);
        let page = Rect::new(4, 5, 60, 70);
        assert_eq!(theme.paint().on_page(page).back, Backdrop::Page(page));
    }

    fn page_and_fills(theme: &Theme, page: Rect, fills: &[Rect]) -> (Canvas, Canvas) {
        let p = theme.paint();
        let mut want = Canvas::new(100, 120);
        want.fill_rect(want.bounds(), p.cs.button_face);
        widgets::draw_page(&mut want, &p, page);
        let mut got = Canvas::new(100, 120);
        got.fill_rect(got.bounds(), crate::theme::Color::rgb(0, 0, 0));
        for &r in fills {
            p.on_page(page).fill_back(&mut got, r);
        }
        (want, got)
    }

    #[test]
    fn a_blue_backdrop_inside_a_page_is_the_page_and_face_outside_it() {
        let theme = theme_for(Interface::Blue);
        let page = Rect::new(10, 10, 80, 100);
        let fills = [
            Rect::new(20, 9, 30, 4),
            Rect::new(40, 30, 13, 1),
            Rect::new(12, 105, 70, 5),
            Rect::new(80, 50, 20, 6),
        ];
        let (want, got) = page_and_fills(&theme, page, &fills);
        let face = theme.colors.button_face.argb();
        for r in fills {
            for y in r.y..r.bottom() {
                for x in r.x..r.right() {
                    assert_eq!(got.get(x, y), want.get(x, y), "({x}, {y}) shows the page");
                }
            }
        }
        assert_eq!(got.get(95, 52), face, "right of the page is the face");
        assert_ne!(
            got.get(40, 30),
            face,
            "inside the page's fade the backdrop is not the face"
        );
    }

    #[test]
    fn a_classic_backdrop_is_the_face() {
        let theme = theme_for(Interface::Classic);
        let r = Rect::new(20, 30, 40, 3);
        let (_, got) = page_and_fills(&theme, Rect::new(10, 10, 80, 100), &[r]);
        let mut want = Canvas::new(100, 120);
        want.fill_rect(want.bounds(), crate::theme::Color::rgb(0, 0, 0));
        want.fill_rect(r, theme.colors.button_face);
        assert!(got == want, "the face fill alone");
    }

    #[test]
    fn a_glass_backdrop_inside_a_page_is_white_and_face_outside_it() {
        let theme = theme_for(Interface::Glass);
        let fills = [Rect::new(20, 30, 40, 3), Rect::new(80, 50, 20, 6)];
        let (_, got) = page_and_fills(&theme, Rect::new(10, 10, 80, 100), &fills);
        assert_eq!(got.get(40, 31), 0xFFFF_FFFF, "inside the page it is FFFFFF");
        assert_eq!(
            got.get(95, 52),
            theme.colors.button_face.argb(),
            "right of the page it is the face"
        );
    }

    #[test]
    fn looks_compare_by_style_name_and_scaling_keeps_the_look() {
        assert_eq!(Look::default(), Look::Classic);
        let t = Theme {
            look: Look::Classic,
            ..Theme::default()
        };
        assert_eq!(t.scaled(2).look, Look::Classic);
    }

    #[test]
    fn taskbar_shape_follows_the_look() {
        assert_eq!(Theme::default().taskbar_shape(), TaskbarShape::CLASSIC);
        let blue = theme_for(Interface::Blue);
        assert_eq!(blue.taskbar_shape(), crate::blue::style().taskbar);
    }

    #[test]
    fn a_classic_sample_is_classics_own() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let scaled = theme.scaled(2);
        assert_eq!(
            draw_sample(false, &theme, 2, &text, None),
            sample::draw_appearance(&scaled, &text, None, sample::APPEARANCE_SIZE, 0, None)
        );
        assert_eq!(
            draw_sample(true, &theme, 1, &text, None),
            sample::draw_themes(&theme, &text, None, None)
        );
    }

    #[test]
    fn a_blue_sample_frames_its_windows_through_the_style() {
        use crate::style::{Part, State};
        let theme = theme_for(Interface::Blue);
        let style = theme.look.style().unwrap();
        let text = TextRenderer::load(&FontConfig::default());
        let c = draw_sample(false, &theme, 1, &text, None);
        for (x, y, w, state) in [(16, 8, 305, State::Inactive), (20, 31, 323, State::Normal)] {
            let mut want = Canvas::new(w as u32, 30);
            style.draw(&mut want, Rect::new(0, 0, w, 30), Part::Caption, state, 1);
            assert_eq!(c.get(x + 12, y + 2), want.get(12, 2), "{state:?} caption");
        }
        assert_eq!(
            c.get(16, 8),
            theme.colors.background.argb(),
            "a rounded corner"
        );
    }

    #[test]
    fn a_glass_sample_lifts_its_desktop_under_each_frame() {
        use crate::backdrop::Lift;
        use crate::interfaces::sample_theme;
        let text = TextRenderer::load(&FontConfig::default());
        let g = crate::glass::Settings::default();
        // The inactive window's left border and the focused one's right border, both over the desktop.
        let (inactive, active) = ((18, 60), (339, 60));
        for (desk, want) in [
            (Color::rgb(232, 232, 236), [0xFFDF_F2FB_u32, 0xFFBC_D3ED]),
            (Color::rgb(24, 30, 44), [0xFF46_4F5C_u32, 0xFF6E_7780]),
        ] {
            let theme = sample_theme(Interface::Glass, "", false, &g, Some(desk));
            let mut flat = theme.clone();
            let mut style = theme.look.style().unwrap().clone();
            let spec = style.glass.as_mut().unwrap();
            let lift = spec.lift;
            spec.lift = [Lift::NONE; 2];
            flat.look = Look::Styled(std::sync::Arc::new(style));
            let c = draw_sample(false, &theme, 1, &text, None);
            let c0 = draw_sample(false, &flat, 1, &text, None);
            assert_eq!(
                c.get(16, 8),
                desk.argb(),
                "{desk:?}: the desktop past a corner"
            );
            for (i, (x, y)) in [inactive, active].into_iter().enumerate() {
                let (got, before) = (c.get(x, y), c0.get(x, y));
                assert_ne!(got, before, "{desk:?}: ({x}, {y}) lifted");
                assert_eq!(got, want[i], "{desk:?}: ({x}, {y})");
                let mut d = Canvas::new(1, 1);
                d.put(0, 0, desk);
                let mut art = Canvas::new(1, 1);
                art.put_raw(0, 0, 1 << 24);
                lift[1 - i].under(&mut d, 0, 0, &art);
                let ch = |px: u32, k: u32| ((px >> k) & 0xFF) as i32;
                let lifted = d.get(0, 0);
                for k in [16, 8, 0] {
                    let (moved, by) = (
                        ch(got, k) - ch(before, k),
                        ch(lifted, k) - ch(desk.argb(), k),
                    );
                    assert!(
                        (moved * by >= 0 || moved.abs() <= 1) && moved.abs() <= by.abs() + 1,
                        "{desk:?}: ({x}, {y}) moves {moved} as its desktop does, by up to {by}"
                    );
                }
            }
        }
    }

    #[test]
    fn glass_samples_dim_a_white_desktop_only_under_white_labels() {
        use crate::backdrop::Dim;
        use crate::glass::{Mode, Settings};
        use crate::interfaces::sample_theme;
        crate::pins::fonts();
        let text = TextRenderer::load(&FontConfig::default());
        let undimmed = |theme: &Theme| {
            let mut flat = theme.clone();
            let mut style = theme.look.style().unwrap().clone();
            for l in &mut style.glass.as_mut().unwrap().lift {
                l.dim = Dim::NONE;
            }
            flat.look = Look::Styled(std::sync::Arc::new(style));
            flat
        };
        let luma = |px: u32| {
            let ch = |k: u32| f64::from((px >> k) & 0xFF);
            0.299 * ch(16) + 0.587 * ch(8) + 0.114 * ch(0)
        };
        // The focused window's right border, over the desktop.
        let border = (339, 60);
        let mut got = Vec::new();
        for (mode, m) in [(Mode::Dark, "dark"), (Mode::Light, "light")] {
            let g = Settings {
                mode,
                ..Settings::default()
            };
            for (desk, d) in [
                (Color::rgb(255, 255, 255), "white"),
                (Color::rgb(0, 0, 0), "black"),
            ] {
                let theme = sample_theme(Interface::Glass, "", false, &g, Some(desk));
                for s in [1, 2] {
                    let c = draw_sample(false, &theme, s, &text, None);
                    let flat = draw_sample(false, &undimmed(&theme), s, &text, None);
                    let px = |c: &Canvas| luma(c.get(border.0 * s, border.1 * s));
                    let (dim, was) = (px(&c), px(&flat));
                    match (mode, d) {
                        (Mode::Dark, "white") => {
                            assert!(dim < was - 40.0, "{m} {d} {s}: {dim} from {was}")
                        }
                        (Mode::Dark, _) => assert_eq!(dim, was, "{m} over {d} at {s}"),
                        _ => assert_eq!(c.pixels, flat.pixels, "{m} over {d} at {s} dims nothing"),
                    }
                    got.push((format!("{m} {d} {s}"), fnv(&c)));
                }
            }
        }
        crate::pins::check("look/glass_sample_dim", &got);
    }

    /// A pager number's underline is wider than tall and sits clear of the number's ink in every
    /// interface, at both scales and at every text size, so a 1 over it does not read as "!".
    #[test]
    fn a_pager_underline_is_a_line_clear_of_its_number() {
        use crate::taskbar::{PAGER_BOLD, TaskbarCounts, pager_underline};
        crate::pins::fonts();
        let counts = TaskbarCounts {
            pager: 4,
            ..TaskbarCounts::default()
        };
        let mut glass_small = theme_for(Interface::Glass);
        crate::interfaces::small_bar(&mut glass_small, &Default::default());
        let themes = [
            ("Classic", theme_for(Interface::Classic)),
            ("Blue", theme_for(Interface::Blue)),
            ("Glass", theme_for(Interface::Glass)),
            ("Glass 30 px bar", glass_small),
        ];
        for (name, theme) in themes {
            for pct in [100, 125, 150, 200] {
                let theme0 = theme.with_text_size(pct);
                let text = TextRenderer::load(&theme0.fonts);
                let shape = theme0.taskbar_shape();
                let l = TaskbarLayout::compute(&theme0.metrics, &shape, 600, true, counts, 40);
                for s in [1, 2] {
                    let (theme, layout) = (theme0.scaled(s), l.scaled(s));
                    let size = theme.fonts.size_px;
                    for (i, r) in layout.pager.iter().enumerate() {
                        let what = format!("{name} {pct}% s{s} desktop {}", i + 1);
                        let mut c = Canvas::new(layout.width as u32, layout.height as u32);
                        let blank = c.get(r.x, r.y);
                        let label = (i + 1).to_string();
                        let ink = Color::rgb(0, 0, 0);
                        text.draw(
                            &mut c,
                            *r,
                            &label,
                            PAGER_BOLD,
                            ink,
                            crate::text::Align::Center,
                            size,
                        );
                        let inked: Vec<(i32, i32)> = (r.y..r.bottom())
                            .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
                            .filter(|&(x, y)| c.get(x, y) != blank)
                            .collect();
                        let ink_foot = inked.iter().map(|p| p.1).max().expect("the number draws");
                        let base = (text.baseline(*r, PAGER_BOLD, size)).expect("the font loads");
                        let line = pager_underline(&text, *r, size, s);
                        assert!(
                            line.width > line.height,
                            "{what}: the underline is wider than tall"
                        );
                        assert!(
                            ink_foot < base + s - 1,
                            "{what}: the number's ink ends on its baseline {base}, a round digit's at most a device row under it at scale 2, got {ink_foot}"
                        );
                        assert!(
                            line.y - base >= 3 * s,
                            "{what}: at least {} rows between the baseline {base} and the underline, got {line:?}",
                            3 * s
                        );
                        assert!(
                            line.bottom() < r.bottom(),
                            "{what}: the underline ends in the cell"
                        );
                        if name.starts_with("Glass") {
                            let tile = crate::style::taskbar::pager_tile_rect(&text, *r, size, s);
                            assert!(
                                line.bottom() <= tile.bottom() - s,
                                "{what}: the underline ends a row inside the pager tile {tile:?}, got {line:?}"
                            );
                            let outside = inked.iter().find(|&&(x, y)| {
                                x < tile.x || x >= tile.right() || y < tile.y || y >= tile.bottom()
                            });
                            assert_eq!(
                                outside, None,
                                "{what}: the number's ink lies inside the tile {tile:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    fn empty_taskbar_state() -> TaskbarState {
        TaskbarState {
            start_pressed: false,
            start_focus: false,
            focus: None,
            start_hot: false,
            start_icon: None,
            orb_glow: 100,
            quick_icons: vec![],
            quick_hot: None,
            quick_pressed: None,
            quick_drop: None,
            tray_drag: None,
            quick_more: Default::default(),
            pager: vec![],
            pager_hot: None,
            pager_drop: None,
            pager_mark: Default::default(),
            task_hot: None,
            task_pressed: None,
            task_hot_x: None,
            task_spot_fade: None,
            task_shift: Vec::new(),
            task_fade: Vec::new(),
            task_ghosts: Vec::new(),
            task_float: None,
            task_progress: Vec::new(),
            task_badge: Vec::new(),
            show_desktop_hot: false,
            more: Default::default(),
            chevron: Default::default(),
            tasks: vec![],
            tray_icons: vec![],
            meter: None,
            clock: "00:00".into(),
        }
    }

    /// A desktop holding a window shows a line under its number, current or not, and nothing else
    /// of its cell changes.
    #[test]
    fn a_pager_cell_underlines_the_desktop_that_holds_a_window() {
        use crate::taskbar::{PagerButton, TaskbarCounts};
        crate::pins::fonts();
        let text = TextRenderer::load(&FontConfig::default());
        let counts = TaskbarCounts {
            pager: 3,
            ..TaskbarCounts::default()
        };
        let mut got = Vec::new();
        for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme0 = theme_for(interface);
            let start_text = match theme0.look.style() {
                Some(st) => TextRenderer::load(&st.start_text.font()),
                None => TextRenderer::load(&FontConfig::default()),
            };
            let shape = theme0.taskbar_shape();
            let l = TaskbarLayout::compute(&theme0.metrics, &shape, 600, true, counts, 40);
            for s in [1, 2] {
                let theme = theme0.scaled(s);
                let layout = l.scaled(s);
                let draw = |occupied: [bool; 3]| {
                    let mut st = empty_taskbar_state();
                    st.pager = (0..3)
                        .map(|i| PagerButton {
                            current: i == 0,
                            attention: false,
                            occupied: occupied[i],
                        })
                        .collect();
                    let mut c = Canvas::new(layout.width as u32, layout.height as u32);
                    draw_taskbar(&mut c, &theme, &text, &start_text, &layout, &st);
                    c
                };
                let (bare, lined) = (draw([false; 3]), draw([true, true, false]));
                let what = format!("{interface:?} s{s}");
                let size = theme.fonts.size_px;
                let tr = &text;
                for (i, r) in layout.pager.iter().enumerate() {
                    let label = if interface == Interface::Classic && i == 0 {
                        Rect::new(r.x + s, r.y + s, r.width, r.height)
                    } else {
                        *r
                    };
                    let line = crate::taskbar::pager_underline(tr, label, size, s);
                    assert!(
                        r.contains(line.x, line.y) && line.bottom() < r.bottom(),
                        "{what}"
                    );
                    let mut changed = 0;
                    for y in r.y..r.bottom() {
                        for x in r.x..r.right() {
                            if bare.get(x, y) != lined.get(x, y) {
                                assert!(
                                    line.contains(x, y),
                                    "{what} cell {i}: ({x}, {y}) is off the line"
                                );
                                changed += 1;
                            }
                        }
                    }
                    let want = if i < 2 { line.width * line.height } else { 0 };
                    assert_eq!(changed, want, "{what} cell {i}: the whole line and only it");
                }
                let first = layout.pager[0];
                let last = layout.pager[2];
                let cells = Rect::new(first.x, 0, last.right() - first.x, layout.height);
                got.push((what, crate::pins::fnv(&lined.copy_rect(cells))));
            }
        }
        crate::pins::check("look/pager_underline", &got);
    }

    #[test]
    fn redrawing_the_damage_gives_the_bar_a_full_draw_gives() {
        use crate::taskbar::{Attention, BarSpan, ClockText, Edge, TaskEntry, TaskProgress};
        use crate::taskbar::{TaskRow, TaskbarCounts, TaskbarHit};
        use std::sync::Arc;
        let text = TextRenderer::load(&FontConfig::default());
        let counts = TaskbarCounts {
            quick: 2,
            pager: 2,
            tasks: 3,
            tray: 2,
            show_desktop: true,
            ..TaskbarCounts::default()
        };
        let mut tray = Canvas::new(16, 16);
        tray.fill_rect(Rect::new(2, 2, 12, 12), Color::rgb(200, 40, 40));
        let tray: Arc<crate::icon::TrayIcon> = tray.into();
        let task = |t: &str| TaskEntry {
            title: t.into(),
            active: t == "Files",
            attention: Attention::None,
            icon: None,
            glow: None,
            keep: 0,
        };
        let base = || {
            let mut st = empty_taskbar_state();
            st.quick_icons = vec![None, None];
            st.pager = vec![Default::default(); 2];
            st.pager[0].current = true;
            st.tasks = ["Terminal", "Files", "Notes"].map(task).into();
            st.tray_icons = vec![None, Some(tray.clone())];
            st
        };
        type Change = fn(&mut TaskbarState);
        let change: Vec<(&str, Change)> = vec![
            ("Start held", |st| st.start_pressed = true),
            ("Start lit", |st| st.start_hot = true),
            ("Start focused", |st| {
                (st.start_pressed, st.start_focus) = (true, true)
            }),
            ("first lit", |st| st.task_hot = Some(0)),
            ("middle lit", |st| st.task_hot = Some(1)),
            ("last lit", |st| st.task_hot = Some(2)),
            ("spot moved", |st| {
                (st.task_hot, st.task_hot_x) = (Some(1), Some(30))
            }),
            ("held", |st| {
                (st.task_hot, st.task_pressed) = (Some(2), Some(2))
            }),
            ("focus moved on", |st| {
                st.tasks[1].active = false;
                st.tasks[2].active = true;
            }),
            ("flashing", |st| st.tasks[0].attention = Attention::FlashOn),
            ("retitled", |st| {
                st.tasks[1].title = "Files and folders".into()
            }),
            ("glowing", |st| {
                st.task_hot = Some(0);
                st.tasks[0].glow = Some(Color::rgb(40, 200, 90));
            }),
            ("progress", |st| {
                let p = TaskProgress {
                    fraction: 0.5,
                    paused: false,
                };
                st.task_progress = vec![None, Some(p), None];
            }),
            ("badge", |st| st.task_badge = vec![Some(3), None, None]),
            ("Quick Launch lit", |st| st.quick_hot = Some(1)),
            ("Quick Launch held", |st| st.quick_pressed = Some(0)),
            ("pager lit", |st| st.pager_hot = Some(1)),
            ("desktop holds a window", |st| st.pager[1].occupied = true),
            ("desktop switched", |st| {
                st.pager[0].current = false;
                st.pager[1].current = true;
            }),
            ("Show desktop lit", |st| st.show_desktop_hot = true),
            ("tray cell gone", |st| st.tray_icons[1] = None),
            ("tray cell drawn", |st| {
                st.tray_icons[0] = Some(Canvas::new(16, 16).into())
            }),
            ("clock", |st| st.clock = "00:01".into()),
            ("keyboard on a button", |st| {
                st.focus = Some(TaskbarHit::Task(1))
            }),
            ("clock and spot", |st| {
                st.clock = "00:02".into();
                (st.task_hot, st.task_hot_x) = (Some(0), Some(12));
            }),
        ];
        let many: Vec<&str> = vec!["Notes"; 30];
        let relaid: Vec<(&str, Vec<&str>, Vec<u8>)> = vec![
            (
                "added first",
                vec!["New", "Terminal", "Files", "Notes"],
                vec![1; 4],
            ),
            (
                "added in the middle",
                vec!["Terminal", "New", "Files", "Notes"],
                vec![1; 4],
            ),
            (
                "added last",
                vec!["Terminal", "Files", "Notes", "New"],
                vec![1; 4],
            ),
            ("closed first", vec!["Files", "Notes"], vec![1; 2]),
            (
                "closed in the middle",
                vec!["Terminal", "Notes"],
                vec![1; 2],
            ),
            ("closed last", vec!["Terminal", "Files"], vec![1; 2]),
            (
                "group grown",
                vec!["Terminal", "Files (2)", "Notes"],
                vec![1, 2, 1],
            ),
            ("more than fit", many, vec![1; 30]),
        ];
        for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme0 = theme_for(interface);
            let start_text = match theme0.look.style() {
                Some(st) => TextRenderer::load(&st.start_text.font()),
                None => TextRenderer::load(&FontConfig::default()),
            };
            let shape = theme0.taskbar_shape();
            for edge in [Edge::Bottom, Edge::Top, Edge::Left] {
                let span = BarSpan {
                    edge,
                    length: if edge.is_side() { 700 } else { 1000 },
                    thickness: if edge.is_side() {
                        120
                    } else {
                        theme0.metrics.taskbar_height
                    },
                };
                let clock = ClockText { time: 40, date: 60 };
                let l = TaskbarLayout::compute_on(
                    &theme0.metrics,
                    &shape,
                    span,
                    true,
                    counts,
                    clock,
                    Default::default(),
                );
                let relay = |stacks: &[u8]| {
                    let mut l = l.clone();
                    l.lay_tasks(&theme0.metrics, &shape, stacks, TaskRow::Shared);
                    l
                };
                assert!(
                    relay(&[1; 60]).more.is_some(),
                    "{interface:?} {edge:?}: a row or column out of room ends in a » cell"
                );
                for s in [1, 2] {
                    let theme = theme0.scaled(s);
                    let layout = l.scaled(s);
                    let whole = Rect::new(0, 0, layout.width, layout.height);
                    let draw = |st: &TaskbarState, l: &TaskbarLayout| {
                        let mut c = Canvas::new(l.width as u32, l.height as u32);
                        draw_taskbar(&mut c, &theme, &text, &start_text, l, st);
                        c
                    };
                    let redraw = |c: &mut Canvas, st: &TaskbarState, l: &TaskbarLayout, r: Rect| {
                        redraw_taskbar_within(c, &theme, &text, &start_text, l, st, r);
                    };
                    let damage =
                        |a: (&TaskbarState, &TaskbarLayout), b: (&TaskbarState, &TaskbarLayout)| {
                            taskbar_damage(&theme, &text, b.1, a.0.damage(b.0, a.1, b.1))
                        };
                    let what = format!("{interface:?} {edge:?} scale {s}");
                    let from = base();
                    let at_base = draw(&from, &layout);
                    let mut fresh = Canvas::new(layout.width as u32, layout.height as u32);
                    redraw(&mut fresh, &from, &layout, whole);
                    assert!(fresh.pixels == at_base.pixels, "{what}: a whole redraw");
                    assert_eq!(
                        damage((&from, &layout), (&base(), &layout)),
                        None,
                        "{what}: the same state"
                    );
                    let changed = change.iter().map(|(name, f)| {
                        let mut to = base();
                        f(&mut to);
                        (name.to_string(), to, layout.clone())
                    });
                    let relaid = relaid.iter().map(|(name, titles, stacks)| {
                        let mut to = base();
                        to.tasks = titles.iter().map(|t| task(t)).collect();
                        (name.to_string(), to, relay(stacks).scaled(s))
                    });
                    for (name, to, to_layout) in changed.chain(relaid) {
                        let want = draw(&to, &to_layout);
                        let mut over = at_base.clone();
                        redraw(&mut over, &to, &to_layout, whole);
                        assert!(
                            over.pixels == want.pixels,
                            "{what}: {name} over another bar"
                        );
                        for (a, b, pic, goal, way) in [
                            (
                                (&from, &layout),
                                (&to, &to_layout),
                                &at_base,
                                &want,
                                "there",
                            ),
                            ((&to, &to_layout), (&from, &layout), &want, &at_base, "back"),
                        ] {
                            let r = damage(a, b)
                                .unwrap_or_else(|| panic!("{what}: {name} {way}: no damage"));
                            let mut c = pic.clone();
                            redraw(&mut c, b.0, b.1, r);
                            assert!(c.pixels == goal.pixels, "{what}: {name} {way} in {r:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_change_damages_only_its_cells_and_their_neighbours() {
        use crate::taskbar::TaskbarHit;
        use crate::taskbar::{BarSpan, ClockText, Edge, TaskEntry, TaskRow, TaskbarCounts};
        use std::sync::Arc;
        let counts = TaskbarCounts {
            tasks: 4,
            tray: 1,
            ..TaskbarCounts::default()
        };
        let span = BarSpan {
            edge: Edge::Bottom,
            length: 1400,
            thickness: 30,
        };
        let lay = |span: BarSpan, counts: TaskbarCounts| {
            TaskbarLayout::compute_on(
                &Default::default(),
                &TaskbarShape::CLASSIC,
                span,
                true,
                counts,
                ClockText { time: 40, date: 60 },
                Default::default(),
            )
        };
        let l = lay(span, counts);
        let relay = |stacks: &[u8]| {
            let mut r = l.clone();
            r.lay_tasks(
                &Default::default(),
                &TaskbarShape::CLASSIC,
                stacks,
                TaskRow::Shared,
            );
            r
        };
        let base = || {
            let mut st = empty_taskbar_state();
            st.tasks = (0..4)
                .map(|i| TaskEntry {
                    title: format!("{i}"),
                    active: false,
                    attention: Default::default(),
                    icon: None,
                    glow: None,
                    keep: 0,
                })
                .collect();
            st.tray_icons = vec![None];
            st
        };
        let damage = |f: &dyn Fn(&mut TaskbarState)| {
            let mut st = base();
            f(&mut st);
            base().damage(&st, &l, &l)
        };
        let cells = |a: usize, b: usize| Some(l.tasks[a].union(&l.tasks[b]));
        assert_eq!(damage(&|_| {}), StateDamage::default(), "nothing changed");
        let lit = damage(&|st| st.task_hot = Some(2));
        assert_eq!(lit.cells, cells(1, 3), "a lit button and its neighbours");
        assert!(!lit.start, "Start stays");
        let first = damage(&|st| st.task_hot = Some(0));
        assert_eq!(
            first.cells,
            cells(0, 1),
            "the first button has no neighbour before"
        );
        let clock = damage(&|st| st.clock = "00:01".into());
        assert_eq!(clock.cells, Some(l.clock), "the clock");
        let start = damage(&|st| st.start_hot = true);
        assert_eq!((start.start, start.cells), (true, None), "Start alone");
        let icon = Some(Arc::new(Canvas::new(1, 1)));
        let (mut a, mut b) = (base(), base());
        a.start_icon = icon.clone();
        b.start_icon = Some(Arc::new(Canvas::new(1, 1)));
        assert!(
            a.damage(&b, &l, &l).start,
            "another icon, even an equal one"
        );
        b.start_icon = icon;
        assert_eq!(
            a.damage(&b, &l, &l),
            StateDamage::default(),
            "the same icon"
        );
        let focus = damage(&|st| st.focus = Some(TaskbarHit::Clock));
        let whole = Rect::new(0, 0, l.width, l.height);
        assert_eq!(
            focus.cells,
            Some(whole),
            "the keyboard's ring redraws the bar"
        );

        let relaid = |titles: &[usize], stacks: &[u8]| {
            let mut st = base();
            st.tasks = titles
                .iter()
                .map(|&i| base().tasks.swap_remove(i))
                .collect();
            let to = relay(stacks);
            (base().damage(&st, &l, &to), to)
        };
        let (added, five) = relaid(&[0, 1, 2, 3, 3], &[1; 5]);
        assert_eq!(five.tasks[..4], l.tasks[..], "four buttons stay put");
        assert_eq!(
            added,
            StateDamage {
                start: false,
                cells: Some(l.tasks[3].union(&five.tasks[4])),
            },
            "a button added last and its neighbour"
        );
        let (closed, _) = relaid(&[1, 2, 3], &[1; 3]);
        assert_eq!(
            closed.cells,
            cells(0, 3),
            "a button closed first moves every button past it"
        );
        let (closed, _) = relaid(&[0, 1, 2], &[1; 3]);
        assert_eq!(
            closed.cells,
            cells(2, 3),
            "a button closed last and its neighbour"
        );
        let (grown, _) = relaid(&[0, 1, 2, 3], &[1, 2, 1, 1]);
        assert_eq!(grown.cells, cells(0, 2), "a group grown and its neighbours");
        let shrunk = relaid(&[0; 12], &[1; 12]).0.cells.expect("damage");
        assert!(
            shrunk.x <= l.tasks[0].x && shrunk.right() < l.tray[0].x,
            "buttons shrunk to fit redraw the task row alone: {shrunk:?}"
        );
        let wider = BarSpan {
            length: 1500,
            ..span
        };
        let quick = TaskbarCounts { quick: 1, ..counts };
        for (other, why) in [
            (lay(wider, counts), "a longer bar"),
            (lay(span, quick), "a Quick Launch button added"),
        ] {
            assert_eq!(
                base().damage(&base(), &l, &other),
                StateDamage {
                    start: true,
                    cells: Some(Rect::new(0, 0, other.width, other.height)),
                },
                "{why} redraws the bar and Start"
            );
        }
    }

    #[test]
    fn a_focused_tray_arrow_draws_lit_with_the_tray_s_focus_ring() {
        use crate::taskbar::TaskbarCounts;
        let text = TextRenderer::load(&FontConfig::default());
        let counts = TaskbarCounts {
            tray: 1,
            hidden: 2,
            chevron: true,
            ..TaskbarCounts::default()
        };
        for interface in [Interface::Classic, Interface::Blue] {
            let theme = theme_for(interface);
            let l = TaskbarLayout::compute(
                &theme.metrics,
                &theme.taskbar_shape(),
                800,
                true,
                counts,
                40,
            );
            assert!(l.tray_arrow, "{interface:?}");
            let draw = |st: &TaskbarState| {
                let mut c = Canvas::new(800, l.height as u32);
                draw_taskbar(&mut c, &theme, &text, &text, &l, st);
                c
            };
            let mut focused = empty_taskbar_state();
            focused.focus = Some(crate::taskbar::TaskbarHit::Chevron);
            let mut lit = empty_taskbar_state();
            lit.chevron.hot = true;
            let mut want = draw(&lit);
            let ring = crate::taskbarfocus::focus_ring(&l, crate::taskbar::TaskbarHit::Chevron, 1);
            let ink = match &theme.look {
                Look::Classic => theme.colors.button_text,
                Look::Styled(st) => st.bar_text,
            };
            classic::widgets::draw_focus_ring(&mut want, ring.expect("the arrow's ring"), 1, ink);
            assert!(
                draw(&focused).pixels == want.pixels,
                "{interface:?}: focus draws the arrow lit, ringed as a tray icon is"
            );
        }
    }

    #[test]
    fn draw_taskbar_dispatches_by_look() {
        use crate::taskbar::TaskbarCounts;
        let text = TextRenderer::load(&FontConfig::default());
        let counts = TaskbarCounts::default();
        let state = empty_taskbar_state();

        let classic = Theme::default();
        let cl_layout = TaskbarLayout::compute(
            &classic.metrics,
            &crate::taskbar::TaskbarShape::CLASSIC,
            800,
            true,
            counts,
            40,
        );
        let mut c1 = Canvas::new(800, 30);
        draw_taskbar(&mut c1, &classic, &text, &text, &cl_layout, &state);
        let mut want1 = Canvas::new(800, 30);
        classic::taskbar::draw_taskbar(&mut want1, &classic, &text, &cl_layout, &state);
        assert_eq!(c1.get(400, 15), want1.get(400, 15));

        let blue = theme_for(Interface::Blue);
        let style = blue.look.style().unwrap();
        let start_text = TextRenderer::load(&style.start_text.font());
        let bl_layout =
            TaskbarLayout::compute(&blue.metrics, &style.taskbar, 800, true, counts, 40);
        let mut c2 = Canvas::new(800, 30);
        draw_taskbar(&mut c2, &blue, &text, &start_text, &bl_layout, &state);
        let mut want2 = Canvas::new(800, 30);
        style_taskbar::draw_taskbar(
            &mut want2,
            style,
            &blue,
            &text,
            &start_text,
            &bl_layout,
            &state,
        );
        assert_eq!(c2.get(400, 15), want2.get(400, 15));
    }

    #[test]
    fn the_start_menu_stands_on_a_glass_bar_and_reaches_4_px_into_the_others() {
        use crate::taskbar::{Edge, StartMenuDock};
        let glass = theme_for(Interface::Glass).taskbar_shape();
        let small = crate::glass::small_bar_style(&Default::default()).taskbar;
        for (shape, bar_top, what) in [(glass, 1040, "Glass"), (small, 1050, "small Glass")] {
            let dock = shape.start_menu;
            let top = dock.menu_at(Edge::Bottom, (bar_top, 1080), 500);
            assert_eq!(
                top + 500,
                bar_top,
                "{what}: the menu's foot is the bar's top"
            );
            assert_eq!(
                dock.shadow_floor(Edge::Bottom),
                Some(0),
                "{what}: the menu casts no shadow"
            );
            assert_eq!(
                dock.submenu_shadow_floor(Edge::Bottom, bar_top, top + 100),
                Some(400),
                "{what}: a submenu's shadow stops at the bar's top"
            );
        }
        for (shape, what) in [
            (theme_for(Interface::Classic).taskbar_shape(), "Classic"),
            (theme_for(Interface::Blue).taskbar_shape(), "Blue"),
        ] {
            let dock = shape.start_menu;
            assert_eq!(dock, StartMenuDock::Into(4), "{what}");
            let top = dock.menu_at(Edge::Bottom, (1050, 1080), 500);
            assert_eq!(
                top + 500,
                1054,
                "{what}: the menu's foot is 4 px into the bar"
            );
            assert_eq!(
                dock.shadow_floor(Edge::Bottom),
                None,
                "{what}: the shadow falls on the bar"
            );
            assert_eq!(
                dock.submenu_shadow_floor(Edge::Bottom, 1050, top + 100),
                None,
                "{what}: a submenu's shadow falls on the bar"
            );
        }
    }

    #[test]
    fn under_a_top_bar_the_start_menu_hangs_from_its_foot_with_all_its_shadow() {
        use crate::taskbar::{Edge, StartMenuDock};
        let glass = theme_for(Interface::Glass).taskbar_shape().start_menu;
        assert_eq!(
            glass.menu_at(Edge::Top, (0, 40), 500),
            40,
            "Glass: the menu's top is the bar's foot"
        );
        for (i, foot, what) in [
            (Interface::Classic, 28, "Classic"),
            (Interface::Blue, 30, "Blue"),
        ] {
            let dock = theme_for(i).taskbar_shape().start_menu;
            assert_eq!(
                dock.menu_at(Edge::Top, (0, foot), 500),
                foot - 4,
                "{what}: its top 4 px up into the bar"
            );
        }
        for dock in [StartMenuDock::Into(4), StartMenuDock::OnTop] {
            assert_eq!(
                dock.shadow_floor(Edge::Top),
                None,
                "{dock:?}: its whole shadow shows"
            );
            assert_eq!(
                dock.submenu_shadow_floor(Edge::Top, 0, 140),
                None,
                "{dock:?}: a submenu's too"
            );
        }
    }

    #[test]
    fn a_theme_paints_with_its_colours_look_and_scale() {
        let mut theme = theme_for(Interface::Blue);
        theme.scale = 2;
        let p = theme.paint();
        assert!(
            std::ptr::eq(p.cs, &theme.colors),
            "Paint borrows the theme's colours"
        );
        assert!(
            *p.look == theme.look,
            "Paint carries the theme's look (Blue)"
        );
        assert_eq!(p.s, 2, "Paint carries the theme's scale 2");
    }

    #[test]
    fn a_default_theme_paints_classic() {
        let theme = Theme::default();
        assert!(
            *theme.paint().look == Look::Classic,
            "the default theme paints Classic"
        );
    }

    /// Classic, every Blue scheme, Glass light and dark and the Square frame, by name.
    fn windowed_themes() -> Vec<(String, Theme)> {
        use crate::glass::{Frame, Mode, Settings};
        use crate::interfaces::{blue_theme, theme_with};
        let mut all = vec![("classic".to_string(), Theme::default())];
        for v in crate::blue::Variant::ALL {
            all.push((format!("blue {v:?}"), blue_theme(v)));
        }
        for (name, mode, frame) in [
            ("glass light", Mode::Light, Frame::Rounded),
            ("glass dark", Mode::Dark, Frame::Rounded),
            ("glass square", Mode::Light, Frame::Square),
        ] {
            let s = Settings {
                mode,
                frame,
                ..Settings::default()
            };
            let t = theme_with(Interface::Glass, crate::blue::Variant::Blue, false, &s);
            all.push((name.to_string(), t));
        }
        all
    }

    /// A windowed dialog's frame round a 240x60 client at scale `s`, untitled so no font shows.
    fn windowed_frame(
        theme: &Theme,
        s: i32,
        active: bool,
        hot: Option<CaptionButton>,
        pressed: Option<CaptionButton>,
    ) -> (Canvas, FrameGeometry) {
        let g = FrameGeometry::layout(&theme.metrics, 240, 60, false, Chrome::WINDOWED_DIALOG)
            .scaled(s);
        let theme = theme.scaled(s);
        let text = loaded(theme.fonts.clone());
        let st = FrameState {
            title: "",
            active,
            maximized: false,
            pressed,
            glow: Glow::lit(hot),
            icon: None,
            tabbed: false,
        };
        let mut c = Canvas::new(g.total.0 as u32, g.total.1 as u32);
        draw_dialog_frame(&mut c, &theme, &text, &g, &st, Interaction::Idle);
        (c, g)
    }

    use crate::pins::fnv;

    const MIN: Option<CaptionButton> = Some(CaptionButton::Minimize);
    const CLOSE: Option<CaptionButton> = Some(CaptionButton::Close);

    /// A 600 px bar on `edge` whose Quick Launch band, dragged to 60 px (a row of cells down a
    /// side bar), hides some of its five buttons behind the »: the bar with the » in `cell` and without it, at scale `s`.
    fn quick_more_bar(
        interface: Interface,
        edge: crate::taskbar::Edge,
        s: i32,
        cell: crate::taskbar::PopupCell,
    ) -> (Canvas, Canvas, TaskbarLayout) {
        use crate::taskbar::{Bands, BarSpan, ClockText, TaskbarCounts};
        let base = theme_for(interface);
        let t = if edge.is_side() {
            base.taskbar_shape().side_default(&base.metrics)
        } else {
            base.metrics.taskbar_height
        };
        let span = BarSpan {
            edge,
            length: 600,
            thickness: t,
        };
        let counts = TaskbarCounts {
            quick: 5,
            ..TaskbarCounts::default()
        };
        let bands = Bands {
            tasks_first: false,
            first_width: Some(if edge.is_side() { 30 } else { 60 }),
        };
        let shape = base.taskbar_shape();
        let l = TaskbarLayout::compute_on(
            &base.metrics,
            &shape,
            span,
            false,
            counts,
            ClockText::default(),
            bands,
        )
        .scaled(s);
        let theme = base.scaled(s);
        let text = TextRenderer::load(&FontConfig::default());
        let draw = |l: &TaskbarLayout, cell| {
            let mut st = empty_taskbar_state();
            st.quick_more = cell;
            let mut c = Canvas::new(l.width as u32, l.height as u32);
            draw_taskbar(&mut c, &theme, &text, &text, l, &st);
            c
        };
        let mut bare = l.clone();
        bare.quick_more = None;
        (draw(&l, cell), draw(&bare, cell), l)
    }

    fn quick_more_cells() -> [(&'static str, crate::taskbar::PopupCell); 3] {
        use crate::taskbar::PopupCell;
        let hot = PopupCell {
            hot: true,
            ..PopupCell::default()
        };
        let open = PopupCell {
            open: true,
            ..PopupCell::default()
        };
        [("rest", PopupCell::default()), ("hot", hot), ("open", open)]
    }

    #[test]
    fn the_quick_launch_more_cell_pins_in_every_look_and_state_at_scale_1_and_2() {
        let mut got = Vec::new();
        for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for s in [1, 2] {
                let mut drawn = Vec::new();
                for (name, cell) in quick_more_cells() {
                    let (c, _, l) =
                        quick_more_bar(interface, crate::taskbar::Edge::Bottom, s, cell);
                    let r = l
                        .quick_more
                        .expect("a 60 px band shows two buttons and the »");
                    let cut = c.copy_rect(r);
                    assert!(
                        !drawn.contains(&fnv(&cut)),
                        "{interface:?} {name} {s}: each state draws its own cell"
                    );
                    drawn.push(fnv(&cut));
                    got.push((format!("{interface:?} {name} {s}"), fnv(&cut)));
                }
            }
        }
        crate::pins::check("look/quick_more", &got);
    }

    #[test]
    fn the_task_rows_more_cell_pins_in_every_look_and_state_at_scale_1_and_2() {
        use crate::taskbar::{
            Attention, Bands, BarSpan, ClockText, Edge, PopupCell, TaskRow, TaskbarCounts,
        };
        let text = TextRenderer::load(&FontConfig::default());
        let mut got = Vec::new();
        let olive = crate::interfaces::blue_theme(crate::blue::Variant::Olive);
        let mut bars: Vec<(String, Theme, Edge)> = Vec::new();
        for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
            bars.push((format!("{interface:?}"), theme_for(interface), Edge::Bottom));
            bars.push((
                format!("{interface:?} Top"),
                theme_for(interface),
                Edge::Top,
            ));
        }
        bars.push(("Blue Olive".into(), olive, Edge::Bottom));
        for (label, base, edge) in bars {
            let shape = base.taskbar_shape();
            let span = BarSpan {
                edge,
                length: 600,
                thickness: base.metrics.taskbar_height,
            };
            let counts = TaskbarCounts {
                tasks: 30,
                ..TaskbarCounts::default()
            };
            let mut l1 = TaskbarLayout::compute_on(
                &base.metrics,
                &shape,
                span,
                true,
                counts,
                ClockText::default(),
                Bands::default(),
            );
            l1.lay_tasks(&base.metrics, &shape, &[1; 30], TaskRow::Icons);
            for s in [1, 2] {
                let (l, theme) = (l1.scaled(s), base.scaled(s));
                let r = l.more.expect("thirty icons overrun a 600 px row");
                let draw = |cell| {
                    let mut st = empty_taskbar_state();
                    st.more = cell;
                    let mut c = Canvas::new(l.width as u32, l.height as u32);
                    draw_taskbar(&mut c, &theme, &text, &text, &l, &st);
                    fnv(&c.copy_rect(r))
                };
                let asks = |attention, open| PopupCell {
                    attention,
                    open,
                    ..PopupCell::default()
                };
                let cells = quick_more_cells().into_iter().chain([
                    ("attention", asks(Attention::Steady, false)),
                    ("attention dark", asks(Attention::FlashOff, false)),
                ]);
                let mut drawn = Vec::new();
                for (name, cell) in cells {
                    let cut = draw(cell);
                    let classic_hot = label.starts_with("Classic") && name == "hot";
                    if name == "attention dark" {
                        assert_eq!(
                            cut, drawn[0],
                            "{label} {s}: a flash's dark half draws at rest"
                        );
                        continue;
                    }
                    assert!(
                        classic_hot || !drawn.contains(&cut),
                        "{label} {name} {s}: each state draws its own cell"
                    );
                    drawn.push(cut);
                    got.push((format!("{label} {name} {s}"), cut));
                }
                assert_eq!(
                    draw(asks(Attention::Steady, true)),
                    drawn[2],
                    "{label} {s}: an open menu wins over attention"
                );
            }
        }
        crate::pins::check("look/task_more", &got);
    }

    #[test]
    fn a_task_button_too_narrow_for_two_letters_shows_its_icon_alone_centred() {
        use crate::taskbar::{TaskEntry, TaskRow, TaskbarCounts};
        crate::pins::fonts();
        let red = Color::rgb(200, 40, 40);
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let base = theme_for(i);
            let text = TextRenderer::load(&base.fonts);
            let shape = base.taskbar_shape();
            let counts = TaskbarCounts {
                tasks: 2,
                ..TaskbarCounts::default()
            };
            let mut l1 = TaskbarLayout::compute(&base.metrics, &shape, 1400, true, counts, 60);
            l1.lay_tasks(&base.metrics, &shape, &[1, 1], TaskRow::AtLeast(1));
            for s in [1, 2] {
                let theme = base.scaled(s);
                let mut l = l1.scaled(s);
                let icon_px = shape.task_icon * s;
                let mut icon = Canvas::new(icon_px as u32, icon_px as u32);
                icon.fill_rect(Rect::new(0, 0, icon_px, icon_px), red);
                let icon = std::sync::Arc::new(icon);
                let draw = |l: &TaskbarLayout, titles: [&str; 2]| {
                    let mut st = empty_taskbar_state();
                    st.tasks = (titles.iter())
                        .map(|t| TaskEntry {
                            title: (*t).to_string(),
                            active: false,
                            attention: crate::taskbar::Attention::None,
                            icon: Some(icon.clone()),
                            glow: None,
                            keep: 0,
                        })
                        .collect();
                    let mut c = Canvas::new(l.width as u32, l.height as u32);
                    draw_taskbar(&mut c, &theme, &text, &text, l, &st);
                    c
                };
                let cut = |c: &Canvas, l: &TaskbarLayout, k: usize| c.copy_rect(l.tasks[k]);
                let first =
                    |l: &TaskbarLayout, title| fnv(&cut(&draw(l, [title, "Notepad"]), l, 0));
                assert_ne!(
                    first(&l, "Wombat"),
                    first(&l, "Walrus"),
                    "{i:?} {s}: a roomy button shows its title"
                );
                for t in &mut l.tasks[..2] {
                    t.width = 46 * s;
                }
                l.tasks[1].x = l.tasks[0].right() + 4 * s;
                assert_eq!(
                    first(&l, "Wombat"),
                    first(&l, "Walrus"),
                    "{i:?} {s}: a narrow one shows none"
                );
                let a = cut(&draw(&l, ["Wombat", "Notepad"]), &l, 0);
                let reds: Vec<(i32, i32)> = (0..a.height as i32)
                    .flat_map(|y| (0..a.width as i32).map(move |x| (x, y)))
                    .filter(|&(x, y)| a.get(x, y) == red.argb())
                    .collect();
                let left = reds.iter().map(|p| p.0).min().expect("the icon is drawn");
                let right = a.width as i32 - 1 - reds.iter().map(|p| p.0).max().unwrap();
                assert!(
                    (left - right).abs() <= 2 * s,
                    "{i:?} {s}: the icon is centred, {left} px left and {right} px right"
                );
                got.push((format!("{i:?} {s}"), fnv(&a)));
            }
        }
        crate::pins::check("look/task_button_icon_alone", &got);
    }

    #[test]
    fn an_icon_button_for_two_windows_shows_a_second_button_behind_it() {
        use crate::taskbar::{TaskEntry, TaskRow, TaskbarCounts};
        crate::pins::fonts();
        let red = Color::rgb(200, 40, 40);
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let base = theme_for(i);
            let text = TextRenderer::load(&base.fonts);
            let shape = base.taskbar_shape();
            let counts = TaskbarCounts {
                tasks: 2,
                ..TaskbarCounts::default()
            };
            let mut one = TaskbarLayout::compute(&base.metrics, &shape, 800, true, counts, 60);
            let mut two = one.clone();
            one.lay_tasks(&base.metrics, &shape, &[1, 1], TaskRow::Icons);
            two.lay_tasks(&base.metrics, &shape, &[1, 2], TaskRow::Icons);
            assert_eq!(one.tasks[0], two.tasks[0], "{i:?}");
            assert_eq!(
                two.tasks[1].width,
                one.tasks[1].width + shape.stack_room,
                "{i:?}: the second button takes the look's room for the edge behind"
            );
            for s in [1, 2] {
                let theme = base.scaled(s);
                let icon_px = shape.task_icon * s;
                let mut icon = Canvas::new(icon_px as u32, icon_px as u32);
                icon.fill_rect(Rect::new(0, 0, icon_px, icon_px), red);
                let icon = std::sync::Arc::new(icon);
                for active in [false, true] {
                    let draw = |l: &TaskbarLayout| {
                        let mut st = empty_taskbar_state();
                        st.tasks = [false, active]
                            .into_iter()
                            .map(|active| TaskEntry {
                                title: "Notepad".into(),
                                active,
                                attention: crate::taskbar::Attention::None,
                                icon: Some(icon.clone()),
                                glow: None,
                                keep: 0,
                            })
                            .collect();
                        let mut c = Canvas::new(l.width as u32, l.height as u32);
                        draw_taskbar(&mut c, &theme, &text, &text, l, &st);
                        c
                    };
                    let (l1, l2) = (one.scaled(s), two.scaled(s));
                    let (a, b) = (draw(&l1), draw(&l2));
                    let at = format!("{i:?} {s} active {active}");
                    assert_eq!(
                        a.copy_rect(l1.tasks[0]).pixels,
                        b.copy_rect(l1.tasks[0]).pixels,
                        "{at}: a button for one window is drawn as before"
                    );
                    let slot = b.copy_rect(l2.tasks[1]);
                    assert_ne!(
                        a.copy_rect(l2.tasks[1]).pixels,
                        slot.pixels,
                        "{at}: two windows draw a second button behind"
                    );
                    let reds = slot.pixels.iter().filter(|&&p| p == red.argb()).count();
                    assert_eq!(reds as i32, icon_px * icon_px, "{at}: the icon shows whole");
                    got.push((at, fnv(&slot)));
                }
            }
        }
        crate::pins::check("look/task_stack_icons", &got);
    }

    #[test]
    fn at_150_percent_text_task_buttons_widen_with_their_titles() {
        use crate::taskbar::{TaskEntry, TaskbarCounts};
        crate::pins::fonts();
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let widest = theme_for(i).metrics.task_button_max_width;
            let base = theme_for(i).with_text_size(150);
            assert_eq!(
                base.metrics.task_button_max_width,
                base.text.len(widest),
                "{i:?}: the widest task button grows with the text"
            );
            let text = TextRenderer::load(&base.fonts);
            let style = base.look.style();
            let start_text = style.map_or_else(
                || TextRenderer::load(&base.fonts),
                |st| TextRenderer::load(&st.start_text.font()),
            );
            let shape = base.taskbar_shape();
            let counts = TaskbarCounts {
                tasks: 4,
                ..TaskbarCounts::default()
            };
            let l = TaskbarLayout::compute(&base.metrics, &shape, 1400, true, counts, 60);
            if !l.icons_only {
                for r in &l.tasks {
                    assert_eq!(
                        r.width, base.metrics.task_button_max_width,
                        "{i:?}: a roomy bar gives each button its widest"
                    );
                }
            }
            let mut st = empty_taskbar_state();
            st.tasks = [
                "Reprise Settings",
                "Sounds and Audio",
                "Date and Time",
                "Notepad",
            ]
            .iter()
            .map(|t| TaskEntry {
                title: (*t).to_string(),
                active: *t == "Notepad",
                attention: crate::taskbar::Attention::None,
                icon: None,
                glow: None,
                keep: 0,
            })
            .collect();
            for s in [1, 2] {
                let (theme, l) = (base.scaled(s), l.scaled(s));
                let mut c = Canvas::new(l.width as u32, l.height as u32);
                draw_taskbar(&mut c, &theme, &text, &start_text, &l, &st);
                got.push((format!("{i:?} {s}"), fnv(&c)));
            }
        }
        crate::pins::check("look/task_buttons_150", &got);
    }

    #[test]
    fn an_opaque_glass_bar_inks_its_labels_black_in_light_mode_and_white_in_dark() {
        use crate::glass::{Mode, Settings};
        use crate::taskbar::{TaskEntry, TaskbarCounts};
        crate::pins::fonts();
        let text = TextRenderer::load(&FontConfig::default());
        let mut got = Vec::new();
        for (mode, want) in [
            (Mode::Light, Color::rgb(0, 0, 0)),
            (Mode::Dark, Color::rgb(0xFF, 0xFF, 0xFF)),
        ] {
            let g = Settings {
                mode,
                transparency: false,
                ..Settings::default()
            };
            let base = crate::interfaces::theme_with(
                Interface::Glass,
                crate::blue::Variant::Blue,
                false,
                &g,
            );
            let style = base.look.style().unwrap();
            assert_eq!(style.bar_text, want, "{mode:?}");
            let counts = TaskbarCounts {
                tasks: 2,
                ..TaskbarCounts::default()
            };
            let l = TaskbarLayout::compute(&base.metrics, &style.taskbar, 600, true, counts, 60);
            let mut st = empty_taskbar_state();
            st.tasks = ["Calculator", "Notepad"]
                .iter()
                .map(|t| TaskEntry {
                    title: (*t).to_string(),
                    active: *t == "Notepad",
                    attention: crate::taskbar::Attention::None,
                    icon: None,
                    glow: None,
                    keep: 0,
                })
                .collect();
            for s in [1, 2] {
                let (theme, l) = (base.scaled(s), l.scaled(s));
                let mut c = Canvas::new(l.width as u32, l.height as u32);
                draw_taskbar(&mut c, &theme, &text, &text, &l, &st);
                got.push((format!("{mode:?} {s}"), fnv(&c)));
            }
        }
        crate::pins::check("look/glass_opaque_bar_labels", &got);
    }

    #[test]
    fn an_opaque_glass_bar_inks_symbolic_tray_icons_like_its_labels_and_keeps_colour_ones() {
        use crate::glass::{Mode, Settings};
        use crate::taskbar::TaskbarCounts;
        crate::pins::fonts();
        let text = TextRenderer::load(&FontConfig::default());
        let red = Color::rgb(200, 40, 40);
        // A square of `ink` under a half-covered rim row.
        let icon = |px: i32, ink: Color| {
            let mut c = Canvas::new(px as u32, px as u32);
            let k = px / 16;
            c.fill_rect(Rect::new(4 * k, 4 * k, 8 * k, 8 * k), ink);
            let rim = crate::icon::premultiply(0x8000_0000 | (ink.argb() & 0xFF_FFFF));
            for x in 3 * k..13 * k {
                c.pixels[(3 * k * px + x) as usize] = rim;
            }
            std::sync::Arc::new(c.into())
        };
        let mut got = Vec::new();
        for (mode, ink) in [
            (Mode::Light, Color::rgb(0, 0, 0)),
            (Mode::Dark, Color::rgb(0xFF, 0xFF, 0xFF)),
        ] {
            let g = Settings {
                mode,
                transparency: false,
                ..Settings::default()
            };
            let base = crate::interfaces::theme_with(
                Interface::Glass,
                crate::blue::Variant::Blue,
                false,
                &g,
            );
            let counts = TaskbarCounts {
                tray: 3,
                ..TaskbarCounts::default()
            };
            let style = base.look.style().unwrap();
            let l = TaskbarLayout::compute(&base.metrics, &style.taskbar, 400, true, counts, 60);
            for s in [1, 2] {
                let (theme, l) = (base.scaled(s), l.scaled(s));
                let mut st = empty_taskbar_state();
                st.tray_icons = [Color::rgb(0xFF, 0xFF, 0xFF), Color::rgb(0, 0, 0), red]
                    .map(|c| Some(icon(16 * s, c)))
                    .into();
                let mut c = Canvas::new(l.width as u32, l.height as u32);
                draw_taskbar(&mut c, &theme, &text, &text, &l, &st);
                let at = |cell: usize| {
                    let r = l.tray[cell];
                    c.get(r.x + 8 * s, r.y + 8 * s)
                };
                for cell in [0, 1] {
                    assert_eq!(at(cell), ink.argb(), "{mode:?} {s}: symbolic icon {cell}");
                }
                assert_eq!(at(2), red.argb(), "{mode:?} {s}: the colour icon");
                got.push((format!("{mode:?} {s}"), fnv(&c)));
            }
        }
        crate::pins::check("look/glass_opaque_tray_ink", &got);
    }

    #[test]
    fn a_dark_glyph_task_or_quick_launch_icon_takes_the_label_ink_over_it() {
        use crate::glass::{Settings, Style};
        use crate::style::{Part, State};
        use crate::taskbar::{TaskEntry, TaskbarCounts};
        crate::pins::fonts();
        let text = TextRenderer::load(&FontConfig::default());
        let glyph_ink = Color::rgb(0x23, 0x26, 0x29);
        let glyph = |px: i32| {
            let mut c = Canvas::new(px as u32, px as u32);
            let k = px / 16;
            c.fill_rect(Rect::new(2 * k, 3 * k, 12 * k, 10 * k), glyph_ink);
            c
        };
        let glass = |style| {
            let g = Settings {
                style,
                ..Settings::default()
            };
            crate::interfaces::theme_with(Interface::Glass, crate::blue::Variant::Blue, false, &g)
        };
        let mut got = Vec::new();
        for (name, base) in [
            ("Glass", glass(Style::Glass)),
            ("Onyx", glass(Style::Onyx)),
            ("Blue", theme_for(Interface::Blue)),
        ] {
            let look = base.look.style().unwrap();
            let counts = TaskbarCounts {
                quick: 1,
                tasks: 2,
                ..TaskbarCounts::default()
            };
            let l = TaskbarLayout::compute(&base.metrics, &look.taskbar, 600, true, counts, 60);
            let ink = |st| {
                look.text_color(Part::TaskButton, st)
                    .unwrap_or(look.bar_text)
            };
            for st in [State::Normal, State::Checked] {
                assert_ne!(ink(st), glyph_ink, "{name} {st:?}: a button's ink");
            }
            assert_ne!(look.bar_text, glyph_ink, "{name}: the bar's ink");
            for s in [1, 2] {
                let (theme, l) = (base.scaled(s), l.scaled(s));
                let px = look.taskbar.task_icon * s;
                let draw = |icons: [Canvas; 3]| {
                    let [quick, calc, notepad] = icons.map(|c| Some(std::sync::Arc::new(c)));
                    let mut st = empty_taskbar_state();
                    st.quick_icons = vec![quick];
                    st.tasks = [("Calculator", calc), ("Notepad", notepad)]
                        .into_iter()
                        .map(|(t, icon)| TaskEntry {
                            title: t.to_string(),
                            active: t == "Notepad",
                            attention: crate::taskbar::Attention::None,
                            icon,
                            glow: None,
                            keep: 0,
                        })
                        .collect();
                    let mut c = Canvas::new(l.width as u32, l.height as u32);
                    draw_taskbar(&mut c, &theme, &text, &text, &l, &st);
                    c
                };
                let drawn = draw([glyph(px), glyph(px), glyph(px)]);
                let inked = [look.bar_text, ink(State::Normal), ink(State::Checked)]
                    .map(|i| crate::icon::inked(&glyph(px), i));
                assert!(
                    drawn.pixels == draw(inked).pixels,
                    "{name} {s}: each glyph in its cell's label ink"
                );
                got.push((format!("{name} {s}"), fnv(&drawn)));
            }
        }
        crate::pins::check("look/glass_glyph_task_ink", &got);
    }

    #[test]
    fn the_quick_launch_more_cell_is_a_quick_button_face_under_the_double_chevron_on_every_edge() {
        use crate::taskbar::{Edge, draw_more};
        for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
                for s in [1, 2] {
                    let theme = theme_for(interface).scaled(s);
                    for (name, cell) in quick_more_cells() {
                        let (c, mut want, l) = quick_more_bar(interface, edge, s, cell);
                        let r = l.quick_more.expect("a short band ends in a »");
                        assert!(l.quick.len() < 5, "{interface:?} {edge:?}");
                        match &theme.look {
                            Look::Classic => {
                                let cs = &theme.colors;
                                let o = if cell.open {
                                    want.edge_t(r, EdgeStyle::ThinSunken, cs, s);
                                    s
                                } else {
                                    if cell.hot {
                                        want.edge_t(r, EdgeStyle::ThinRaised, cs, s);
                                    }
                                    0
                                };
                                let at = Rect::new(r.x + o, r.y + o, r.width, r.height);
                                draw_more(&mut want, at, cs.button_text, s);
                            }
                            Look::Styled(st) => {
                                let part = crate::style::Part::TaskButton;
                                let lit = match (cell.open, cell.hot) {
                                    (true, _) => Some(crate::style::State::Checked),
                                    (false, true) => Some(crate::style::State::Hot),
                                    _ => None,
                                };
                                if let Some(l) = lit {
                                    st.draw(&mut want, r, part, l, s);
                                }
                                let ink = lit
                                    .and_then(|l| st.text_color(part, l))
                                    .unwrap_or(st.bar_text);
                                draw_more(&mut want, r, ink, s);
                            }
                        }
                        assert!(
                            c.copy_rect(r) == want.copy_rect(r),
                            "{interface:?} {edge:?} {name} at scale {s}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn windowed_dialog_frames_pin_in_every_look_at_scale_1_and_2() {
        let mut got = Vec::new();
        for (name, theme) in windowed_themes() {
            for s in [1, 2] {
                for (state, active, hot, pressed) in [
                    ("rest", true, None, None),
                    ("inactive", false, None, None),
                    ("minimize hot", true, MIN, None),
                    ("minimize pressed", true, None, MIN),
                    ("close hot", true, CLOSE, None),
                ] {
                    let (c, _) = windowed_frame(&theme, s, active, hot, pressed);
                    got.push((format!("{name} {state} {s}"), fnv(&c)));
                }
            }
        }
        crate::pins::check("look/windowed_dialog_frame", &got);
    }

    /// A window rolled up to its caption: the frame round a 240 px wide client of no height, so
    /// the bottom border closes right under the caption, untitled.
    #[test]
    fn rolled_up_window_frames_pin_in_every_look_at_scale_1_and_2() {
        let mut got = Vec::new();
        for (name, theme) in windowed_themes() {
            for s in [1, 2] {
                let m = &theme.metrics;
                let g = FrameGeometry::layout(m, 240, 0, false, Chrome::WINDOW).scaled(s);
                assert_eq!(
                    g.total.1,
                    (m.caption_height + 2 * m.frame_width) * s,
                    "{name}: only the caption and its borders"
                );
                let theme = theme.scaled(s);
                let text = loaded(theme.fonts.clone());
                for active in [true, false] {
                    let st = FrameState {
                        title: "",
                        active,
                        maximized: false,
                        pressed: None,
                        glow: Glow::default(),
                        icon: None,
                        tabbed: false,
                    };
                    let mut c = Canvas::new(g.total.0 as u32, g.total.1 as u32);
                    draw_frame(&mut c, &theme, &text, &text, &g, &st);
                    let foot = c.get(g.total.0 / 2, g.total.1 - 1);
                    assert!(foot >> 24 > 0, "{name} @{s}: the bottom border is drawn");
                    got.push((format!("{name} active={active} {s}"), fnv(&c)));
                }
            }
        }
        crate::pins::check("look/rolled_up_frame", &got);
    }

    /// A dialog's frame with its ? box round a 240x60 client at scale `s`, untitled.
    fn help_dialog_frame(
        theme: &Theme,
        s: i32,
        active: bool,
        help: Interaction,
        hot: Option<CaptionButton>,
        pressed: Option<CaptionButton>,
    ) -> Canvas {
        let chrome = Chrome {
            help: true,
            ..Chrome::DIALOG
        };
        let g = FrameGeometry::layout(&theme.metrics, 240, 60, false, chrome).scaled(s);
        let theme = theme.scaled(s);
        let text = loaded(theme.fonts.clone());
        let st = FrameState {
            title: "",
            active,
            maximized: false,
            pressed,
            glow: Glow::lit(hot),
            icon: None,
            tabbed: false,
        };
        let mut c = Canvas::new(g.total.0 as u32, g.total.1 as u32);
        draw_dialog_frame(&mut c, &theme, &text, &g, &st, help);
        c
    }

    #[test]
    fn dark_glass_dialog_frames_pin_at_scale_1_and_2() {
        use crate::glass::{Frame, Mode, Settings};
        use Interaction::{Hot, Idle, Pressed};
        let mut got = Vec::new();
        for (name, frame) in [("rounded", Frame::Rounded), ("square", Frame::Square)] {
            let theme = |mode| {
                let g = Settings {
                    mode,
                    frame,
                    ..Settings::default()
                };
                crate::interfaces::theme_with(
                    Interface::Glass,
                    crate::blue::Variant::Blue,
                    false,
                    &g,
                )
            };
            let (dark, light) = (theme(Mode::Dark), theme(Mode::Light));
            for s in [1, 2] {
                assert_ne!(
                    help_dialog_frame(&dark, s, true, Idle, None, None).pixels,
                    help_dialog_frame(&light, s, true, Idle, None, None).pixels,
                    "{name} at {s}: the dark frame is not the light one"
                );
                let mut seen = Vec::new();
                for (state, active, help, hot, pressed) in [
                    ("rest", true, Idle, None, None),
                    ("inactive", false, Idle, None, None),
                    ("help hot", true, Hot, None, None),
                    ("help pressed", true, Pressed, None, None),
                    ("close hot", true, Idle, CLOSE, None),
                    ("close pressed", true, Idle, None, CLOSE),
                ] {
                    let hash = fnv(&help_dialog_frame(&dark, s, active, help, hot, pressed));
                    assert!(
                        !seen.contains(&hash),
                        "{name} {state} at {s} draws like another state"
                    );
                    seen.push(hash);
                    got.push((format!("{name} {state} {s}"), hash));
                }
            }
        }
        crate::pins::check("look/dark_dialog_frame", &got);
    }

    #[test]
    fn a_styled_dialog_frame_draws_the_help_box_only_when_its_chrome_has_one() {
        for interface in [Interface::Glass, Interface::Blue] {
            let theme = theme_for(interface);
            let style = theme.look.style().unwrap();
            let (text, title) = (loaded(theme.fonts.clone()), caption_text(style));
            let with_help = Chrome {
                help: true,
                ..Chrome::DIALOG
            };
            for chrome in [Chrome::DIALOG, with_help] {
                let g = FrameGeometry::layout(&theme.metrics, 100, 2, false, chrome);
                let st = FrameState {
                    title: "Run",
                    active: true,
                    maximized: false,
                    pressed: None,
                    glow: Glow::lit(None),
                    icon: None,
                    tabbed: false,
                };
                let mut window = Canvas::new(g.total.0 as u32, g.total.1 as u32);
                draw_frame(&mut window, &theme, &text, &title, &g, &st);
                let mut dialog = Canvas::new(g.total.0 as u32, g.total.1 as u32);
                draw_dialog_frame(&mut dialog, &theme, &text, &g, &st, Interaction::Hot);
                // A lit ? box may relight its whole strip, out to the close box's right edge.
                let h = g.help_box();
                let strip = Rect::new(h.x, h.y, g.buttons[2].right() - h.x, h.height);
                let mut lit = 0;
                for y in 0..g.total.1 {
                    for x in 0..g.total.0 {
                        if g.client.contains(x, y) {
                            continue;
                        }
                        if chrome.help && strip.contains(x, y) {
                            lit += usize::from(dialog.get(x, y) != window.get(x, y));
                            continue;
                        }
                        assert_eq!(
                            dialog.get(x, y),
                            window.get(x, y),
                            "{interface:?} help {}: ({x}, {y}) is the window frame's",
                            chrome.help
                        );
                    }
                }
                assert_eq!(
                    lit > 0,
                    chrome.help,
                    "{interface:?}: the ? box lights only when the chrome has one"
                );
            }
        }
    }

    #[test]
    fn a_windowed_dialogs_minimize_box_lights_and_presses_inside_its_box() {
        for (name, theme) in windowed_themes() {
            for s in [1, 2] {
                let (rest, g) = windowed_frame(&theme, s, true, None, None);
                let min = g.button_rect(CaptionButton::Minimize);
                let mut states = vec![("pressed", windowed_frame(&theme, s, true, None, MIN).0)];
                if theme.look.style().is_some() {
                    states.push(("hot", windowed_frame(&theme, s, true, MIN, None).0));
                }
                for (what, c) in states {
                    let differs = |r: Rect| {
                        (r.y..r.bottom())
                            .any(|y| (r.x..r.right()).any(|x| c.get(x, y) != rest.get(x, y)))
                    };
                    assert!(
                        differs(min),
                        "{name} at {s}: {what} changes the minimize box"
                    );
                    let left = Rect::new(0, 0, min.x - 3 * s, g.total.1);
                    assert!(
                        !differs(left),
                        "{name} at {s}: {what} leaves the caption left of it"
                    );
                }
            }
        }
    }

    #[test]
    fn a_rounded_glass_windowed_dialog_draws_its_min_close_strip_from_minimize_to_close() {
        use crate::style::{Part, State};
        let rounded = windowed_themes().into_iter();
        for (name, theme) in rounded.filter(|t| t.0 == "glass light" || t.0 == "glass dark") {
            for s in [1, 2] {
                let scaled = theme.scaled(s);
                let style = scaled.look.style().unwrap();
                for (active, hot, pressed, state, n) in [
                    (true, None, None, State::Normal, 0),
                    (false, None, None, State::Inactive, 0),
                    (true, MIN, None, State::Hot, 0),
                    (true, CLOSE, None, State::Hot, 1),
                    (true, None, MIN, State::Pressed, 0),
                ] {
                    let (c, g) = windowed_frame(&theme, s, active, hot, pressed);
                    let [min, _, close] = g.buttons;
                    assert_eq!(close.right() - min.x, 78 * s, "{name}: one 78 px strip");
                    let strip = Rect::new(0, 0, 78 * s, 20 * s);
                    let mut want = Canvas::new(strip.width as u32, strip.height as u32);
                    style.draw_nth(&mut want, strip, Part::MinCloseGroup, state, n, s);
                    for y in 0..strip.height {
                        for x in 0..strip.width {
                            assert_eq!(
                                c.get(min.x + x, close.y + y),
                                want.get(x, y),
                                "{name} at {s}: {state:?} {n}, ({x}, {y}) of the strip"
                            );
                        }
                    }
                }
            }
        }
    }
}
