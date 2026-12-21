//! The common widgets, one function each. Controls and hosts draw widgets
//! through here; each function paints the look's part when the style has
//! one (its twin in `look::styled`) and Classic's otherwise. Check boxes,
//! radio buttons, drop and spin buttons and scrollbars draw at the paint's
//! small-control scale ([`Paint::small`]), in rects their layouts grew alike.

use crate::art::clockface;
use crate::classic;
use crate::classic::widgets::{Arrow, CheckState, ScrollHit};
pub use crate::flyout::draw_link;
use crate::look::Paint;
use crate::look::styled;
pub use crate::media::MediaGlyph;
use crate::raster::{Canvas, EdgeStyle, Rect};
use crate::shape;
use crate::style::{Part, State};
use crate::text::{Align, TextRenderer};
use crate::theme::Color;
pub use crate::trackbar;

pub use crate::pointer::{Interaction, Lit};
pub mod explorerbar;
pub mod header;
pub mod item;
pub mod page;
pub mod placesbar;
pub mod rebar;
pub mod statusbar;
pub mod taskpane;
pub mod toolbar;
pub mod tooltip;

/// A push button. `ptr` is what the pointer does to it; Classic draws
/// `Pressed` pushed and `Hot` at rest. A greyed label is etched on Classic's
/// button, unless the style registers a Disabled push button ink: then it is
/// inked once, flat, in that. A default button in an inactive window
/// (`p.active` false) draws as a plain one, and a greyed one shows no focus.
#[expect(clippy::too_many_arguments)]
pub fn draw_button(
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
) {
    draw_shield_button(
        c, text, p, r, label, false, default, ptr, enabled, focus, px,
    );
}

/// [`draw_button`], the administrator shield ([`crate::art::shield`]) before the label while
/// `shield`: the button of an action that asks for an administrator.
#[expect(clippy::too_many_arguments)]
pub fn draw_shield_button(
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
) {
    let default = default && p.active;
    let focus = focus && enabled;
    let label = &*p.label(label);
    if let Some(st) = p.look.style()
        && styled::button::draw_button(
            st, c, text, p, r, label, shield, default, ptr, enabled, focus, px,
        )
    {
        return;
    }
    let pushed = ptr == Interaction::Pressed;
    // A style with no push button part may still ink a greyed label flat on Classic's button.
    if !enabled
        && let Some(ink) = p
            .look
            .style()
            .and_then(|st| st.text_color(Part::PushButton, State::Disabled))
    {
        classic::widgets::draw_button(c, text, p, r, "", default, pushed, false, focus, px);
        let content = if pushed {
            Rect::new(r.x + p.s, r.y + p.s, r.width, r.height)
        } else if default {
            r.inset(p.s)
        } else {
            r
        };
        let ink = Some(ink);
        classic::widgets::draw_button_label(c, text, p, content, label, ink, shield, false, px);
        return;
    }
    classic::widgets::draw_button_with_shield(
        c, text, p, r, label, shield, default, pushed, enabled, focus, px,
    )
}

/// What a calculator key does, which picks its tint in a look that tints them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalcKey {
    Digit,
    Operator,
    Memory,
}

/// A calculator key: the look's key part for `key`, a digit's label a quarter larger, else a
/// push button drawn as [`draw_button`] draws it. The key part has no default frame.
#[expect(clippy::too_many_arguments)]
pub fn draw_calc_key(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    r: Rect,
    label: &str,
    key: CalcKey,
    default: bool,
    ptr: Interaction,
    enabled: bool,
    focus: bool,
    px: u32,
) {
    let part = match key {
        CalcKey::Digit => Part::CalcDigit,
        CalcKey::Operator => Part::CalcOperator,
        CalcKey::Memory => Part::CalcMemory,
    };
    let focus = focus && enabled;
    if let Some(st) = p.look.style()
        && styled::button::draw_part_button(
            st,
            part,
            c,
            text,
            p,
            r,
            &p.label(label),
            default && p.active,
            ptr,
            enabled,
            focus,
            if key == CalcKey::Digit {
                px + px / 4
            } else {
                px
            },
        )
    {
        return;
    }
    draw_button(c, text, p, r, label, default, ptr, enabled, focus, px);
}

/// A calculator's face over `r`, in a look that draws one; the host's face colour stays otherwise.
pub fn draw_calc_face(c: &mut Canvas, p: &Paint, r: Rect) {
    if let Some(st) = p.look.style() {
        st.draw(c, r, Part::CalcFace, State::Normal, p.s);
    }
}

/// A calculator's display: the look's display part, else a field on the window colour.
pub fn draw_calc_display(c: &mut Canvas, p: &Paint, r: Rect) {
    match p.look.style() {
        Some(st) if st.part(Part::CalcDisplay).is_some() => {
            st.draw(c, r, Part::CalcDisplay, State::Normal, p.s);
        }
        _ => {
            c.fill_rect(r, p.cs.window);
            draw_field_frame(c, p, r, p.cs.window);
        }
    }
}

/// A small down arrow, 5 x 3 design px at scale `s`, centred in device rect `r`.
pub fn draw_small_arrow(c: &mut Canvas, s: i32, r: Rect, ink: Color) {
    let (x, y) = (r.x + (r.width - 5 * s) / 2, r.y + (r.height - 3 * s) / 2);
    classic::widgets::draw_small_arrow(c, x, y, s, ink);
}

/// A push button's face with nothing on it, for a control that draws its own
/// content over it (the colour button's swatch and drop arrow).
pub fn draw_button_face(c: &mut Canvas, p: &Paint, r: Rect, enabled: bool, ptr: Interaction) {
    if let Some(st) = p.look.style()
        && styled::button::draw_button_face(st, c, r, enabled, ptr, p.s)
    {
        return;
    }
    c.fill_rect(r, p.cs.button_face);
    c.edge_t(r, EdgeStyle::ButtonRaised, p.cs, p.s);
}

/// A greyed control's label. `part` names the themed control it belongs to;
/// a styled look inks it once, flat, in the part's Disabled text colour, or
/// `gray_text` when the style registers none. A plain static label passes
/// `None` and is drawn as Classic draws it ([`classic::widgets::draw_disabled_label`]).
#[expect(clippy::too_many_arguments)]
pub fn draw_disabled_label(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    r: Rect,
    label: &str,
    align: Align,
    px: u32,
    part: Option<Part>,
) {
    draw_disabled_label_tall(c, text, p, r, r, label, align, px, part)
}

/// [`draw_disabled_label`] with the ink cut at `clip` above and below instead of at `r`
/// ([`TextRenderer::draw_marked_tall`]).
#[expect(clippy::too_many_arguments)]
pub fn draw_disabled_label_tall(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    r: Rect,
    clip: Rect,
    label: &str,
    align: Align,
    px: u32,
    part: Option<Part>,
) {
    let label = &*p.label(label);
    if let (Some(st), Some(part)) = (p.look.style(), part) {
        let ink = styled::disabled_ink(st, part, p);
        let text = text.inked();
        text.draw_marked_tall(c, r, clip, label, false, ink, align, px, p.s);
        return;
    }
    classic::widgets::draw_disabled_label_tall(c, text, p, r, clip, label, align, px)
}

/// The fill of a lit popup menu row, which is inked in `hilight_text`.
pub fn menu_row_lit(p: &Paint) -> Color {
    match p.look.style().is_some_and(|st| st.flat_menus) {
        true => p.cs.menu_hilight,
        false => p.cs.hilight,
    }
}

/// A greyed label's ink on [`menu_row_lit`]: `gray_text`, or halfway from the row to
/// `hilight_text` on a dark face where `gray_text` holds under 2:1 on the row.
pub fn menu_row_lit_greyed(p: &Paint) -> Color {
    let lit = menu_row_lit(p);
    let grey = p.cs.gray_text;
    match classic::widgets::dark_face(p.cs) && grey.contrast(lit) < 2.0 {
        true => lit.toward(p.cs.hilight_text, 128),
        false => grey,
    }
}

/// A lit popup menu row filling `r`: [`menu_row_lit`], in a 1 px `hilight` frame under flat menus.
pub fn draw_menu_row_lit(c: &mut Canvas, p: &Paint, r: Rect) {
    c.fill_rect(r, menu_row_lit(p));
    if p.look.style().is_some_and(|st| st.flat_menus) {
        c.ring_t(r, p.cs.hilight, p.cs.hilight, p.s);
    }
}

/// A lit menu bar title filling `r` under flat menus, and the Appearance sample's Selected title
/// under Classic: plain `hilight`, inked in `hilight_text`.
pub fn draw_menu_title_lit(c: &mut Canvas, p: &Paint, r: Rect) {
    c.fill_rect(r, p.cs.hilight);
}

/// A two-state check box, held when `Pressed`.
pub fn draw_checkbox(c: &mut Canvas, p: &Paint, b: Rect, checked: bool, ptr: Interaction) {
    let look = p.choice_look(c, b);
    let p = &p.small(&look);
    if let Some(st) = p.look.style()
        && styled::checkbox::draw_checkbox(st, c, p, b, checked, ptr)
    {
        return;
    }
    let state = if checked {
        CheckState::On
    } else {
        CheckState::Off
    };
    classic::widgets::draw_checkbox_held(c, p, b, state, ptr == Interaction::Pressed)
}

/// A list row's check box; Classic's is a flat box.
pub fn draw_list_check(c: &mut Canvas, p: &Paint, b: Rect, checked: bool) {
    let look = p.choice_look(c, b);
    let p = &p.small(&look);
    if let Some(st) = p.look.style()
        && styled::checkbox::draw_checkbox(st, c, p, b, checked, Interaction::Idle)
    {
        return;
    }
    classic::widgets::draw_list_check(c, p, b, checked)
}

pub fn draw_checkbox_disabled(c: &mut Canvas, p: &Paint, b: Rect, checked: bool) {
    let look = p.choice_look(c, b);
    let p = &p.small(&look);
    if let Some(st) = p.look.style()
        && styled::checkbox::draw_checkbox_disabled(st, c, p, b, checked)
    {
        return;
    }
    classic::widgets::draw_checkbox_disabled(c, p, b, checked)
}

/// A check box in any of its three states, held when `Pressed`.
pub fn draw_checkbox_state(
    c: &mut Canvas,
    p: &Paint,
    b: Rect,
    state: CheckState,
    ptr: Interaction,
) {
    let look = p.choice_look(c, b);
    let p = &p.small(&look);
    if let Some(st) = p.look.style()
        && styled::checkbox::draw_checkbox_state(st, c, p, b, state, ptr)
    {
        return;
    }
    classic::widgets::draw_checkbox_held(c, p, b, state, ptr == Interaction::Pressed)
}

/// A greyed check box in any of its three states. Classic's greyed box has
/// no third state and shows `Mixed` empty.
pub fn draw_checkbox_state_disabled(c: &mut Canvas, p: &Paint, b: Rect, state: CheckState) {
    let look = p.choice_look(c, b);
    let p = &p.small(&look);
    if let Some(st) = p.look.style()
        && styled::checkbox::draw_checkbox_state_disabled(st, c, p, b, state)
    {
        return;
    }
    classic::widgets::draw_checkbox_disabled(c, p, b, state == CheckState::On)
}

pub fn draw_radio(c: &mut Canvas, p: &Paint, b: Rect, checked: bool, ptr: Interaction) {
    let look = p.choice_look(c, b);
    let p = &p.small(&look);
    if let Some(st) = p.look.style()
        && styled::radio::draw_radio(st, c, p, b, checked, ptr)
    {
        return;
    }
    classic::widgets::draw_radio(c, p, b, checked)
}

pub fn draw_radio_disabled(c: &mut Canvas, p: &Paint, b: Rect, checked: bool) {
    let look = p.choice_look(c, b);
    let p = &p.small(&look);
    if let Some(st) = p.look.style()
        && styled::radio::draw_radio_disabled(st, c, p, b, checked)
    {
        return;
    }
    classic::widgets::draw_radio_disabled(c, p, b, checked)
}

/// A group box; a greyed one (`!enabled`) greys its label as a greyed control's.
#[expect(clippy::too_many_arguments)]
pub fn draw_group_box(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    g: Rect,
    label_r: Rect,
    label: &str,
    enabled: bool,
    px: u32,
) {
    if let Some(st) = p.look.style()
        && styled::groupbox::draw_group_box(
            st,
            c,
            text,
            p,
            g,
            label_r,
            &p.label(label),
            enabled,
            px,
        )
    {
        return;
    }
    classic::widgets::draw_group_box(c, text, p, g, label_r, label, enabled, px)
}

/// A vertical scrollbar; the style draws the part `lit` names in its state.
pub fn draw_scrollbar(
    c: &mut Canvas,
    p: &Paint,
    sb: Rect,
    top: usize,
    visible: usize,
    total: usize,
    lit: Lit<ScrollHit>,
) {
    if let Some(st) = p.look.style()
        && styled::scrollbar::draw_scrollbar(st, c, p, sb, top, visible, total, lit)
    {
        return;
    }
    classic::widgets::draw_scrollbar(c, p, sb, top, visible, total)
}

/// A horizontal scrollbar; the style draws the part `lit` names in its state.
pub fn draw_hscrollbar(
    c: &mut Canvas,
    p: &Paint,
    sb: Rect,
    left: usize,
    visible: usize,
    total: usize,
    lit: Lit<ScrollHit>,
) {
    if let Some(st) = p.look.style()
        && styled::scrollbar::draw_hscrollbar(st, c, p, sb, left, visible, total, lit)
    {
        return;
    }
    classic::widgets::draw_hscrollbar(c, p, sb, left, visible, total)
}

/// The box where a vertical and a horizontal scrollbar meet (`r`, scaled):
/// `button_face`, with the size grip ([`draw_size_grip`]) when `grip`. It
/// follows the bars: beside Classic bars it is Classic's grip even when the
/// style has a size box, and a look with its own scrollbars but no size box
/// part leaves out the grip. The grip grows with the bars ([`Paint::small`]).
pub fn draw_scroll_corner(c: &mut Canvas, p: &Paint, r: Rect, grip: bool) {
    // Styled only when both bars draw styled.
    let styled = p.look.style().is_some_and(|st| {
        st.has_parts(&[
            Part::ScrollTrackV,
            Part::ScrollArrowUp,
            Part::ScrollArrowDown,
            Part::ScrollThumbV,
            Part::ScrollTrackH,
            Part::ScrollArrowLeft,
            Part::ScrollArrowRight,
            Part::ScrollThumbH,
        ])
    });
    let look = p.small_look(c);
    let p = &p.small(&look);
    c.fill_rect(r, p.cs.button_face);
    if grip && !styled {
        classic::widgets::draw_size_grip(c, p.cs, r, p.s);
        return;
    }
    if grip && let Some(st) = p.look.style() {
        draw_size_box(st, c, p, r);
    }
}

/// The size grip in the lower-right corner of a resizable window (`r`, scaled).
pub fn draw_size_grip(c: &mut Canvas, p: &Paint, r: Rect) {
    if let Some(st) = p.look.style()
        && st.part(Part::SizeBox).is_some()
    {
        draw_size_box(st, c, p, r);
        return;
    }
    classic::widgets::draw_size_grip(c, p.cs, r, p.s)
}

/// The style's size box in `r`'s lower-right corner, 1 px in from the right and bottom edges.
pub(super) fn draw_size_box(st: &crate::style::Style, c: &mut Canvas, p: &Paint, r: Rect) {
    let Some(img) = st.part(Part::SizeBox) else {
        return;
    };
    // The frame's design size: an atlas painted at scale holds `scale` pixels per design pixel.
    let f = img.frame(State::Normal);
    let (w, h) = (f.width / img.scale * p.s, f.height / img.scale * p.s);
    let at = Rect::new(r.right() - w - p.s, r.bottom() - h - p.s, w, h);
    st.draw(c, at, Part::SizeBox, State::Normal, p.s);
}

/// A month calendar's frame round the box `r` (scaled), over its fill: the
/// style's calendar frame part, else a 2 px sunken edge in the scheme's colours.
pub fn draw_calendar_frame(c: &mut Canvas, p: &Paint, r: Rect, enabled: bool) {
    let state = if enabled {
        State::Normal
    } else {
        State::Disabled
    };
    if let Some(st) = p.look.style()
        && st.part(Part::CalendarFrame).is_some()
    {
        st.draw(c, r, Part::CalendarFrame, state, p.s);
        return;
    }
    c.edge_t(r, EdgeStyle::ButtonSunken, p.cs, p.s);
}

/// The box behind today's number when the style has one: centred across
/// `number` (its scaled text box) and a row past it above and below, 24 px
/// wide for a [`classic::widgets::LINE_H`] tall box and wider in step as the
/// text grows, lit when `hot`. Returns the number's ink (the style's page link
/// ink, else its text's), or None, drawing nothing, for a look that outlines
/// today instead.
pub fn draw_calendar_today(c: &mut Canvas, p: &Paint, number: Rect, hot: bool) -> Option<Color> {
    let state = if hot { State::Hot } else { State::Normal };
    let st = draw_day_box(c, p, number, Part::CalendarToday, state)?;
    Some(st.page.map_or(p.cs.window_text, |inks| inks.link))
}

/// The lit box behind the number of a day under the pointer, in [`draw_calendar_today`]'s
/// place, when the style has one ([`calendar_lights_days`]). The number keeps its ink.
pub fn draw_calendar_hot_day(c: &mut Canvas, p: &Paint, number: Rect) {
    draw_day_box(c, p, number, Part::CalendarDay, State::Hot);
}

/// Whether the look lights a month grid's day under the pointer ([`draw_calendar_hot_day`]).
pub fn calendar_lights_days(p: &Paint) -> bool {
    p.look
        .style()
        .is_some_and(|st| st.part(Part::CalendarDay).is_some())
}

fn draw_day_box<'a>(
    c: &mut Canvas,
    p: &Paint<'a>,
    number: Rect,
    part: Part,
    state: State,
) -> Option<&'a crate::style::Style> {
    let st = p.look.style()?;
    st.part(part)?;
    let s = p.s;
    let cx = number.x + number.width / 2;
    let w = 24 * number.height / classic::widgets::LINE_H;
    let r = Rect::new(cx - w / 2, number.y - s, w, number.height + 2 * s);
    st.draw(c, r, part, state, s);
    Some(st)
}

/// A month calendar's step-back (`Arrow::Left`) or step-on arrow in `r`: the
/// style's bare arrow centred in `r`, else its push button with a
/// [`CALENDAR_ARROW`] px arrow on it, else Classic's raised arrow button; the
/// arrow and its button grow by [`Paint::small_k`].
pub fn draw_calendar_arrow(c: &mut Canvas, p: &Paint, r: Rect, arrow: Arrow, hot: bool) {
    let look = p.small_look(c);
    let p = &p.small(&look);
    let part = if arrow == Arrow::Left {
        Part::CalendarPrev
    } else {
        Part::CalendarNext
    };
    if let Some(st) = p.look.style()
        && st.part(part).is_some()
    {
        let state = if hot { State::Hot } else { State::Normal };
        st.draw(c, r, part, state, p.s);
        return;
    }
    if !styled_button(p) {
        return classic::widgets::draw_arrow_button(c, p, r, arrow, true);
    }
    let ptr = if hot {
        Interaction::Hot
    } else {
        Interaction::Idle
    };
    draw_button_face(c, p, r, true, ptr);
    let glyph = if arrow == Arrow::Left {
        shape::Glyph::ArrowLeft
    } else {
        shape::Glyph::ArrowRight
    };
    ink_face_glyph(c, p, r, ptr, (glyph, CALENDAR_ARROW), true);
}

/// The arrow's box on a styled calendar arrow button, px a side at scale 1.
const CALENDAR_ARROW: i32 = 8;

/// The clock popup's analog clock at `time` (hour 0..23, minute, second) in the square `r`
/// (device px). Classic has none and draws nothing.
pub fn draw_clock_face(c: &mut Canvas, p: &Paint, r: Rect, time: (u32, u32, u32)) {
    if let Some(paint) = p.look.style().and_then(|st| st.clock_face)
        && c.reaches(r)
    {
        c.blit_over(r.x, r.y, &paint(time, true, r.width / p.s.max(1), p.s));
    }
}

/// The Date and Time sheet's clock in `r` (logical px): the style's face in the largest odd
/// square centred in `r`, else [`clockface::draw`]'s hour dots and hands.
pub fn draw_sheet_clock(c: &mut Canvas, p: &Paint, r: Rect, face: clockface::Face) {
    if p.look.style().and_then(|st| st.clock_face).is_none() {
        return clockface::draw(c, p, r, face);
    }
    let side = (r.width.min(r.height) - 1) | 1;
    if side < 1 {
        return;
    }
    let (x, y) = (r.x + (r.width - side) / 2, r.y + (r.height - side) / 2);
    let square = Rect::new(x, y, side, side).scaled(p.s);
    draw_analog_clock(c, p, square, (face.h, face.m, face.s), true);
}

/// An analog clock at `time` in the square `r` (device px), its second hand only with `seconds`:
/// the style's face, else Classic's.
pub fn draw_analog_clock(c: &mut Canvas, p: &Paint, r: Rect, time: (u32, u32, u32), seconds: bool) {
    if !c.reaches(r) {
        return;
    }
    let side = r.width / p.s.max(1);
    let art = match p.look.style().and_then(|st| st.clock_face) {
        Some(paint) => paint(time, seconds, side, p.s),
        None => classic::clockface::paint(p.cs, time, seconds, side, p.s),
    };
    c.blit_over(r.x, r.y, &art);
}

/// The copy dialog's flight in `r` (its height [`crate::copyart::STRIP_H`]): the style's
/// painter, else Classic's. Drawn at the canvas's own scale, so it stays sharp at 2.
pub fn draw_copy_flight(c: &mut Canvas, p: &Paint, r: Rect, f: &crate::copyart::Flight) {
    let d = p.s * c.scale();
    let paint = p
        .look
        .style()
        .and_then(|st| st.copy_flight)
        .unwrap_or(classic::copyflight::paint);
    let art = paint(f, p.cs, r.width, d).at_scale(c.scale());
    c.blit_over(r.x * p.s, r.y * p.s, &art);
}

/// The capacity pie with `used` (0 to 1) taken, its top-left at `at` (logical px), in the
/// style's colours, else Classic's. Drawn at the canvas's own scale.
pub fn draw_pie(c: &mut Canvas, p: &Paint, at: (i32, i32), used: f64) {
    type Kept = Option<((u64, crate::pieart::Palette, i32, i32), Canvas)>;
    // A sheet repaints on every caret blink; the pie drawn last stands while nothing it is
    // drawn from changed.
    thread_local! {
        static KEPT: std::cell::RefCell<Kept> = const { std::cell::RefCell::new(None) };
    }
    let key = (used.to_bits(), pie_palette(p), p.s, c.scale());
    KEPT.with_borrow_mut(|kept| {
        let art = match kept.take() {
            Some((k, art)) if k == key => art,
            _ => crate::pieart::paint(used, &key.1, p.s * c.scale()).at_scale(c.scale()),
        };
        c.blit_over(at.0 * p.s, at.1 * p.s, &art);
        *kept = Some((key, art));
    });
}

/// The key square for `slice` of the capacity pie, its top-left at `at` (logical px).
pub fn draw_pie_key(c: &mut Canvas, p: &Paint, at: (i32, i32), slice: crate::pieart::Slice) {
    let art = crate::pieart::paint_key(slice, &pie_palette(p), p.s * c.scale()).at_scale(c.scale());
    c.blit_over(at.0 * p.s, at.1 * p.s, &art);
}

fn pie_palette(p: &Paint) -> crate::pieart::Palette {
    (p.look.style().and_then(|st| st.pie)).unwrap_or(classic::pie::PALETTE)
}

/// The copy dialog's throughput graph in `r`, for a look with a [`crate::copyart::GraphLook`];
/// false (nothing drawn) for the others.
pub fn draw_copy_graph(c: &mut Canvas, p: &Paint, r: Rect, g: &crate::copyart::Graph) -> bool {
    let Some(look) = p.look.style().and_then(|st| st.copy_graph) else {
        return false;
    };
    let d = p.s * c.scale();
    let art = (look.paint)(g, p.cs, r.width, r.height, d).at_scale(c.scale());
    c.blit_over(r.x * p.s, r.y * p.s, &art);
    true
}

/// A performance history graph filling `r` inside a sunken field frame, in the style's
/// [`crate::perfart::PerfLook`], else Classic's.
pub fn draw_perf_graph(c: &mut Canvas, p: &Paint, r: Rect, g: &crate::perfart::Graph) {
    let look = perf_look(p);
    let inner = r.inset(2);
    let d = p.s * c.scale();
    let art = (look.graph)(g, p.cs, inner.width, inner.height, d).at_scale(c.scale());
    draw_field_frame(c, p, r, p.cs.window);
    c.blit_over(inner.x * p.s, inner.y * p.s, &art);
}

/// A level meter filled to `fraction` in `r`, its `value` written in the band at its foot.
pub fn draw_perf_meter(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    r: Rect,
    fraction: f64,
    value: &str,
    px: u32,
) {
    let look = perf_look(p);
    let inner = r.inset(2);
    let d = p.s * c.scale();
    let band = p.text.len(crate::perfart::METER_LABEL_H);
    let art = (look.meter)(fraction, p.cs, inner.width, inner.height, band, d);
    let art = art.at_scale(c.scale());
    draw_field_frame(c, p, r, p.cs.window);
    c.blit_over(inner.x * p.s, inner.y * p.s, &art);
    let label = Rect::new(inner.x, inner.bottom() - band, inner.width, band);
    let ink = (look.meter_ink)(p.cs);
    text.draw(c, label, value, false, ink, Align::Center, px);
}

/// A peak meter in `r`: a sunken field around [`draw_peak_light`].
pub fn draw_peak_meter(c: &mut Canvas, p: &Paint, r: Rect, pk: &crate::perfart::Peak) {
    draw_field_frame(c, p, r, p.cs.window);
    draw_peak_light(c, p, r, pk);
}

/// The inside of the peak meter in `r`, opaque: lit from the foot to the peak's level with its
/// hold marked, in the style's [`crate::perfart::PeakPainter`], else Classic's selection colour.
pub fn draw_peak_light(c: &mut Canvas, p: &Paint, r: Rect, pk: &crate::perfart::Peak) {
    let inner = r.inset(2);
    if let Some(paint) = p.look.style().and_then(|st| st.peak.as_ref()) {
        let d = p.s * c.scale();
        let art = paint(pk, p.cs, inner.width, inner.height, d);
        c.blit_over(inner.x * p.s, inner.y * p.s, &art.at_scale(c.scale()));
        return;
    }
    let ink = if pk.enabled {
        p.cs.hilight
    } else {
        p.cs.gray_text
    };
    c.fill_rect(inner.scaled(p.s), p.cs.window);
    let lit = (pk.level.clamp(0.0, 1.0) * f64::from(inner.height)).round() as i32;
    let bar = Rect::new(inner.x, inner.bottom() - lit, inner.width, lit);
    c.fill_rect(bar.scaled(p.s), ink);
    if let Some(hold) = pk.hold {
        let rows = crate::perfart::hold_rows(hold, inner.height, 1);
        let mark = Rect::new(
            inner.x,
            inner.y + rows.start,
            inner.width,
            rows.len() as i32,
        );
        c.fill_rect(mark.scaled(p.s), ink);
    }
}

fn perf_look(p: &Paint) -> crate::perfart::PerfLook {
    (p.look.style().and_then(|st| st.perf)).unwrap_or(classic::perfgraph::LOOK)
}

/// A month calendar's weekday band in `r`; returns the ink of the day
/// letters: the style's band part and text colour, else Classic's button
/// shadow band with [`classic::widgets::calendar_letters`].
pub fn draw_calendar_band(c: &mut Canvas, p: &Paint, r: Rect, enabled: bool) -> Color {
    let state = if enabled {
        State::Normal
    } else {
        State::Disabled
    };
    if let Some(st) = p.look.style()
        && st.part(Part::CalendarBand).is_some()
    {
        st.draw(c, r, Part::CalendarBand, state, p.s);
        return st
            .text_color(Part::CalendarBand, state)
            .unwrap_or(p.cs.button_face);
    }
    c.fill_rect(r, p.cs.button_shadow);
    classic::widgets::calendar_letters(p.cs)
}

/// A group box title's ink: the style's group box label colour, else `button_text`.
/// Both the group box and [`crate::controls::form::Control::GroupTitle`] use it.
pub fn group_label_ink(p: &Paint) -> Color {
    p.look
        .style()
        .and_then(|st| st.text_color(Part::GroupBox, State::Normal))
        .unwrap_or(p.cs.button_text)
}

/// A sunken field's frame alone. `fill` is the colour the caller paints just
/// inside it (`window`, or `button_face` for a disabled field). The style uses
/// its list border part, else its edit border part.
pub fn draw_field_frame(c: &mut Canvas, p: &Paint, r: Rect, fill: Color) {
    if let Some(st) = p.look.style()
        && styled::field::draw_field_frame(st, c, p, r, fill)
    {
        return;
    }
    classic::widgets::draw_field_frame(c, p, r, fill)
}

/// A multi-line edit's frame: [`draw_field_frame`], with the style's edit line where it draws lists and edits apart.
pub fn draw_edit_frame(c: &mut Canvas, p: &Paint, r: Rect, fill: Color) {
    if let Some(st) = p.look.style()
        && styled::field::draw_edit_frame(st, c, p, r, fill)
    {
        return;
    }
    classic::widgets::draw_field_frame(c, p, r, fill)
}

/// A lone caption close box at `r`: the style's [`Part::CloseButton`] filling
/// `r`, else Classic's 16x14 caption button centred in `r`.
pub fn draw_close_box(c: &mut Canvas, p: &Paint, r: Rect) {
    if let Some(st) = p.look.style()
        && st.part(Part::CloseButton).is_some()
    {
        st.draw(c, r, Part::CloseButton, State::Normal, p.s);
        return;
    }
    let (w, h) = (
        classic::widgets::CLOSE_W * p.s,
        classic::widgets::CLOSE_H * p.s,
    );
    let b = Rect::new(r.x + (r.width - w) / 2, r.y + (r.height - h) / 2, w, h);
    classic::widgets::draw_caption_button(c, p.cs, b, crate::art::glyph::Glyph::Close, false, p.s);
}

/// The well round a dialog's picture, colour spectrum or appearance sample:
/// the style's [`Part::WellFrame`] round `window`, else `r` in `button_face`
/// inside Classic's `edge`.
pub fn draw_well(c: &mut Canvas, p: &Paint, r: Rect, edge: EdgeStyle) {
    if let Some(st) = p.look.style()
        && st.part(Part::WellFrame).is_some()
    {
        c.fill_rect(r, p.cs.window);
        st.draw(c, r, Part::WellFrame, State::Normal, p.s);
        return;
    }
    c.fill_rect(r, p.cs.button_face);
    c.edge_t(r, edge, p.cs, p.s);
}

/// What a combo box's frame shows: enabled, focused, what the pointer does to
/// the frame (lit from its field or its button), and whether the field is an edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComboLook {
    pub enabled: bool,
    pub focused: bool,
    pub ptr: Interaction,
    pub editable: bool,
}

/// A combo box's field frame alone; `r` and `drop` (its button's rect) are
/// scaled. Enabled, [`draw_field_frame`] in the style's frame for focus and
/// pointer. Greyed, the style's edit border draws its Disabled frame around
/// the text part, while Classic's sunken edge stays and only `fill` changes. A
/// drop-down list (not `editable`) is the style's list body across the whole
/// control. The drop button goes over it ([`draw_combo_drop`]).
pub fn draw_combo_frame(
    c: &mut Canvas,
    p: &Paint,
    r: Rect,
    drop: Rect,
    fill: Color,
    look: ComboLook,
) {
    if let Some(st) = p.look.style()
        && styled::field::draw_combo_frame(st, c, p, r, drop, fill, look)
    {
        return;
    }
    classic::widgets::draw_field_frame(c, p, r, fill)
}

/// The ink of a drop-down list's picked item on its list button lit for `ptr`: the style's held
/// ink while held, else `button_text`.
pub fn combo_list_ink(p: &Paint, ptr: Interaction) -> Color {
    p.look
        .style()
        .and_then(|st| styled::button::held_ink(st, Part::ComboList, ptr))
        .unwrap_or(p.cs.button_text)
}

/// A spinner's field, plain or a buddy's, filled and framed. Enabled, `window`
/// inside the field frame. Greyed, Classic fills `button_face`; the style's
/// edit border draws its line alone and leaves the fill to what is behind it
/// (or, with `greyed_field_frame`, its Disabled frame round `window`), and
/// wells the button column. `up` and `down` are the buttons' rects; the
/// buttons go over it ([`draw_spin_buttons`]).
pub fn draw_spin_field(c: &mut Canvas, p: &Paint, r: Rect, up: Rect, down: Rect, enabled: bool) {
    if let Some(st) = p.look.style()
        && styled::field::draw_spin_field(st, c, p, r, up, down, enabled)
    {
        return;
    }
    let fill = if enabled {
        p.cs.window
    } else {
        p.cs.button_face
    };
    c.fill_rect(r, fill);
    classic::widgets::draw_field_frame(c, p, r, fill)
}

/// A sunken field, filled and framed. `fill` is what the caller paints the
/// returned inner rect with. At rest and unfocused; a single-line edit that
/// knows either draws [`draw_edit_field`].
pub fn draw_sunken_field(c: &mut Canvas, p: &Paint, r: Rect, fill: Color) -> Rect {
    draw_edit_field(c, p, r, fill, false, Interaction::Idle)
}

/// [`draw_sunken_field`] for an enabled single-line edit that is `focused` or
/// under the pointer (`ptr`): the style's edit border draws Focused over
/// Pressed over Hot, else Normal; Classic's sunken edge is the same throughout.
pub fn draw_edit_field(
    c: &mut Canvas,
    p: &Paint,
    r: Rect,
    fill: Color,
    focused: bool,
    ptr: Interaction,
) -> Rect {
    if let Some(st) = p.look.style()
        && let Some(inner) = styled::field::draw_sunken_field(st, c, p, r, fill, focused, ptr)
    {
        return inner;
    }
    classic::widgets::draw_sunken_field(c, p, r, fill)
}

/// A single-line edit's text in `inner` from byte `first`, with its selection, caret and preedit;
/// the same in every look, inside whichever field frame drew `inner`.
#[expect(clippy::too_many_arguments)]
pub fn draw_edit_text(
    c: &mut Canvas,
    text: &TextRenderer,
    edit: &crate::textedit::TextEdit,
    inner: Rect,
    px: u32,
    p: &Paint,
    caret: crate::textedit::Caret,
    first: usize,
) {
    classic::widgets::draw_edit(c, text, edit, inner, px, p, caret, first)
}

/// [`draw_edit_text`] while a drag over the field would drop its text at byte `at`, its bar
/// shown there in the caret's place.
#[expect(clippy::too_many_arguments)]
pub fn draw_edit_text_dropping(
    c: &mut Canvas,
    text: &TextRenderer,
    edit: &crate::textedit::TextEdit,
    inner: Rect,
    px: u32,
    p: &Paint,
    caret: crate::textedit::Caret,
    first: usize,
    at: usize,
) {
    classic::widgets::draw_edit_dropping(c, text, edit, inner, px, p, caret, first, at)
}

/// A greyed single-line edit's field; returns the inner rect for text, as
/// [`draw_sunken_field`] does. The style fills with what sits behind the field
/// ([`Paint::fill_back`]), or with `window` inside its Disabled frame when it
/// has `greyed_field_frame`. Classic fills `button_face`.
pub fn draw_disabled_field(c: &mut Canvas, p: &Paint, r: Rect) -> Rect {
    if let Some(st) = p.look.style()
        && let Some(inner) = styled::field::draw_disabled_field(st, c, p, r)
    {
        return inner;
    }
    let inner = classic::widgets::draw_sunken_field(c, p, r, p.cs.button_face);
    c.fill_rect(inner, p.cs.button_face);
    inner
}

/// A raised arrow button, Classic's in every look: a style has no arrow
/// button part, and scrollbars, spinners and combo boxes draw their own.
pub fn draw_arrow_button(c: &mut Canvas, p: &Paint, r: Rect, arrow: Arrow, enabled: bool) {
    classic::widgets::draw_arrow_button(c, p, r, arrow, enabled)
}

/// A combo box's drop button. A drop-down list (not `editable`) whose style
/// draws its list body whole ([`draw_combo_frame`]) draws nothing here.
pub fn draw_combo_drop(
    c: &mut Canvas,
    p: &Paint,
    r: Rect,
    enabled: bool,
    ptr: Interaction,
    editable: bool,
) {
    let grown = !p.text.is_one();
    // The arrow grows with the text past the whole multiple the button draws at.
    let rows = p.text.len(4) / p.small_k();
    let look = p.small_look(c);
    let p = &p.small(&look);
    let state = styled::state(enabled, ptr);
    if let Some(st) = p.look.style()
        && styled::combodrop::draw_combo_drop(st, c, p, r, state, editable, grown)
    {
        return;
    }
    classic::widgets::draw_drop_button(c, p, r, enabled, rows)
}

/// An open combo list's body in `r` (scaled): `window` inside a 1 px frame,
/// which Classic inks `button_text`; a style with a [`crate::style::DropList`]
/// inks its own frame and casts its shadow past the right and bottom edges.
pub fn draw_drop_list(c: &mut Canvas, p: &Paint, r: Rect) {
    if let Some(st) = p.look.style()
        && styled::combodrop::draw_drop_list(st, c, p, r)
    {
        return;
    }
    c.fill_rect(r, p.cs.window);
    c.ring_t(r, p.cs.button_text, p.cs.button_text, p.s);
}

/// One tab of a sheet's strip. `hot` is a closed tab under the pointer, which only the style draws apart.
/// A greyed tab (`!enabled`) greys its label as a greyed control's.
#[expect(clippy::too_many_arguments)]
pub fn draw_tab(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    r: Rect,
    label: &str,
    open: bool,
    hot: bool,
    enabled: bool,
    page: Rect,
    px: u32,
) {
    if let Some(st) = p.look.style()
        && styled::tab::draw_tab(st, c, text, p, r, label, open, hot, enabled, page, px)
    {
        return;
    }
    classic::widgets::draw_tab(c, text, p, r, label, open, enabled, page, px)
}

/// The focus ring round the open tab of a focused strip, `ring` in device px.
/// A style with a tab part draws its dots as its push buttons' ring does;
/// Classic inks them solid.
pub fn draw_tab_focus(c: &mut Canvas, p: &Paint, ring: Rect) {
    if let Some(st) = p.look.style()
        && styled::tab::draw_tab_focus(st, c, p, ring)
    {
        return;
    }
    classic::widgets::draw_tab_focus(c, ring, p.s, p.cs.button_text)
}

/// One document tab, every rect in device px. `close_ptr` is what the pointer does to its
/// close box.
pub struct DocTab<'a> {
    pub r: Rect,
    pub label: &'a str,
    /// Drawn before the label, centred down the label's band.
    pub icon: Option<&'a Canvas>,
    pub open: bool,
    pub hot: bool,
    pub close: Rect,
    pub close_ptr: Interaction,
    /// The close cross's multiple of its 100% size.
    pub glyph: i32,
}

/// The gap between a document tab's icon and its label, design px.
const DOC_ICON_GAP: i32 = 4;

/// Whether a document strip lying `on_glass` draws glass tabs: only in a look that has them.
pub fn glass_tabs(p: &Paint, on_glass: bool) -> bool {
    on_glass
        && p.look
            .style()
            .is_some_and(|st| st.part(Part::GlassTab).is_some())
}

/// A document tab: with `glass` the style's glass tab, else the style's own document tab or the
/// look's sheet tab (the open one run down into `page`: the strip's lip, or a DocStrip's line
/// row), its icon, its label cut short of its close box, and the close box.
pub fn draw_doc_tab(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    t: &DocTab,
    page: Rect,
    glass: bool,
    px: u32,
) {
    let s = p.s;
    let band = match doc_tab_part(p, glass) {
        Some((st, part)) => {
            styled::doctab::draw_tab_frame(st, part, c, p, t.r, t.open, t.hot, page)
        }
        None => {
            draw_tab(c, text, p, t.r, "", t.open, t.hot, true, page, px);
            tab_label_rect(p, t.r, t.open)
        }
    };
    let ink = doc_ink(p, glass, t.open);
    let glyph_ink = doc_glyph_ink(p, glass, ink);
    draw_lit(c, p, t.close, t.close_ptr, glyph_ink);
    let left = t.r.x + if t.open { 8 * s } else { 6 * s };
    let icon = t.icon.map(|icon| {
        let (w, h) = (icon.width as i32, icon.height as i32);
        (icon, Rect::new(left, band.y + (band.height - h) / 2, w, h))
    });
    let left = icon.map_or(left, |(_, r)| r.right() + DOC_ICON_GAP * s);
    let room = Rect::new(left, band.y, (t.close.x - 2 * s - left).max(0), band.height);
    let label = text.ellipsize(t.label, room.width, false, px);
    let held = if t.close_ptr == Interaction::Pressed && p.look.style().is_none() {
        s
    } else {
        0
    };
    let cross = Rect::new(
        t.close.x + held,
        t.close.y + held,
        t.close.width,
        t.close.height,
    );
    let ink_area = icon.map_or(room, |(_, r)| r.union(&room)).union(&cross);
    let g = s * t.glyph;
    inked(c, p, glass && !t.open, ink_area, |c, o| {
        let at = |r: Rect| Rect::new(r.x - o.0, r.y - o.1, r.width, r.height);
        if let Some((icon, r)) = icon {
            let r = at(r);
            c.blit_over(r.x, r.y, icon);
        }
        text.pinned(label.lang)
            .draw(c, at(room), &label.text, false, ink, Align::Left, px);
        match p.look.style() {
            Some(_) => {
                styled::doctab::draw_glyph(c, at(cross), shape::Glyph::Cross, 7, glyph_ink, g)
            }
            None => classic::widgets::draw_doc_cross(c, at(cross), g, ink),
        }
    });
}

/// The new-tab button after a document strip's tabs: one closed tab over its + part `add` and
/// its menu part `menu` (device px, empty for none), each part lit on its own as a close box is.
/// The + and arrow draw at `glyph` times their 100% size.
#[expect(clippy::too_many_arguments)]
pub fn draw_doc_adder(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    add: Rect,
    menu: Rect,
    add_ptr: Interaction,
    menu_ptr: Interaction,
    glyph: i32,
    glass: bool,
    px: u32,
) {
    let s = p.s;
    let has_menu = !menu.is_empty();
    let body = if has_menu { add.union(&menu) } else { add };
    let hot = add_ptr != Interaction::Idle || menu_ptr != Interaction::Idle;
    match doc_tab_part(p, glass) {
        Some((st, part)) => {
            styled::doctab::draw_tab_frame(st, part, c, p, body, false, hot, body);
        }
        None => draw_tab(c, text, p, body, "", false, hot, true, body, px),
    }
    let ink = doc_glyph_ink(p, glass, doc_ink(p, glass, false));
    let well = |r: Rect| Rect::new(r.x + 2 * s, r.y + 3 * s, r.width - 4 * s, r.height - 5 * s);
    let (add, menu) = (well(add), well(menu));
    draw_lit(c, p, add, add_ptr, ink);
    if has_menu {
        draw_lit(c, p, menu, menu_ptr, ink);
    }
    let shift = |r: Rect, ptr: Interaction| {
        let d = if ptr == Interaction::Pressed && p.look.style().is_none() {
            s
        } else {
            0
        };
        Rect::new(r.x + d, r.y + d, r.width, r.height)
    };
    let (plus, arrow) = (shift(add, add_ptr), shift(menu, menu_ptr));
    let glyphs = if has_menu { plus.union(&arrow) } else { plus };
    let g = s * glyph;
    inked(c, p, glass, glyphs, |c, o| {
        let at = |r: Rect| Rect::new(r.x - o.0, r.y - o.1, r.width, r.height);
        let (plus, arrow) = (at(plus), at(arrow));
        match p.look.style() {
            Some(_) => {
                styled::doctab::draw_glyph(c, plus, shape::Glyph::Plus, 8, ink, g);
                if has_menu {
                    styled::doctab::draw_glyph(c, arrow, shape::Glyph::ArrowDown, 7, ink, g);
                }
            }
            None if !has_menu => classic::widgets::draw_doc_plus(c, plus, g, ink),
            None => {
                classic::widgets::draw_doc_plus(c, plus, g, ink);
                draw_small_arrow(c, g, arrow, ink);
            }
        }
    });
}

/// A document strip's scroll arrow in `r` (scaled), `Left` towards the first tab: Classic's arrow
/// button; off the glass a style's scrollbar arrow; on it (`glass`) the new-tab part's wash and
/// a glowing glyph, faded when greyed. Greyed outranks the pointer.
#[expect(clippy::too_many_arguments)]
pub fn draw_doc_arrow(
    c: &mut Canvas,
    p: &Paint,
    r: Rect,
    arrow: Arrow,
    enabled: bool,
    ptr: Interaction,
    glyph: i32,
    glass: bool,
) {
    let (part, g) = match arrow {
        Arrow::Left => (Part::ScrollArrowLeft, shape::Glyph::ArrowLeft),
        _ => (Part::ScrollArrowRight, shape::Glyph::ArrowRight),
    };
    if glass {
        let ink = doc_ink(p, glass, false);
        let ptr = if enabled { ptr } else { Interaction::Idle };
        draw_lit(c, p, r, ptr, ink);
        inked(c, p, glass, r, |c, o| {
            let at = Rect::new(r.x - o.0, r.y - o.1, r.width, r.height);
            styled::doctab::draw_glyph(c, at, g, 7, ink, p.s * glyph);
            if !enabled {
                c.fade(1, 2);
            }
        });
        return;
    }
    let look = p.small_look(c);
    let small = &p.small(&look);
    match small.look.style().filter(|st| st.part(part).is_some()) {
        Some(st) => st.draw(c, r, part, styled::state(enabled, ptr), small.s),
        None => classic::widgets::draw_arrow_button(c, p, r, arrow, enabled),
    }
}

/// The rect a sheet tab laid out at `r` centres its label in.
fn tab_label_rect(p: &Paint, r: Rect, open: bool) -> Rect {
    match p.look.style() {
        Some(st) if st.part(Part::TabItem).is_some() => {
            styled::tab::label_rect(st, Part::TabItem, r, open, p.s)
        }
        _ => classic::widgets::tab_label_rect(r, open, p.s),
    }
}

/// The style part a document tab is drawn with: the glass tab over the frame's glass, the style's
/// own document tab off it; none for the look's sheet tab.
fn doc_tab_part<'a>(p: &Paint<'a>, glass: bool) -> Option<(&'a crate::style::Style, Part)> {
    let st = p.look.style()?;
    let part = if glass { Part::GlassTab } else { Part::DocTab };
    st.part(part).is_some().then_some((st, part))
}

/// A close box's and the new-tab part's glyph ink off the glass: the style's [`Part::DocTab`]
/// ink when it has one, else the label's `ink`.
fn doc_glyph_ink(p: &Paint, glass: bool, ink: Color) -> Color {
    match p.look.style() {
        Some(st) if !glass => st.text_color(Part::DocTab, State::Normal).unwrap_or(ink),
        _ => ink,
    }
}

/// A document tab's ink: the caption's over the frame's glass, the button text on a solid tab.
fn doc_ink(p: &Paint, glass: bool, open: bool) -> Color {
    match p.look.style() {
        Some(st) if glass && !open => {
            let t = &st.caption_text;
            if p.active { t.color } else { t.inactive }
        }
        _ => p.cs.button_text,
    }
}

/// A close box or new-tab part `b` lit by the pointer: a toolbar button's frame in Classic, a
/// wash of `ink` in a style.
fn draw_lit(c: &mut Canvas, p: &Paint, b: Rect, ptr: Interaction, ink: Color) {
    match (p.look.style(), ptr) {
        (_, Interaction::Idle) => {}
        (Some(_), _) => styled::doctab::draw_wash(c, b, ptr, ink, p.s),
        (None, Interaction::Hot) => classic::toolbar::draw_button(c, p, b, State::Hot),
        (None, Interaction::Pressed) => classic::toolbar::draw_button(c, p, b, State::Pressed),
    }
}

/// Run `draw` for ink over `r`; with `glow`, onto a clear layer that takes the look's label glow
/// before it lands. `draw` gets the origin to take off its device rects.
fn inked(
    c: &mut Canvas,
    p: &Paint,
    glow: bool,
    r: Rect,
    draw: impl FnOnce(&mut Canvas, (i32, i32)),
) {
    if !glow || r.is_empty() {
        return draw(c, (0, 0));
    }
    let mut layer = Canvas::with_scale(r.width as u32, r.height as u32, c.scale());
    draw(&mut layer, (r.x, r.y));
    let all = layer.bounds();
    crate::look::glow_under(&mut layer, p, all);
    c.blit_over(r.x, r.y, &layer);
}

pub fn draw_page(c: &mut Canvas, p: &Paint, page: Rect) {
    if let Some(st) = p.look.style()
        && st.draw_page(c, page, p.s)
    {
        return;
    }
    classic::widgets::draw_page(c, p, page)
}

/// Whether `p`'s look splits a dialog into content over a button band ([`draw_dialog_band`]).
pub fn dialog_banded(p: &Paint) -> bool {
    p.look.style().is_some_and(|st| st.dialog_band.is_some())
}

/// A dialog's `client` (device px) split at row `band_y` under a look with a button band: the
/// content above in the window colour, the rule on row `band_y`, and below it the face the host
/// filled. Returns the paint the dialog's controls draw with, whose backdrop is the content;
/// under a look without a band this draws nothing and returns `p`.
pub fn draw_dialog_band<'a>(c: &mut Canvas, p: &Paint<'a>, client: Rect, band_y: i32) -> Paint<'a> {
    let Some(rule) = p.look.style().and_then(|st| st.dialog_band) else {
        return *p;
    };
    let content = Rect::new(client.x, client.y, client.width, band_y - client.y);
    c.fill_rect(content, p.cs.window);
    c.fill_rect(Rect::new(client.x, band_y, client.width, p.s), rule);
    p.on_content(content)
}

/// The paint [`draw_dialog_band`] returns, without drawing: for a control redrawn alone over
/// the content.
pub fn on_dialog_content<'a>(p: &Paint<'a>, client: Rect, band_y: i32) -> Paint<'a> {
    match dialog_banded(p) {
        true => p.on_content(Rect::new(
            client.x,
            client.y,
            client.width,
            band_y - client.y,
        )),
        false => *p,
    }
}

/// A program's work area `r` (device px) round its document: the style's gradient, top to foot,
/// else the scheme's button shadow.
pub fn draw_workspace(c: &mut Canvas, p: &Paint, r: Rect) {
    let Some([top, foot]) = p.look.style().and_then(|st| st.workspace) else {
        c.fill_rect(r, p.cs.button_shadow);
        return;
    };
    let stops = [
        (0.0, shape::premul(top, 255)),
        (1.0, shape::premul(foot, 255)),
    ];
    let h = f64::from(r.height.max(1));
    for y in 0..r.height {
        let v = shape::pack(shape::Stops(&stops).at((f64::from(y) + 0.5) / h));
        let ink = Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
        c.fill_rect(Rect::new(r.x, r.y + y, r.width, 1), ink);
    }
}

pub fn draw_progress(c: &mut Canvas, p: &Paint, r: Rect, fraction: f64, enabled: bool) {
    if let Some(st) = p.look.style()
        && styled::progress::draw_progress(st, c, p, r, fraction, enabled)
    {
        return;
    }
    classic::progress::draw(c, p, r, fraction, enabled)
}

/// A share of a whole (a drive's used space, a folder's part of its parent) as a bar `share` (0
/// to 1) full: a look with a share fill draws it in the progress bar's trough, else this is
/// [`draw_progress`].
pub fn draw_share_bar(c: &mut Canvas, p: &Paint, r: Rect, share: f64, enabled: bool) {
    if let Some(st) = p.look.style()
        && styled::progress::draw_share_bar(st, c, p, r, share, enabled)
    {
        return;
    }
    draw_progress(c, p, r, share, enabled)
}

/// [`draw_progress`] for a bar whose work is under way: a look with a glint sweeps it over the
/// fill while the host's clock runs ([`Canvas::clock`]). A full bar is still.
pub fn draw_running_progress(c: &mut Canvas, p: &Paint, r: Rect, fraction: f64) {
    draw_progress(c, p, r, fraction, true);
    if fraction < 1.0
        && let Some(st) = p.look.style()
    {
        styled::progress::draw_glint(st, c, p, r, fraction);
    }
}

/// The trackbar. The style draws its thumb in its state for `thumb` and
/// `focused` (whether the trackbar holds the keyboard); Classic holds the
/// thumb when `Pressed`. A vertical layout goes to [`draw_vertical_trackbar`].
/// A layout grown with the text ([`trackbar::Layout::grow`]) draws in the
/// look built again at the grown scale ([`Paint::look_grown`]).
pub fn draw_trackbar(
    c: &mut Canvas,
    p: &Paint,
    lay: &trackbar::Layout,
    enabled: bool,
    focused: bool,
    thumb: Interaction,
) {
    if lay.vertical {
        return draw_vertical_trackbar(c, p, lay, enabled, focused, thumb);
    }
    let look = p.look_grown(c, lay.grow);
    if let Some(st) = look.style()
        && styled::trackbar::draw_trackbar(st, c, p, lay, enabled, focused, thumb)
    {
        return;
    }
    classic::trackbar::draw_held(c, p, lay, enabled, thumb == Interaction::Pressed)
}

/// A vertical trackbar, from [`trackbar::layout_vertical`]; states as [`draw_trackbar`].
pub fn draw_vertical_trackbar(
    c: &mut Canvas,
    p: &Paint,
    lay: &trackbar::Layout,
    enabled: bool,
    focused: bool,
    thumb: Interaction,
) {
    let look = p.look_grown(c, lay.grow);
    if let Some(st) = look.style()
        && styled::trackbar::draw_vertical_trackbar(st, c, p, lay, enabled, focused, thumb)
    {
        return;
    }
    classic::trackbar::draw_held(c, p, lay, enabled, thumb == Interaction::Pressed)
}

/// A line of static text with its access key underlined while [`Paint::access_keys`], the same
/// in every look.
#[expect(clippy::too_many_arguments)]
pub fn draw_label(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    r: Rect,
    label: &str,
    ink: Color,
    align: Align,
    px: u32,
) {
    classic::widgets::draw_label(c, text, r, &p.label(label), false, ink, align, px, p.s)
}

/// The dotted focus rectangle on `ring`'s edge, the same in every look.
pub fn draw_focus_ring(c: &mut Canvas, p: &Paint, ring: Rect, ink: Color) {
    classic::widgets::draw_focus_ring(c, ring, p.s, ink)
}

/// A caption tab in `r` over a window's caption band
/// ([`crate::controls::captiontabs`]) for a focused window (`window_active`)
/// or another: the style's caption tabs with titles in `caption_text`, else
/// Classic's with titles in `text` at `px`.
#[expect(clippy::too_many_arguments)]
pub fn draw_caption_tab(
    c: &mut Canvas,
    text: &TextRenderer,
    caption_text: &TextRenderer,
    p: &Paint,
    r: Rect,
    tab: &crate::frame::CaptionTab,
    window_active: bool,
    px: u32,
) {
    if let Some(st) = p.look.style()
        && styled::captiontab::draw_caption_tab(st, c, caption_text, r, tab, window_active, p.s)
    {
        return;
    }
    classic::widgets::draw_caption_tab(c, text, p.cs, r, tab, window_active, px, p.s)
}

/// The size of a caption tab's close box, device px: the style's square grown by `grow` logical
/// px, or Classic's caption button from `m`, which grew with the caption.
pub fn caption_tab_close(p: &Paint, m: &crate::theme::Metrics, grow: i32) -> (i32, i32) {
    match p.look.style().and_then(|st| st.caption_tabs) {
        Some(l) => ((l.close + grow) * p.s, (l.close + grow) * p.s),
        None => (m.caption_button_width, m.caption_button_height),
    }
}

/// A marquee over `ring`: the style's selection box, else the dotted focus rectangle in `ink`.
pub fn draw_marquee(c: &mut Canvas, p: &Paint, ring: Rect, ink: Color) {
    if let Some(st) = p.look.style()
        && styled::selbox::draw_marquee(st, c, ring, p.s)
    {
        return;
    }
    classic::widgets::draw_focus_ring(c, ring, p.s, ink)
}

/// A marquee over a picture: the style's selection box, else black dots on a white line, which
/// read on any picture.
pub fn draw_picture_marquee(c: &mut Canvas, p: &Paint, ring: Rect) {
    if let Some(st) = p.look.style()
        && styled::selbox::draw_marquee(st, c, ring, p.s)
    {
        return;
    }
    classic::widgets::draw_focus_ring_on(
        c,
        ring,
        p.s,
        Color::rgb(0, 0, 0),
        Color::rgb(0xFF, 0xFF, 0xFF),
    )
}

/// The look's selection box, for a host that lays it out as solid rects;
/// None for a look that draws the dotted marquee and checkered outline.
pub fn selection_box(look: &crate::paint::Look) -> Option<crate::style::SelectionBox> {
    look.style().and_then(|st| st.selection_box)
}

/// The spinner's two arrow buttons; the style draws the button `lit` names in its state.
pub fn draw_spin_buttons(
    c: &mut Canvas,
    p: &Paint,
    up: Rect,
    down: Rect,
    enabled: bool,
    lit: Lit<Arrow>,
) {
    if let Some(st) = p.look.style()
        && styled::spin::draw_spin_buttons(st, c, p, up, down, enabled, lit)
    {
        return;
    }
    classic::widgets::draw_spin_buttons(c, p, up, down, enabled)
}

/// A push button with a transport glyph instead of a label. The glyph is 7
/// rows tall, centred: Play a triangle 4 columns wide pointing right; Pause
/// two 2 px bars 2 px apart; Previous a 2 px bar then a left-pointing
/// triangle, Next the reverse. It sits a pixel down and right in a held
/// Classic button. Greyed, it is inked flat in the style's Disabled push
/// button ink if any, else etched: shadow over a hilight copy a pixel down and right.
#[expect(clippy::too_many_arguments)]
pub fn draw_media_button(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    r: Rect,
    glyph: MediaGlyph,
    enabled: bool,
    ptr: Interaction,
    focus: bool,
    px: u32,
) {
    draw_button(c, text, p, r, "", false, ptr, enabled, focus, px);
    let s = p.s;
    let (w, h) = (if glyph == MediaGlyph::Play { 4 } else { 6 }, 7);
    let (x, y) = glyph_at(p, r, ptr, (w * s, h * s));
    ink_button_glyph(p, enabled, ptr, |d, ink| {
        draw_media_glyph(c, x + d, y + d, s, glyph, ink)
    });
}

/// A push button with `glyph` in a `size` px box centred instead of a label, inked as
/// [`draw_media_button`] inks its glyph. The glyph is drawn from shapes at the canvas's scale.
#[expect(clippy::too_many_arguments)]
pub fn draw_glyph_button(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    r: Rect,
    (glyph, size): (crate::shape::Glyph, i32),
    enabled: bool,
    ptr: Interaction,
    focus: bool,
    px: u32,
) {
    draw_button(c, text, p, r, "", false, ptr, enabled, focus, px);
    ink_face_glyph(c, p, r, ptr, (glyph, size), enabled);
}

/// `glyph` in a `size` px box on the button face `r`, placed and inked as
/// [`draw_glyph_button`] places and inks it.
fn ink_face_glyph(
    c: &mut Canvas,
    p: &Paint,
    r: Rect,
    ptr: Interaction,
    (glyph, size): (crate::shape::Glyph, i32),
    enabled: bool,
) {
    let s = p.s;
    let (x, y) = glyph_at(p, r, ptr, (size * s, size * s));
    let cs = c.scale();
    ink_button_glyph(p, enabled, ptr, |d, ink| {
        let g = crate::shape::glyph(glyph, size, s * cs, 1.0, crate::shape::premul(ink, 255));
        c.blit_over(x + d, y + d, &g.at_scale(cs));
    });
}

/// The icon an icon button shows, px a side at scale 1, and the room either side of it.
pub const BUTTON_ICON: i32 = 16;
pub const BUTTON_ICON_PAD: i32 = 4;
/// An icon button's width at scale 1: the icon and its padding.
pub const ICON_BUTTON_W: i32 = BUTTON_ICON + 2 * BUTTON_ICON_PAD;

/// A push button with `icon` (device px) centred instead of a label, placed as
/// [`draw_media_button`] places its glyph. Greyed, Classic embosses the icon's silhouette as it
/// etches a greyed glyph; the styled looks show it at half alpha.
#[expect(clippy::too_many_arguments)]
pub fn draw_icon_button(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    r: Rect,
    icon: &Canvas,
    enabled: bool,
    ptr: Interaction,
    focus: bool,
    px: u32,
) {
    let classic = !styled_button(p);
    draw_button(
        c,
        text,
        p,
        r,
        "",
        false,
        ptr,
        enabled,
        focus && !classic,
        px,
    );
    let (x, y) = glyph_at(p, r, ptr, (icon.width as i32, icon.height as i32));
    if enabled {
        c.blit_over(x, y, icon);
    } else if classic {
        ink_button_glyph(p, false, Interaction::Idle, |d, ink| {
            c.blit_over(x + d, y + d, &silhouette(icon, ink))
        });
    } else {
        c.blit_over_faded(x, y, icon, 1, 2);
    }
    // Classic's ring sits 4 px in, under the icon; this one goes 2 px in, clear of it.
    if focus && classic {
        let origin = (-(r.x / p.s), -(r.y / p.s));
        classic::widgets::draw_focus_ring_screen(
            c,
            r.inset(2 * p.s),
            p.s,
            p.cs.button_text,
            origin,
        );
    }
}

/// `icon` with every pixel `ink` at that pixel's alpha.
fn silhouette(icon: &Canvas, ink: Color) -> Canvas {
    let mut out = icon.clone();
    for px in &mut out.pixels {
        let a = *px >> 24;
        let ch = |c: u8| (c as u32 * a + 127) / 255;
        *px = a << 24 | ch(ink.r) << 16 | ch(ink.g) << 8 | ch(ink.b);
    }
    out
}

/// Whether the look draws push buttons itself; [`draw_button`] paints Classic's otherwise.
fn styled_button(p: &Paint) -> bool {
    p.look
        .style()
        .is_some_and(|st| st.part(Part::PushButton).is_some())
}

/// The top-left of a `w` x `h` glyph centred in button `r`, a pixel down and right in a held
/// Classic button.
fn glyph_at(p: &Paint, r: Rect, ptr: Interaction, (w, h): (i32, i32)) -> (i32, i32) {
    let shift = if !styled_button(p) && ptr == Interaction::Pressed {
        p.s
    } else {
        0
    };
    (
        r.x + (r.width - w) / 2 + shift,
        r.y + (r.height - h) / 2 + shift,
    )
}

/// Calls `ink` with an offset and a colour for each pass of a button glyph: once in the button's
/// text colour (held, the style's held push button ink if any); greyed, once in the style's
/// Disabled push button ink if any, else once in grey text under a style, else in
/// [`classic::widgets::greyed_passes`].
fn ink_button_glyph(p: &Paint, enabled: bool, ptr: Interaction, mut ink: impl FnMut(i32, Color)) {
    let style = p.look.style();
    let styled = styled_button(p);
    if enabled {
        let held = style.and_then(|st| styled::button::held_ink(st, Part::PushButton, ptr));
        ink(0, held.unwrap_or(p.cs.button_text));
    } else if let Some(c) = style.and_then(|st| st.text_color(Part::PushButton, State::Disabled)) {
        ink(0, c);
    } else if styled {
        ink(0, p.cs.gray_text);
    } else {
        for (d, c) in classic::widgets::greyed_passes(p.cs, p.s) {
            ink(d, c);
        }
    }
}

/// A state badge: `glyph` centred on box `r` in the selection colour, in its text colour.
pub fn draw_media_badge(c: &mut Canvas, p: &Paint, r: Rect, glyph: MediaGlyph) {
    c.fill_rect(r, p.cs.hilight);
    let (s, w) = (p.s, if glyph == MediaGlyph::Play { 4 } else { 6 });
    let (x, y) = (r.x + (r.width - w * s) / 2, r.y + (r.height - 7 * s) / 2);
    draw_media_glyph(c, x, y, s, glyph, p.cs.hilight_text);
}

fn draw_media_glyph(c: &mut Canvas, x: i32, y: i32, s: i32, glyph: MediaGlyph, ink: Color) {
    // A triangle 4 columns wide, 7 rows tall at its base, its tip the middle row.
    let tri = |c: &mut Canvas, x: i32, right: bool| {
        for k in 0..4 {
            let col = if right { k } else { 3 - k };
            c.fill_rect(Rect::new(x + col * s, y + k * s, s, (7 - 2 * k) * s), ink);
        }
    };
    let bar = |c: &mut Canvas, x: i32| c.fill_rect(Rect::new(x, y, 2 * s, 7 * s), ink);
    match glyph {
        MediaGlyph::Play => tri(c, x, true),
        MediaGlyph::Pause => {
            bar(c, x);
            bar(c, x + 4 * s);
        }
        MediaGlyph::Previous => {
            bar(c, x);
            tri(c, x + 2 * s, false);
        }
        MediaGlyph::Next => {
            tri(c, x, true);
            bar(c, x + 4 * s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::Interface;
    use crate::interfaces::theme_for;

    /// Blue's size grip in a box `r`: face, with six 3x3 dots whose corners step
    /// 4 px apart, the lowest-right ending 1 px in from the right and bottom edges.
    /// Each dot is a 2x2 square of the scheme's grip grey over a white one a
    /// pixel down and right, its other corners face.
    #[track_caller]
    fn assert_blue_grip(c: &Canvas, r: Rect) {
        let face = crate::blue::Variant::Blue
            .scheme()
            .system
            .button_face
            .argb();
        let grey = crate::blue::Variant::Blue
            .scheme()
            .size_box
            .normal
            .inner
            .argb();
        let dot: [[u32; 3]; 3] = [
            [grey, grey, face],
            [grey, grey, 0xFFFF_FFFF],
            [face, 0xFFFF_FFFF, 0xFFFF_FFFF],
        ];
        let (x0, y0) = (r.right() - 12, r.bottom() - 12);
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                let (dx, dy) = (x - x0, y - y0);
                let on = (0..11).contains(&dx)
                    && (0..11).contains(&dy)
                    && dx % 4 < 3
                    && dy % 4 < 3
                    && dx / 4 + dy / 4 >= 2;
                let want = if on {
                    dot[(dy % 4) as usize][(dx % 4) as usize]
                } else {
                    face
                };
                assert_eq!(c.get(x, y), want, "({x}, {y}) is {want:08X}");
            }
        }
    }

    /// Classic's lone close box in a 28x28 rect is the 16x14 caption button
    /// centred in it, 6 px in from the left and 7 px from the top; the rest keeps what lay under it.
    #[test]
    fn classic_centres_the_close_box_in_its_rect() {
        let theme = crate::theme::Theme::default();
        let p = theme.paint();
        let r = Rect::new(0, 0, 28, 28);
        let mut c = Canvas::new(28, 28);
        draw_close_box(&mut c, &p, r);
        let mut want = Canvas::new(16, 14);
        let whole = want.bounds();
        classic::widgets::draw_caption_button(
            &mut want,
            p.cs,
            whole,
            crate::art::glyph::Glyph::Close,
            false,
            1,
        );
        for y in 0..28 {
            for x in 0..28 {
                let inside = (6..22).contains(&x) && (7..21).contains(&y);
                let px = if inside { want.get(x - 6, y - 7) } else { 0 };
                assert_eq!(c.get(x, y), px, "({x}, {y}) is {px:08X}");
            }
        }
    }

    /// In every look an inactive window's default button draws as a plain
    /// one, and an active window's draws apart from it.
    #[test]
    fn an_inactive_windows_default_button_draws_plain_in_every_look() {
        for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = theme_for(interface);
            let text = crate::text::TextRenderer::load(&theme.fonts);
            let r = Rect::new(0, 0, 75, 23);
            let button = |active, default| {
                let p = Paint {
                    active,
                    ..theme.paint()
                };
                let mut c = Canvas::new(75, 23);
                let (ptr, px) = (Interaction::Idle, theme.fonts.size_px);
                draw_button(&mut c, &text, &p, r, "OK", default, ptr, true, false, px);
                c
            };
            assert!(
                button(false, true) == button(false, false),
                "{interface:?}: inactive default is plain"
            );
            assert!(
                button(true, true) != button(true, false),
                "{interface:?}: active default is ringed"
            );
        }
    }

    #[test]
    fn a_greyed_button_draws_no_focus_rectangle_in_any_look() {
        for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = theme_for(interface);
            let text = crate::text::TextRenderer::load(&theme.fonts);
            let p = theme.paint();
            let button = |enabled, focus| {
                let mut c = Canvas::new(75, 23);
                let (ptr, px) = (Interaction::Idle, theme.fonts.size_px);
                let r = c.bounds();
                draw_button(&mut c, &text, &p, r, "OK", false, ptr, enabled, focus, px);
                c
            };
            assert!(
                button(false, true) == button(false, false),
                "{interface:?}: a greyed focused button draws as a greyed one"
            );
            assert!(
                button(true, true) != button(true, false),
                "{interface:?}: an enabled focused button shows its focus"
            );
        }
    }

    /// Held in Classic, a check box's well turns face under its mark and a vertical trackbar's thumb speckles hilight from 2 px in.
    #[test]
    fn classic_shows_a_held_check_box_and_thumb() {
        let theme = crate::theme::Theme::default();
        let cs = &theme.colors;
        let p = theme.paint();
        let b = Rect::new(2, 2, 13, 13);
        let mut c = Canvas::new(40, 40);
        draw_checkbox(&mut c, &p, b, true, Interaction::Hot);
        assert_eq!(c.get(4, 4), cs.window.argb());
        draw_checkbox(&mut c, &p, b, true, Interaction::Pressed);
        assert_eq!(c.get(4, 4), cs.button_face.argb(), "the held well");
        assert_eq!(c.get(5, 8), cs.button_text.argb(), "the mark stays");

        let tb = crate::trackbar::TrackBar::new(0, 3);
        let lay = crate::trackbar::layout_vertical(&tb, 0, 0, 40);
        let t = lay.thumb;
        let mut c = Canvas::new(40, 60);
        draw_vertical_trackbar(&mut c, &p, &lay, true, false, Interaction::Idle);
        assert_eq!(c.get(t.x + 3, t.y + 2), cs.button_face.argb());
        draw_vertical_trackbar(&mut c, &p, &lay, true, false, Interaction::Pressed);
        assert_eq!(
            c.get(t.x + 3, t.y + 2),
            cs.button_hilight.argb(),
            "speckled"
        );
        assert_eq!(c.get(t.x + 2, t.y + 2), cs.button_face.argb());
    }

    /// Where Notepad's two 17 px bars meet, Blue fills the box plain button face, with the size grip's dots when resizable.
    #[test]
    fn a_blue_scroll_corner_is_plain_face_with_the_grip_only_when_asked() {
        let theme = theme_for(Interface::Blue);
        let r = Rect::new(3, 3, 17, 17);
        let mut c = Canvas::new(23, 23);
        draw_scroll_corner(&mut c, &theme.paint(), r, false);
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                assert_eq!(
                    c.get(x, y),
                    theme.colors.button_face.argb(),
                    "no grip: ({x}, {y})"
                );
            }
        }
        assert_eq!(c.get(2, 2), 0, "nothing outside the box");
        let mut c = Canvas::new(23, 23);
        draw_scroll_corner(&mut c, &theme.paint(), r, true);
        assert_blue_grip(&c, r);
        assert_eq!(c.get(2, 2), 0, "nothing outside the box");
    }

    /// A Blue size grip on its own (the file dialog's corner, a status bar's end)
    /// draws the same dots in its 16 px box; Classic draws its ridges.
    #[test]
    fn a_size_grip_draws_blues_dots_and_classics_ridges() {
        let r = Rect::new(2, 2, 16, 16);
        let mut c = Canvas::new(20, 20);
        let blue = theme_for(Interface::Blue);
        c.fill_rect(r, blue.colors.button_face);
        draw_size_grip(&mut c, &blue.paint(), r);
        assert_blue_grip(&c, r);
        let classic = theme_for(Interface::Classic);
        let (mut a, mut b) = (Canvas::new(20, 20), Canvas::new(20, 20));
        draw_size_grip(&mut a, &classic.paint(), r);
        classic::widgets::draw_size_grip(&mut b, &classic.colors, r, 1);
        assert!(a == b, "Classic's size grip is its ridges");
    }

    /// The grip draws its dots or ridges and nothing else: the rest of its square keeps
    /// whatever lies under it (a button's corner, a Glass band), in every look.
    #[test]
    fn a_size_grip_leaves_the_rest_of_its_square_to_what_lies_under_it() {
        let under = Color::rgb(0xFF, 0x00, 0xFF);
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for s in [1, 2] {
                let theme = theme_for(i).scaled(s);
                let r = Rect::new(0, 0, 16 * s, 16 * s);
                let mut c = Canvas::new(r.width as u32, r.height as u32);
                c.fill_rect(r, under);
                draw_size_grip(&mut c, &theme.paint(), r);
                let kept = (0..r.height)
                    .flat_map(|y| (0..r.width).map(move |x| (x, y)))
                    .filter(|&(x, y)| c.get(x, y) == under.argb())
                    .count();
                let all = (r.width * r.height) as usize;
                assert!(kept > all / 2, "{i:?}@{s}: {kept} of {all} kept");
                assert_eq!(c.get(0, 0), under.argb(), "{i:?}@{s}: top-left kept");
                let corner = (r.width - 6 * s..r.width)
                    .flat_map(|x| (r.height - 6 * s..r.height).map(move |y| (x, y)));
                assert!(
                    corner.into_iter().any(|(x, y)| c.get(x, y) != under.argb()),
                    "{i:?}@{s}: the grip draws in its corner"
                );
            }
        }
    }

    #[test]
    fn a_blue_size_grip_on_a_scale_2_canvas_doubles_every_pixel() {
        let (p, r) = (theme_for(Interface::Blue), Rect::new(0, 0, 16, 16));
        let (mut one, mut two) = (Canvas::new(16, 16), Canvas::with_scale(16, 16, 2));
        draw_size_grip(&mut one, &p.paint(), r);
        draw_size_grip(&mut two, &p.paint(), r);
        assert!(crate::look::styled::fixture::doubles(&one, &two));
    }

    #[test]
    fn a_classic_scroll_corner_draws_the_grip_only_when_asked() {
        let theme = theme_for(Interface::Classic);
        let r = Rect::new(2, 2, 16, 16);
        let (mut a, mut b) = (Canvas::new(20, 20), Canvas::new(20, 20));
        draw_scroll_corner(&mut a, &theme.paint(), r, true);
        b.fill_rect(r, theme.colors.button_face);
        classic::widgets::draw_size_grip(&mut b, &theme.colors, r, 1);
        assert!(
            a == b,
            "a Classic corner with a grip is the size grip on face"
        );
        let (mut a, mut b) = (Canvas::new(20, 20), Canvas::new(20, 20));
        draw_scroll_corner(&mut a, &theme.paint(), r, false);
        b.fill_rect(r, theme.colors.button_face);
        assert!(a == b, "a Classic corner without a grip is plain face");
    }

    /// At 200% text the corner between the grown bars draws its grip as the 100% corner at
    /// scale 2, in every look.
    #[test]
    fn a_scroll_corner_grip_grows_twice_at_200_percent_in_every_look() {
        crate::pins::fonts();
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let side = theme_for(i).look.controls_at_100().scroll;
            for s in [1, 2] {
                let big = theme_for(i).with_text_size(200).scaled(s);
                let r = Rect::new(0, 0, 2 * side * s, 2 * side * s);
                let mut grown = Canvas::new(r.width as u32, r.height as u32);
                draw_scroll_corner(&mut grown, &big.paint(), r, true);
                let doubled = theme_for(i).scaled(2 * s);
                let mut want = Canvas::new(r.width as u32, r.height as u32);
                draw_scroll_corner(&mut want, &doubled.paint(), r, true);
                assert!(grown == want, "{i:?}@{s}: the 100% corner at scale 2");
                got.push((format!("{i:?}@{s}"), crate::pins::fnv(&grown)));
            }
        }
        crate::pins::check("controls/scroll_corner_200", &got);
    }

    #[test]
    fn a_style_with_only_the_tracks_keeps_the_classic_corner() {
        use crate::look::styled::fixture::{one_part_style, solid_frames};
        use crate::style::{Layout, PartImage};
        let img = || {
            PartImage::new(
                solid_frames(&[Color::rgb(10, 0, 0)]),
                &[State::Normal],
                Layout::Vertical,
            )
        };
        let style = one_part_style(Part::ScrollTrackV, img()).with_part(Part::ScrollTrackH, img());
        let look = crate::look::Look::Styled(std::sync::Arc::new(style));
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
        let r = Rect::new(2, 2, 16, 16);
        let (mut a, mut b) = (Canvas::new(20, 20), Canvas::new(20, 20));
        draw_scroll_corner(&mut a, &p, r, true);
        b.fill_rect(r, cs.button_face);
        classic::widgets::draw_size_grip(&mut b, &cs, r, 1);
        assert!(
            a == b,
            "a corner beside Classic bars is Classic's size grip"
        );
    }

    #[test]
    fn a_style_without_a_push_button_draws_classic_icon_buttons() {
        use crate::look::styled::fixture::{one_part_style, solid_frames};
        use crate::style::{Layout, PartImage};
        let img = PartImage::new(
            solid_frames(&[Color::rgb(10, 0, 0)]),
            &[State::Normal],
            Layout::Vertical,
        );
        let styled =
            crate::look::Look::Styled(std::sync::Arc::new(one_part_style(Part::ScrollTrackV, img)));
        let classic = crate::look::Look::Classic;
        let cs = crate::theme::ColorScheme::default();
        let theme = theme_for(Interface::Classic);
        let text = crate::text::TextRenderer::load(&theme.fonts);
        let icon = monitor(1);
        let r = Rect::new(0, 0, ICON_BUTTON_W, 23);
        let draw = |look: &crate::look::Look, enabled, focus| {
            let p = Paint {
                cs: &cs,
                look,
                s: 1,
                back: crate::look::Backdrop::Face,
                active: true,
                access_keys: true,
                maximized: false,
                text: crate::theme::TextUnits::ONE,
            };
            let mut c = Canvas::new(r.width as u32, r.height as u32);
            c.fill_rect(r, cs.button_face);
            draw_icon_button(
                &mut c,
                &text,
                &p,
                r,
                &icon,
                enabled,
                Interaction::Idle,
                focus,
                11,
            );
            c
        };
        for (enabled, focus) in [(false, false), (true, true)] {
            assert!(
                draw(&styled, enabled, focus) == draw(&classic, enabled, focus),
                "enabled {enabled}, focused {focus}: the Classic button"
            );
        }
    }

    /// Classic has no hot look, and no pressed look but the push button's, a
    /// check box's and a trackbar thumb's: every other widget draws the same whatever the pointer does.
    #[test]
    fn classic_draws_the_pointer_only_on_a_held_push_button() {
        let theme = theme_for(Interface::Classic);
        let p = theme.paint();
        let text = crate::text::TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        let lay = trackbar::layout(&trackbar::TrackBar::new(3, 10), 4, 4, 80);
        let page = Rect::new(2, 22, 90, 30);
        let draw = |ptr: Interaction| {
            let mut c = Canvas::new(100, 60);
            let b = Rect::new(2, 2, 13, 13);
            draw_checkbox(&mut c, &p, b, true, ptr);
            draw_checkbox_state(&mut c, &p, Rect::new(18, 2, 13, 13), CheckState::Mixed, ptr);
            draw_radio(&mut c, &p, Rect::new(34, 2, 13, 13), false, ptr);
            draw_combo_drop(&mut c, &p, Rect::new(50, 2, 16, 17), true, ptr, false);
            draw_button_face(&mut c, &p, Rect::new(70, 2, 20, 20), true, ptr);
            let hot = ptr != Interaction::Idle;
            draw_tab(
                &mut c,
                &text,
                &p,
                Rect::new(4, 4, 40, 18),
                "Tab",
                false,
                hot,
                true,
                page,
                px,
            );
            let mut t = Canvas::new(100, 40);
            draw_trackbar(&mut t, &p, &lay, true, false, ptr);
            (c, t)
        };
        let idle = draw(Interaction::Idle);
        assert!(draw(Interaction::Hot) == idle, "Hot draws as Idle");
        let (held, thumb) = draw(Interaction::Pressed);
        assert!(thumb != idle.1, "a held thumb speckles");
        let boxes = Rect::new(2, 2, 29, 13);
        for y in 0..60 {
            for x in 0..100 {
                if !boxes.contains(x, y) {
                    assert_eq!(held.get(x, y), idle.0.get(x, y), "({x}, {y}) draws as Idle");
                }
            }
        }
        let button = |ptr| {
            let mut c = Canvas::new(80, 30);
            draw_button(
                &mut c,
                &text,
                &p,
                Rect::new(2, 2, 75, 23),
                "OK",
                false,
                ptr,
                true,
                false,
                px,
            );
            c
        };
        assert!(
            button(Interaction::Hot) == button(Interaction::Idle),
            "a hot button is at rest"
        );
        let mut pushed = Canvas::new(80, 30);
        classic::widgets::draw_button(
            &mut pushed,
            &text,
            &p,
            Rect::new(2, 2, 75, 23),
            "OK",
            false,
            true,
            true,
            false,
            px,
        );
        assert!(
            button(Interaction::Pressed) == pushed,
            "a held button is pushed"
        );
    }

    #[test]
    fn a_blue_disabled_arrow_button_still_paints_classic() {
        let theme = theme_for(Interface::Blue);
        let r = Rect::new(2, 2, 16, 16);
        let (mut a, mut b) = (Canvas::new(20, 20), Canvas::new(20, 20));
        draw_arrow_button(&mut a, &theme.paint(), r, Arrow::Down, false);
        classic::widgets::draw_arrow_button(&mut b, &theme.paint(), r, Arrow::Down, false);
        assert!(
            a == b,
            "a Blue disabled arrow button paints Classic, the arrow button in every look"
        );
    }

    #[test]
    fn a_blue_calendar_band_at_paint_scale_2_doubles_every_pixel() {
        let draw = |c: &mut Canvas, p: &Paint| {
            draw_calendar_band(c, p, Rect::new(2, 2, 30, 18).scaled(p.s), false);
        };
        assert!(
            crate::look::styled::fixture::blue_doubles_at_paint_scale_2(34, 22, draw),
            "a calendar band at s = 2 is its s = 1 pixels doubled"
        );
    }

    #[test]
    fn a_blue_size_grip_at_paint_scale_2_doubles_every_pixel() {
        let draw =
            |c: &mut Canvas, p: &Paint| draw_size_grip(c, p, Rect::new(2, 2, 16, 16).scaled(p.s));
        assert!(
            crate::look::styled::fixture::blue_doubles_at_paint_scale_2(20, 20, draw),
            "a size grip at s = 2 is its s = 1 pixels doubled"
        );
    }

    use crate::pins::fnv;

    /// The monitor icon at `s` device px per icon px.
    fn monitor(s: i32) -> Canvas {
        let mut ic = Canvas::new((BUTTON_ICON * s) as u32, (BUTTON_ICON * s) as u32);
        crate::art::icons::MONITOR.paint(&mut ic, 0, 0, s);
        ic
    }

    /// An icon button `ICON_BUTTON_W` x 23 on face, at rest, hot, held, greyed and focused.
    fn icon_buttons(interface: Interface, s: i32) -> [Canvas; 5] {
        let theme = theme_for(interface).scaled(s);
        let text = crate::text::TextRenderer::load(&theme.fonts);
        let p = theme.paint();
        let icon = monitor(s);
        let r = Rect::new(0, 0, ICON_BUTTON_W * s, 23 * s);
        let draw = |ptr, enabled, focus| {
            let mut c = Canvas::new(r.width as u32, r.height as u32);
            c.fill_rect(r, theme.colors.button_face);
            let px = theme.fonts.size_px;
            draw_icon_button(&mut c, &text, &p, r, &icon, enabled, ptr, focus, px);
            c
        };
        [
            draw(Interaction::Idle, true, false),
            draw(Interaction::Hot, true, false),
            draw(Interaction::Pressed, true, false),
            draw(Interaction::Idle, false, false),
            draw(Interaction::Idle, true, true),
        ]
    }

    #[test]
    fn access_keys_on_descenders_pin_in_every_look_at_1_and_2() {
        crate::pins::fonts();
        let mut got = Vec::new();
        for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for s in [1, 2] {
                let mut theme = theme_for(interface).scaled(s);
                theme.access_keys = true;
                let text = crate::text::TextRenderer::load(&theme.fonts);
                let (p, px) = (theme.paint(), theme.fonts.size_px);
                let mut c = Canvas::new(90 * s as u32, 100 * s as u32);
                c.fill_rect(c.bounds(), theme.colors.button_face);
                let labels = ["onl&y", "Hei&ght", "&pin", "&jump", "&quit", "Gre&yed"];
                for (i, label) in labels.into_iter().enumerate() {
                    let r = Rect::new(4, 4 + 16 * i as i32, 80, 13).scaled(s);
                    let ink = theme.colors.button_text;
                    if i == labels.len() - 1 {
                        draw_disabled_label(&mut c, &text, &p, r, label, Align::Left, px, None);
                    } else {
                        draw_label(&mut c, &text, &p, r, label, ink, Align::Left, px);
                    }
                    let below = Rect::new(0, r.bottom(), c.width as i32, 3 * s);
                    c.fill_rect(below, theme.colors.button_face);
                }
                got.push((format!("{interface:?} {s}"), fnv(&c)));
            }
        }
        crate::pins::check("look/descender_access_keys", &got);
    }

    /// A group box and a closed and an open tab, their captions live or greyed, on the face.
    fn captions(interface: Interface, s: i32, enabled: bool) -> Canvas {
        let theme = theme_for(interface).scaled(s);
        let text = crate::text::TextRenderer::load(&theme.fonts);
        let (p, px) = (theme.paint(), theme.fonts.size_px);
        let mut c = Canvas::new(130 * s as u32, 100 * s as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        let g = Rect::new(2, 10, 120, 36).scaled(s);
        let lr = Rect::new(10, 4, 80, 13).scaled(s);
        draw_group_box(&mut c, &text, &p, g, lr, "&Power schemes", enabled, px);
        let page = Rect::new(2, 74, 120, 24).scaled(s);
        draw_page(&mut c, &p, page);
        for (x, label, open) in [(6, "Gyp", false), (56, "Joy", true)] {
            let r = Rect::new(x, 56, 50, 18).scaled(s);
            draw_tab(&mut c, &text, &p, r, label, open, false, enabled, page, px);
        }
        c
    }

    #[test]
    fn greyed_group_box_and_tab_captions_pin_in_every_look_at_1_and_2() {
        crate::pins::fonts();
        let mut got = Vec::new();
        for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let ink = theme_for(interface).colors.button_text.argb();
            for s in [1, 2] {
                let (live, grey) = (captions(interface, s, true), captions(interface, s, false));
                assert!(
                    live != grey,
                    "{interface:?} {s}: the greyed captions differ"
                );
                let inked = |c: &Canvas| {
                    (0..c.height as i32)
                        .flat_map(|y| (0..c.width as i32).map(move |x| (x, y)))
                        .filter(|&(x, y)| c.get(x, y) == ink)
                        .count()
                };
                assert!(
                    inked(&live) > 0,
                    "{interface:?} {s}: live captions ink the text colour"
                );
                assert_eq!(inked(&grey), 0, "{interface:?} {s}: greyed captions don't");
                got.push((format!("{interface:?} {s}"), fnv(&grey)));
            }
        }
        crate::pins::check("look/greyed_captions", &got);
    }

    #[test]
    fn the_icon_button_pins_its_pixels_in_every_look_at_1_and_2() {
        let cases = [Interface::Classic, Interface::Blue, Interface::Glass]
            .into_iter()
            .flat_map(|i| [1, 2].map(|s| (i, s)));
        let got: Vec<_> = cases
            .map(|(interface, s)| {
                let all = icon_buttons(interface, s);
                let h = all[..4].iter().fold(0u64, |h, c| h.rotate_left(7) ^ fnv(c));
                (format!("{interface:?} {s}"), h)
            })
            .collect();
        crate::pins::check("look/icon_button", &got);
    }

    /// Apply with the administrator shield, 75 x 23 on face, at rest, held, greyed and focused.
    fn shield_buttons(interface: Interface, s: i32, shield: bool) -> [Canvas; 4] {
        let theme = theme_for(interface).scaled(s);
        let text = crate::text::TextRenderer::load(&theme.fonts);
        let (p, px) = (theme.paint(), theme.fonts.size_px);
        let r = Rect::new(0, 0, 75 * s, 23 * s);
        let draw = |ptr, enabled, focus| {
            let mut c = Canvas::new(r.width as u32, r.height as u32);
            c.fill_rect(r, theme.colors.button_face);
            draw_shield_button(
                &mut c, &text, &p, r, "&Apply", shield, false, ptr, enabled, focus, px,
            );
            c
        };
        [
            draw(Interaction::Idle, true, false),
            draw(Interaction::Pressed, true, false),
            draw(Interaction::Idle, false, false),
            draw(Interaction::Idle, true, true),
        ]
    }

    #[test]
    fn the_shield_button_pins_its_pixels_in_every_look_at_1_and_2() {
        crate::pins::fonts();
        let mut got = Vec::new();
        for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for s in [1, 2] {
                let all = shield_buttons(interface, s, true);
                for (name, c) in ["rest", "held", "greyed", "focused"].iter().zip(&all) {
                    got.push((format!("{interface:?} {s} {name}"), fnv(c)));
                }
            }
        }
        crate::pins::check("look/shield_button", &got);
    }

    /// The shield changes each state's pixels, the states draw apart, and the shield's left edge
    /// and the label's right edge sit about as far in from the sides.
    #[test]
    fn the_shield_shows_in_every_state_and_centres_with_the_label() {
        crate::pins::fonts();
        for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = theme_for(interface);
            let text = crate::text::TextRenderer::load(&theme.fonts);
            let (p, px) = (theme.paint(), theme.fonts.size_px);
            let r = Rect::new(0, 0, 75, 23);
            let plain = shield_buttons(interface, 1, false);
            let shielded = shield_buttons(interface, 1, true);
            for (i, a) in shielded.iter().enumerate() {
                assert!(*a != plain[i], "{interface:?}: state {i} shows the shield");
                for b in &shielded[i + 1..] {
                    assert!(a != b, "{interface:?}: each state draws apart");
                }
            }
            let mut bare = Canvas::new(75, 23);
            bare.fill_rect(r, theme.colors.button_face);
            let ptr = Interaction::Idle;
            draw_button(&mut bare, &text, &p, r, "", false, ptr, true, false, px);
            let inked: Vec<i32> = (0..75)
                .filter(|&x| (5..18).any(|y| shielded[0].get(x, y) != bare.get(x, y)))
                .collect();
            let (left, right) = (inked[0], 74 - inked[inked.len() - 1]);
            assert!(
                (left - right).abs() <= 3,
                "{interface:?}: {left} px in on the left, {right} on the right"
            );
        }
    }

    #[test]
    fn a_focused_icon_button_pins_its_pixels_in_every_look_at_1_and_2() {
        let cases = [Interface::Classic, Interface::Blue, Interface::Glass]
            .into_iter()
            .flat_map(|i| [1, 2].map(|s| (i, s)));
        let got: Vec<_> = cases
            .map(|(interface, s)| {
                let h = fnv(&icon_buttons(interface, s)[4]);
                (format!("{interface:?} {s}"), h)
            })
            .collect();
        crate::pins::check("look/icon_button_focused", &got);
    }

    /// Classic's focus ring runs 2 px in, between the button's edge and the icon, and leaves the
    /// icon whole; greyed, the icon's solid pixels are the button shadow, its silhouette.
    #[test]
    fn a_classic_icon_button_rings_its_focus_clear_of_the_icon_and_embosses_it_greyed() {
        let cs = theme_for(Interface::Classic).colors;
        for s in [1, 2] {
            let icon = monitor(s);
            let (x0, y0) = (BUTTON_ICON_PAD * s, (23 - BUTTON_ICON) * s / 2);
            let [idle, _, _, grey, focused] = icon_buttons(Interface::Classic, s);
            let (w, h) = (ICON_BUTTON_W * s, 23 * s);
            let changed: Vec<(i32, i32)> = (0..h)
                .flat_map(|y| (0..w).map(move |x| (x, y)))
                .filter(|&(x, y)| focused.get(x, y) != idle.get(x, y))
                .collect();
            assert!(!changed.is_empty(), "the ring shows at {s}");
            let ring = Rect::new(0, 0, w, h).inset(2 * s);
            let inner = ring.inset(s);
            for &(x, y) in &changed {
                assert!(
                    ring.contains(x, y) && !inner.contains(x, y),
                    "({x}, {y}) is on the ring 2 px in at {s}"
                );
            }
            for y in 0..BUTTON_ICON * s {
                for x in 0..BUTTON_ICON * s {
                    if icon.get(x, y) >> 24 == 0xFF {
                        assert_eq!(
                            grey.get(x0 + x, y0 + y),
                            cs.button_shadow.argb(),
                            "({x}, {y})"
                        );
                    }
                }
            }
        }
    }

    /// The icon sits centred, the same pixels as the icon itself; held in Classic it moves a
    /// pixel down and right; greyed it differs from at rest.
    #[test]
    fn the_icon_button_centres_its_icon_and_greys_it() {
        for s in [1, 2] {
            let icon = monitor(s);
            let (x0, y0) = (BUTTON_ICON_PAD * s, (23 - BUTTON_ICON) * s / 2);
            let opaque: Vec<(i32, i32)> = (0..BUTTON_ICON * s)
                .flat_map(|y| (0..BUTTON_ICON * s).map(move |x| (x, y)))
                .filter(|&(x, y)| icon.get(x, y) >> 24 == 0xFF)
                .collect();
            assert!(!opaque.is_empty());
            let [idle, _, held, grey, _] = icon_buttons(Interface::Classic, s);
            for &(x, y) in &opaque {
                assert_eq!(
                    idle.get(x0 + x, y0 + y),
                    icon.get(x, y),
                    "at rest ({x}, {y})"
                );
                let (hx, hy) = (x0 + x + s, y0 + y + s);
                assert_eq!(held.get(hx, hy), icon.get(x, y), "held ({x}, {y})");
            }
            assert!(grey != idle, "greyed at {s}");
            for interface in [Interface::Blue, Interface::Glass] {
                let [idle, ..] = icon_buttons(interface, s);
                for &(x, y) in &opaque {
                    let at = idle.get(x0 + x, y0 + y);
                    assert_eq!(at, icon.get(x, y), "{interface:?} at {s} ({x}, {y})");
                }
            }
        }
    }

    /// A trackbar laid out twice its size draws, in every look and state, as its 100% self does
    /// at scale 2: Classic's pattern doubled, Blue's and Glass's parts drawn afresh at the grown
    /// scale; upright too, with a volume slider's boost zone.
    #[test]
    fn a_trackbar_grown_twice_draws_as_its_100_percent_self_at_scale_2() {
        let flat = trackbar::TrackBar::new(3, 11);
        let upright = trackbar::TrackBar::new(2, 7).boosted(Some(5));
        let lays = [
            (
                trackbar::layout(&flat, 0, 0, 71),
                trackbar::layout_grown(&flat, 0, 0, 142, 2),
            ),
            (
                trackbar::layout_vertical_with(&upright, 0, 0, 71, 21, 1),
                trackbar::layout_vertical_with(&upright, 0, 0, 142, 21, 2),
            ),
        ];
        let states = [
            (true, false, Interaction::Idle),
            (true, true, Interaction::Hot),
            (true, false, Interaction::Pressed),
            (false, false, Interaction::Idle),
        ];
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = theme_for(i);
            let (at_2, grown) = (theme.scaled(2), theme.with_text_size(200));
            for (one, two) in &lays {
                for (enabled, focused, ptr) in states {
                    let draw = |p: &Paint, lay: &trackbar::Layout| {
                        let mut c = Canvas::new(150, 150);
                        draw_trackbar(&mut c, p, lay, enabled, focused, ptr);
                        c
                    };
                    assert!(
                        draw(&at_2.paint(), one) == draw(&grown.paint(), two),
                        "{i:?}, vertical {}, {enabled} {focused} {ptr:?}",
                        one.vertical
                    );
                }
            }
        }
    }

    #[test]
    fn grown_text_check_boxes_and_radios_grow_with_their_label_gaps() {
        use crate::classic::widgets::CheckState;
        use crate::interfaces::theme_with;
        use crate::paint::Look;
        use crate::style::Check;
        let glass = crate::glass::Settings::default();
        let looks = [
            ("Classic", theme_for(Interface::Classic)),
            ("Blue", theme_for(Interface::Blue)),
            (
                "Blue dark",
                theme_with(Interface::Blue, crate::blue::Variant::Blue, true, &glass),
            ),
            ("Glass", theme_for(Interface::Glass)),
            (
                "Glass dark",
                theme_with(Interface::Glass, Default::default(), true, &glass),
            ),
        ];
        let mut got = Vec::new();
        let mut odd = false;
        for (i, look) in &looks {
            let at_100 = look.controls();
            for pct in [125, 150, 175] {
                let base = look.with_text_size(pct);
                let cm = base.controls();
                assert_eq!(cm.check, base.text.len(at_100.check), "{i} {pct}%");
                assert_eq!(cm.radio, base.text.len(at_100.radio), "{i} {pct}%");
                if pct == 150 {
                    assert_eq!(cm.check, 20, "{i}: a 13 px check box is 20 px at 150%");
                }
                odd |= cm.check % 2 == 1;
                assert!(
                    cm.check_label - cm.check >= at_100.check_label - at_100.check,
                    "{i} {pct}%: the check box's label gap keeps up"
                );
                assert!(
                    cm.radio_label - cm.radio >= at_100.radio_label - at_100.radio,
                    "{i} {pct}%: the radio's label gap keeps up"
                );
                for s in [1, 2] {
                    let theme = base.scaled(s);
                    let p = theme.paint();
                    let styled = p.look.style().is_some();
                    let mut frames: Vec<u64> = Vec::new();
                    let mut draw = |name: &str, side: i32, f: &dyn Fn(&mut Canvas, Rect)| {
                        let (b, room) = (Rect::new(2 * s, 2 * s, side * s, side * s), side + 4);
                        let mut c = Canvas::new((room * s) as u32, (room * s) as u32);
                        c.fill_rect(c.bounds(), theme.colors.button_face);
                        f(&mut c, b);
                        let face = theme.colors.button_face.argb();
                        let mid = b.y + b.height / 2;
                        let at = format!("{i} {pct}% {name} {s}");
                        for x in [b.x, b.right() - 1] {
                            assert_ne!(c.get(x, mid), face, "{at}: fills its {side} px box");
                        }
                        for x in [b.x - 1, b.right()] {
                            assert_eq!(c.get(x, mid), face, "{at}: stays in its box");
                        }
                        let h = crate::pins::fnv(&c);
                        assert!(!frames.contains(&h), "{at}: its own picture");
                        frames.push(h);
                        got.push((at, h));
                    };
                    let ptrs: &[Interaction] = if styled {
                        &[Interaction::Idle, Interaction::Hot, Interaction::Pressed]
                    } else {
                        &[Interaction::Idle, Interaction::Pressed]
                    };
                    for state in [CheckState::Off, CheckState::On, CheckState::Mixed] {
                        for &ptr in ptrs {
                            // Classic's held mixed box is its greyed one, drawn below.
                            if !styled && state == CheckState::Mixed && ptr == Interaction::Pressed
                            {
                                continue;
                            }
                            draw(&format!("check {state:?} {ptr:?}"), cm.check, &|c, b| {
                                draw_checkbox_state(c, &p, b, state, ptr)
                            });
                        }
                    }
                    draw("check greyed", cm.check, &|c, b| {
                        draw_checkbox_state_disabled(c, &p, b, CheckState::On)
                    });
                    let radio_ptrs = if styled { ptrs } else { &ptrs[..1] };
                    for on in [false, true] {
                        for &ptr in radio_ptrs {
                            draw(&format!("radio {on} {ptr:?}"), cm.radio, &|c, b| {
                                draw_radio(c, &p, b, on, ptr)
                            });
                        }
                    }
                    draw("radio greyed", cm.radio, &|c, b| {
                        draw_radio_disabled(c, &p, b, true)
                    });
                    if s == 1 || !styled {
                        continue;
                    }
                    // At scale 2 the grown art is a fresh drawing: the radio's corners are clear
                    // and its curved edge is anti-aliased; the box keeps its 100% corners.
                    let c = Canvas::new(1, 1);
                    let side = Rect::new(0, 0, cm.check * s, cm.check * s);
                    let grown = p.choice_look(&c, side);
                    let own = p.small_look(&c);
                    let part = |l: &Look, part| l.style().and_then(|st| st.part(part).cloned());
                    let radio = part(&grown, Part::Radio).expect("a styled radio");
                    let f = radio.check_frame(Check::Unchecked, State::Normal);
                    assert_eq!(
                        f.width,
                        cm.check * s,
                        "{i} {pct}%: the radio is painted grown"
                    );
                    let alpha = |img: &crate::style::PartImage, x, y| img.atlas.get(x, y) >> 24;
                    for (x, y) in [(f.x, f.y), (f.right() - 1, f.bottom() - 1)] {
                        assert_eq!(alpha(&radio, x, y), 0, "{i} {pct}%: a clear radio corner");
                    }
                    let soft = (f.y..f.bottom())
                        .any(|y| (f.x..f.right()).any(|x| (1..255).contains(&alpha(&radio, x, y))));
                    assert!(
                        soft,
                        "{i} {pct}%: the radio's edge is anti-aliased at scale 2"
                    );
                    let (big, small) = (
                        part(&grown, Part::CheckBox).unwrap(),
                        part(&own, Part::CheckBox).unwrap(),
                    );
                    let (bf, sf) = (
                        big.check_frame(Check::Unchecked, State::Normal),
                        small.check_frame(Check::Unchecked, State::Normal),
                    );
                    assert_eq!(
                        alpha(&big, bf.right() - 1, bf.y),
                        alpha(&small, sf.right() - 1, sf.y),
                        "{i} {pct}%: the grown box keeps its corner"
                    );
                }
            }
        }
        assert!(odd, "an odd grown side is drawn");
        crate::pins::check("look/choices_grown", &got);
    }
}
