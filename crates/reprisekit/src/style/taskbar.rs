//! The taskbar drawn through a [`Style`].

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use crate::icon;
use crate::raster::{Canvas, Rect};
use crate::shape::{ellipse, mix, pack, unpack};
use crate::style::{Art, Part, State, Style};
use crate::taskbar::{
    Edge, PAGER_BOLD, PagerMark, PopupCell, TaskbarLayout, TaskbarState, draw_bar_icon,
    quick_icon_origin,
};
use crate::text::{Align, TextRenderer};
use crate::theme::{Color, Theme};

mod buttons;
mod start;

/// Where a Start pill's label starts, design px in from the pill's left.
pub(crate) const START_LABEL_X: i32 = 35;

pub(crate) use buttons::pager_tile_rect;
pub use buttons::{
    EDGE_LEFT, EDGE_NEXT_LEFT, EDGE_PREV_RIGHT, EDGE_RIGHT, EDGE_ROW_END, EDGE_ROW_START,
    task_draws_spot,
};
use buttons::{
    PAGER_DIM, Span, Spot, draw_dimmed_number, draw_labelled, draw_pager_underline,
    draw_slot_edges, draw_slot_light, draw_slot_light_foot, draw_spot, draw_task_button, is_lit,
    label_pair, lights_slots, ring_hovered, stacked,
};
pub use start::draw_start_above;
use start::{draw_orb, draw_start_pill};
pub(crate) use start::{keeps_orb_bloom, orb_bloom};

/// Atlas row of [`Part::Taskbar`] an unlocked bar's grip hairline takes its colour from.
const GRIP_ROW: i32 = 27;

/// A Glass bar's dark and light edge lines along its inner edge, design px.
pub(crate) const GLASS_BAR_EDGE_ROWS: i32 = 2;

/// Draws the bar into `canvas` (sized to `layout`) through `style`.
pub fn draw_taskbar(
    canvas: &mut Canvas,
    style: &Style,
    theme: &Theme,
    text: &TextRenderer,
    start_text: &TextRenderer,
    layout: &TaskbarLayout,
    state: &TaskbarState,
) {
    draw_taskbar_on(canvas, style, theme, text, start_text, layout, state, false);
}

/// [`draw_taskbar`]; with `replace` the bar replaces what the canvas holds inside its clip, its
/// background copied from the one kept for the bar's size.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_taskbar_on(
    canvas: &mut Canvas,
    style: &Style,
    theme: &Theme,
    text: &TextRenderer,
    start_text: &TextRenderer,
    layout: &TaskbarLayout,
    state: &TaskbarState,
    replace: bool,
) {
    let s = theme.scale.max(1);
    // `theme` is already at scale `s`, so its font size is in device pixels.
    let size = theme.fonts.size_px;
    let icon_px = theme.icon_size();

    let labelled = !layout.icons_only && style.part(Part::TaskLabel).is_some();
    if replace {
        canvas.copy_from(&background(canvas, style, layout, labelled, s));
    } else {
        draw_background(canvas, style, layout, labelled, s);
    }
    if style.taskbar.orb_rise.is_some_and(|o| o.see_through) {
        clear_edge_under_disc(canvas, layout, s);
    }

    let st = layout.start;
    if style.taskbar.orb {
        if layout.start_orb(state.start_pressed) == layout.start_above {
            draw_orb(canvas, style, layout, state, 0, 0, s);
        }
    } else {
        style.draw(canvas, st, Part::StartButton, start_state(state), s);
        draw_start_pill(canvas, style, start_text, st, state, theme.line_growth(), s);
    }
    if let Some(bar) = style.part(Part::Taskbar) {
        let f = bar.frame(State::Normal);
        let row = |y: i32| bar.atlas.get(f.x, f.y + y * bar.scale);
        // A Glass bar is one colour inside its edge lines, so its grips take the bar's dark and
        // light edge rows instead.
        let inks = if style.glass.is_some() {
            (0..GLASS_BAR_EDGE_ROWS).map(row).collect()
        } else {
            vec![row(GRIP_ROW)]
        };
        for g in &layout.grips {
            for (k, &ink) in (0..).zip(&inks) {
                let line = if layout.edge.is_side() {
                    Rect::new(g.x, g.y + k * s, g.width, s)
                } else {
                    Rect::new(g.x + k * s, g.y, s, g.height)
                };
                for y in line.y..line.bottom() {
                    for x in line.x..line.right() {
                        canvas.put_raw(x, y, ink);
                    }
                }
            }
        }
    }

    let popup_ink = |lit: Option<State>| {
        lit.and_then(|st| style.text_color(Part::TaskButton, st))
            .unwrap_or(style.bar_text)
    };
    let mut fallback: Option<Canvas> = None;
    for (i, r) in layout.quick.iter().enumerate() {
        if state.quick_pressed == Some(i) {
            style.draw(canvas, *r, Part::TaskButton, State::Checked, s);
        } else if state.quick_hot == Some(i) {
            draw_cell(canvas, style, *r, State::Hot, s);
        }
        let at = quick_icon_origin(*r, icon_px, s);
        let ic = state.quick_icons.get(i).and_then(Option::as_deref);
        let lit = if state.quick_pressed == Some(i) {
            Some(State::Checked)
        } else {
            (state.quick_hot == Some(i)).then_some(State::Hot)
        };
        blit_icon(
            canvas,
            theme,
            ic,
            &mut fallback,
            icon_px,
            at,
            popup_ink(lit),
        );
    }
    if let Some(r) = layout.quick_more {
        let lit = popup_state(state.quick_more);
        if let Some(st) = lit {
            draw_cell(canvas, style, r, st, s);
        }
        crate::taskbar::draw_more(canvas, r, popup_ink(lit), s);
    }
    let lights = lights_slots(style);
    let tile_asks = style
        .part(Part::PagerTile)
        .is_some_and(|p| p.states.contains(&State::Attention));
    for (i, (r, b)) in layout.pager.iter().zip(&state.pager).enumerate() {
        let drop = state.pager_drop == Some(i);
        let hot = state.pager_hot == Some(i) || drop;
        let asks = b.attention && !b.current;
        let label = (i + 1).to_string();
        let (ink, alpha) = match state.pager_mark {
            // A drop target takes the hot tile: the slot edges alone are too faint to aim at.
            PagerMark::Light if lights && drop && style.part(Part::PagerTile).is_some() => {
                let at = pager_tile_rect(text, *r, size, s);
                style.draw(canvas, at, Part::PagerTile, State::Hot, s);
                ring_hovered(canvas, style, at, s);
                (style.bar_text, 0xFF)
            }
            PagerMark::Light if lights => {
                if asks && tile_asks {
                    let at = pager_tile_rect(text, *r, size, s);
                    style.draw(canvas, at, Part::PagerTile, State::Attention, s);
                }
                if b.current {
                    draw_slot_light_foot(
                        canvas,
                        style,
                        Part::PagerLight,
                        *r,
                        State::Hot,
                        s,
                        layout.edge,
                    );
                }
                if hot && !(asks && tile_asks) {
                    draw_slot_edges(canvas, style, *r, State::Hot, s, layout.edge);
                    ring_hovered(canvas, style, *r, s);
                }
                let alpha = if b.current || asks { 0xFF } else { PAGER_DIM };
                (style.bar_text, alpha)
            }
            PagerMark::Tile if style.part(Part::PagerTile).is_some() => {
                let tile = match (b.current, hot) {
                    (true, true) => Some(State::CheckedHot),
                    (true, false) => Some(State::Checked),
                    (false, _) if asks && tile_asks => Some(State::Attention),
                    (false, true) => Some(State::Hot),
                    (false, false) => None,
                };
                if let Some(st) = tile {
                    let at = pager_tile_rect(text, *r, size, s);
                    style.draw(canvas, at, Part::PagerTile, st, s);
                    if st == State::Hot {
                        ring_hovered(canvas, style, at, s);
                    }
                }
                (style.bar_text, 0xFF)
            }
            _ => {
                let lit = if b.current {
                    Some(State::Checked)
                } else if asks {
                    Some(attention_state(style))
                } else if hot {
                    Some(State::Hot)
                } else {
                    None
                };
                if let Some(st) = lit {
                    draw_cell(canvas, style, *r, st, s);
                }
                (popup_ink(lit), 0xFF)
            }
        };
        if alpha == 0xFF {
            text.draw(canvas, *r, &label, PAGER_BOLD, ink, Align::Center, size);
        } else {
            draw_dimmed_number(canvas, text, *r, &label, ink, alpha, size);
        }
        if b.occupied {
            draw_pager_underline(
                canvas,
                crate::taskbar::pager_underline(text, *r, size, s),
                ink,
                alpha,
            );
        }
    }

    let shape = style.taskbar.with_icon_grow(theme.metrics.icon_grow / s);
    let task_px = shape.task_icon * s;
    let mut task_fallback: Option<Canvas> = None;
    let count = layout.tasks.len().min(state.tasks.len());
    let float = state.task_float.filter(|&(i, _)| i < count);
    let floated = |i: usize| float.is_some_and(|(f, _)| f == i);
    let shift = |i: usize| state.task_shift.get(i).copied().unwrap_or(0);
    let states: Vec<State> = (0..count).map(|i| task_state(style, state, i)).collect();
    let fronts: Vec<(Rect, Vec<Rect>)> = (0..count)
        .map(|i| {
            let slot = layout.tasks[i];
            let at = match float {
                Some((f, a)) if f == i => layout.placed_along(slot, a * s),
                _ => layout.moved_along(slot, shift(i) * s),
            };
            stacked(style, at, layout.stacks.get(i).copied(), s)
        })
        .collect();
    let home =
        |i: usize| shift(i) == 0 && !floated(i) && state.task_fade.get(i).is_none_or(|&l| l >= 1.0);
    let abut = |i: usize| {
        labelled
            && i + 1 < count
            && !layout.pinned_idle(i)
            && !layout.pinned_idle(i + 1)
            && home(i)
            && home(i + 1)
            && fronts[i].1.is_empty()
            && fronts[i].0.right() == fronts[i + 1].0.x
    };
    let pointer = |r: Rect| state.task_hot_x.map(|x| r.x + x * s);
    let strength = state.task_spot_fade.unwrap_or(1.0);
    let order = (0..count)
        .filter(|&i| !floated(i))
        .chain(float.map(|(f, _)| f));
    crate::taskbar::draw_ghosts(canvas, state);
    let mut fade = crate::taskbar::ButtonFade::default();
    for i in order {
        let (r, edges) = &fronts[i];
        let whole = edges.iter().fold(*r, |u, e| u.union(e));
        fade.next(canvas, state, layout, (i, whole), s);
        let task = &state.tasks[i];
        let held = state.task_pressed == Some(i);
        let badge = (style.task_badge.as_ref())
            .zip(state.task_badge.get(i).copied().flatten())
            .map(|(paint, n)| {
                let art = paint(&crate::taskbar::badge_text(n), &theme.colors, s);
                let at = crate::taskbar::badge_at(*r, art.width as i32, s);
                (art, at)
            });
        let draw_badge = |canvas: &mut Canvas| {
            if let Some((art, (x, y))) = &badge {
                canvas.blit_over(*x, *y, art);
            }
        };
        if layout.pinned_idle(i) {
            let bare = if held {
                Some(State::Pressed)
            } else if state.task_hot == Some(i) || floated(i) {
                Some(State::Hot)
            } else {
                None
            };
            if let Some(st) = bare
                && !draw_slot_light(canvas, style, *r, st, s, layout.edge)
            {
                let span = Span {
                    x: r.x,
                    right: r.right(),
                    pointer: pointer(*r),
                    strength,
                };
                draw_task_button(canvas, style, task, Part::TaskButton, *r, st, span, s);
            }
            if bare == Some(State::Hot) {
                ring_hovered(canvas, style, *r, s);
            }
            let o = if held { s } else { 0 };
            let at = (
                r.x + (r.width - task_px) / 2 + o,
                r.y + (r.height - task_px) / 2 + o,
            );
            let ic = task.icon.as_deref();
            let ink = popup_ink(bare);
            blit_icon(canvas, theme, ic, &mut task_fallback, task_px, at, ink);
            draw_badge(canvas);
            continue;
        }
        let button_state = states[i];
        let edges_in = edge_state(style, button_state);
        let pair = if labelled {
            label_pair(style, *r, s)
        } else {
            0
        };
        let span = Span {
            x: r.x + pair,
            right: edges.last().map_or(r.right() - pair, |e| e.right()),
            pointer: pointer(*r),
            strength,
        };
        let lit_edges = style
            .task_spot()
            .filter(|_| is_lit(button_state))
            .and_then(|t| Some(&t.fit).zip(t.edges.as_ref()))
            .filter(|(_, f)| f.base.states.contains(&edges_in));
        for (k, e) in edges.iter().enumerate() {
            match lit_edges {
                Some((fit, f)) => {
                    let spot = Spot {
                        fit,
                        span,
                        glow: task.glow,
                    };
                    draw_spot(canvas, &spot, f, *e, edges_in, k, s);
                }
                None => style.draw_nth(canvas, *e, Part::TaskStack, edges_in, k, s),
            }
        }
        if labelled {
            let prev = (i > 0 && abut(i - 1)).then(|| states[i - 1]);
            let next = abut(i).then(|| states[i + 1]);
            draw_labelled(canvas, style, task, *r, button_state, prev, next, span, s);
        } else {
            let part = Part::TaskButton;
            draw_task_button(canvas, style, task, part, *r, button_state, span, s);
        }
        if button_state == State::Hot {
            ring_hovered(canvas, style, whole, s);
        }
        if let (Some(paint), Some(pr)) = (
            &style.task_progress,
            state.task_progress.get(i).copied().flatten(),
        ) {
            let art = paint(&pr, &theme.colors, r.width / s, r.height / s, s);
            canvas.blit_over(r.x, r.y, &art);
        }
        let pushed = matches!(
            button_state,
            State::Checked | State::CheckedHot | State::Attention
        ) && style.task_nudge;
        let o = if pushed || held { s } else { 0 };
        let lb = shape.labelled;
        let label = (!layout.icons_only).then(|| {
            let label_x = r.x + lb.text_x * s + o;
            let mut label = Rect::new(
                label_x,
                r.y + o,
                (r.right() - 4 * s - label_x).max(0),
                r.height,
            );
            if let Some((_, (x, _))) = badge {
                label = crate::taskbar::label_before_badge(label, x, s);
            }
            let title =
                text.ellipsize_showing_keeping(&task.title, task.keep, label.width, false, size);
            title.map(|t| (label, t))
        });
        let narrow = r.width < (lb.icon_x + lb.icon_box) * s;
        let icon_button = layout.icons_only && style.taskbar.icon_button.is_some();
        let icon_x = if narrow || icon_button || matches!(label, Some(None)) {
            r.x + (r.width - task_px) / 2
        } else {
            r.x + lb.icon_x * s + (lb.icon_box * s - task_px) / 2
        };
        let icon_at = (icon_x + o, r.y + (r.height - task_px) / 2 + o);
        // A look may ink the label per button state (dark on a light face,
        // light on a dark checked one); the bar's own ink otherwise.
        let ink = style
            .text_color(Part::TaskButton, button_state)
            .unwrap_or(style.bar_text);
        if !(narrow && r.width < task_px + 2 * o) {
            let ic = task.icon.as_deref();
            blit_icon(canvas, theme, ic, &mut task_fallback, task_px, icon_at, ink);
        }
        draw_badge(canvas);
        let Some(Some((label, title))) = label else {
            continue;
        };
        text.pinned(title.lang)
            .draw(canvas, label, &title.text, false, ink, Align::Left, size);
    }
    fade.end(canvas);

    if let Some(r) = layout.more {
        let asks = state.more.attention.lit() && !state.more.open;
        let lit = if asks {
            Some(attention_state(style))
        } else {
            popup_state(state.more)
        };
        let st = lit.unwrap_or(State::Normal);
        draw_cell(canvas, style, r, st, s);
        crate::taskbar::draw_more(canvas, r, popup_ink(lit), s);
    }

    crate::taskbar::draw_tray(canvas, layout, state, style.bar_text, s);
    if let Some(r) = layout.chevron {
        if layout.tray_arrow {
            let mut cell = state.chevron;
            cell.hot |= state.focus == Some(crate::taskbar::TaskbarHit::Chevron);
            if let Some(art) = &style.tray_arrow {
                draw_blue_tray_arrow(canvas, r, art, cell, s);
            }
        } else {
            let lit = popup_state(state.chevron);
            if let Some(st) = lit {
                draw_cell(canvas, style, r, st, s);
            }
            let ink = popup_ink(lit);
            let q = crate::taskbar::mark_px(r.width, s);
            layout.edge.draw_art(canvas, r, |c, at| {
                crate::taskbar::draw_chevron(c, at, ink, q)
            });
        }
    }

    let lines: Vec<&str> = state.clock.split('\n').collect();
    match layout.clock_lines {
        Some(at) if lines.len() > 1 => crate::taskbar::draw_clock_lines(
            canvas,
            text,
            layout.clock,
            &lines,
            at,
            style.bar_text,
            size,
            s,
        ),
        _ => text.draw(
            canvas,
            layout.clock,
            &state.clock,
            false,
            style.bar_text,
            Align::Center,
            crate::taskbar::clock_px(text, &state.clock, layout.clock.width, size),
        ),
    }
    if let (Some(r), Some(lines)) = (layout.meter, &state.meter) {
        let px = crate::netmeter::font_px(text, size, r.height, s);
        crate::netmeter::draw(canvas, text, r, lines, style.bar_text, px);
    }
    if let Some(r) = layout.show_desktop {
        let st = if state.show_desktop_hot {
            State::Hot
        } else {
            State::Normal
        };
        if style.part(Part::ShowDesktop).is_some() {
            canvas.clear_rect(r);
            layout.edge.draw_art(canvas, r, |c, at| {
                style.draw(c, at, Part::ShowDesktop, st, s)
            });
        } else {
            draw_cell(canvas, style, r, st, s);
        }
    }
}

/// A bar cell `r` drawn as a lone task button in `state`, ringed when hovered ([`ring_hovered`]).
fn draw_cell(canvas: &mut Canvas, style: &Style, r: Rect, state: State, s: i32) {
    style.draw(canvas, r, Part::TaskButton, state, s);
    if state == State::Hot {
        ring_hovered(canvas, style, r, s);
    }
}

/// The bar's band, its task row's label band and the tray's well.
fn draw_background(
    canvas: &mut Canvas,
    style: &Style,
    layout: &TaskbarLayout,
    labelled: bool,
    s: i32,
) {
    let full = Rect::new(0, 0, layout.width, layout.height);
    layout.edge.draw_art(canvas, full, |canvas, along| {
        style.draw(canvas, along, Part::Taskbar, State::Normal, s);
        if let Some((x0, x1)) = label_row(layout, labelled, s) {
            let row = Rect::new(x0, 0, x1 - x0, along.height);
            style.draw(canvas, row, Part::LabelRow, State::Normal, s);
        }
        if !layout.notification.is_empty() {
            let well = layout.to_along(layout.notification);
            style.draw(canvas, well, Part::TrayArea, State::Normal, s);
        }
    });
}

/// Under a see-through disc standing past the bar, a Glass bar's edge rows give way to the glass
/// just inside them by the disc's cover, so the orb covers the edge instead of showing it through.
fn clear_edge_under_disc(canvas: &mut Canvas, layout: &TaskbarLayout, s: i32) {
    let Some(d) = layout
        .start_disc
        .filter(|_| layout.disc_past_bar().is_some())
    else {
        return;
    };
    let (rows, h) = (GLASS_BAR_EDGE_ROWS * s, layout.height);
    let (edge, inside) = match layout.edge {
        Edge::Bottom => (0..rows, rows),
        Edge::Top => (h - rows..h, h - rows - 1),
        Edge::Left | Edge::Right => return,
    };
    let r = f64::from(d.width) / 2.0;
    let (cx, cy) = (f64::from(d.x) + r, f64::from(d.y) + r);
    for x in d.x..d.right() {
        let glass = unpack(canvas.get(x, inside));
        for y in edge.clone() {
            let k = ellipse(f64::from(x), f64::from(y), cx, cy, r, r);
            if k > 0.0 {
                let line = unpack(canvas.get(x, y));
                canvas.put_raw(x, y, pack(mix(line, glass, k)));
            }
        }
    }
}

fn label_row(layout: &TaskbarLayout, labelled: bool, s: i32) -> Option<(i32, i32)> {
    labelled.then(|| (layout.tasks_x() - 5 * s, layout.tasks_limit() + 7 * s))
}

/// What a bar's background is drawn from: the parts' art, held so it stays theirs alone, and the
/// bar's size and cells.
struct BackKey {
    art: [Option<Art>; 3],
    scale: (i32, i32),
    size: (u32, u32),
    edge: Edge,
    row: Option<(i32, i32)>,
    well: Rect,
}

impl BackKey {
    /// The same bar and look, its label row and notification area aside. Bars of one size on two
    /// screens count as one, so where their notification areas differ each paints its background
    /// again after the other.
    fn same_bar(&self, o: &BackKey) -> bool {
        let art = self.art.iter().zip(&o.art).all(|pair| match pair {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        });
        art && (self.scale, self.size, self.edge) == (o.scale, o.size, o.edge)
    }
}

impl PartialEq for BackKey {
    fn eq(&self, o: &BackKey) -> bool {
        self.same_bar(o) && (self.row, self.well) == (o.row, o.well)
    }
}

/// Backgrounds kept per thread, one per bar size and look.
const BACKGROUNDS: usize = 4;

thread_local! {
    static KEPT: RefCell<Vec<(BackKey, Rc<Canvas>)>> = const { RefCell::new(Vec::new()) };
}

/// Drops this thread's bar backgrounds and the art they hold.
pub(crate) fn forget_backgrounds() {
    KEPT.take();
}

/// [`draw_background`] on a clear canvas the size and scale of `canvas`, painted once per
/// [`BackKey`]; one laid out for another tray or row goes when its bar's next one comes.
fn background(
    canvas: &Canvas,
    style: &Style,
    layout: &TaskbarLayout,
    labelled: bool,
    s: i32,
) -> Rc<Canvas> {
    let key = BackKey {
        art: [Part::Taskbar, Part::LabelRow, Part::TrayArea].map(|p| style.part_art(p)),
        scale: (s, canvas.scale()),
        size: (canvas.width, canvas.height),
        edge: layout.edge,
        row: label_row(layout, labelled, s),
        well: layout.notification,
    };
    KEPT.with_borrow_mut(|kept| {
        let pic = match kept.iter().position(|(k, _)| *k == key) {
            Some(i) => kept.remove(i).1,
            None => {
                let mut c = Canvas::with_scale(canvas.width, canvas.height, canvas.scale());
                draw_background(&mut c, style, layout, labelled, s);
                kept.retain(|(k, _)| !k.same_bar(&key));
                Rc::new(c)
            }
        };
        kept.insert(0, (key, pic.clone()));
        kept.truncate(BACKGROUNDS);
        pic
    })
}

/// Blits `image` at `at`, a symbolic one in `ink` (the label ink over that cell), or the theme's
/// chrome fallback at `px`, built once into `fallback`.
fn blit_icon(
    canvas: &mut Canvas,
    theme: &Theme,
    image: Option<&Canvas>,
    fallback: &mut Option<Canvas>,
    px: i32,
    at: (i32, i32),
    ink: Color,
) {
    if let Some(ic) = image {
        return draw_bar_icon(canvas, at.0, at.1, ic, ink);
    }
    if canvas.reaches(Rect::new(at.0, at.1, px, px)) {
        let ic = fallback.get_or_insert_with(|| icon::chrome_fallback(theme, px));
        canvas.blit_canvas(at.0, at.1, ic);
    }
}

fn edge_state(style: &Style, button: State) -> State {
    let has = |st| {
        style
            .part(Part::TaskStack)
            .is_some_and(|p| p.states.contains(&st))
    };
    let order: &[State] = match button {
        State::Pressed => &[State::Pressed, State::CheckedHot, State::Checked],
        State::CheckedHot => &[State::CheckedHot, State::Checked],
        State::Checked | State::Attention => &[State::Checked],
        State::Hot => &[State::Hot],
        _ => &[],
    };
    order
        .iter()
        .copied()
        .find(|&st| has(st))
        .unwrap_or(State::Normal)
}

fn task_state(style: &Style, state: &TaskbarState, i: usize) -> State {
    let hot = state.task_hot == Some(i) || state.task_float.is_some_and(|(f, _)| f == i);
    let task = &state.tasks[i];
    if state.task_pressed == Some(i) {
        State::Pressed
    } else if task.active && hot {
        State::CheckedHot
    } else if task.active {
        State::Checked
    } else if task.attention.lit() {
        attention_state(style)
    } else if hot {
        State::Hot
    } else {
        State::Normal
    }
}

/// A lit attention button's state: [`State::Attention`] where the look draws one, else checked.
fn attention_state(style: &Style) -> State {
    let has = style
        .part(Part::TaskButton)
        .is_some_and(|p| p.states.contains(&State::Attention));
    if has {
        State::Attention
    } else {
        State::Checked
    }
}

/// A round tray arrow in cell `r`: the look's button frame (19 x 19 px times `s` at 100% text)
/// centred in the cell, ‹ while the hidden icons are folded away and › while shown.
fn draw_blue_tray_arrow(
    canvas: &mut Canvas,
    r: Rect,
    art: &crate::style::trayarrow::TrayArrowArt,
    cell: PopupCell,
    s: i32,
) {
    let s = s.max(1);
    let frame = match (cell.open, cell.held, cell.hot) {
        (false, true, _) => &art.pressed,
        (false, false, true) => &art.hot,
        (false, false, false) => &art.rest,
        (true, true, _) => &art.open_pressed,
        (true, false, true) => &art.open_hot,
        (true, false, false) => &art.open_rest,
    };
    let n = frame.width as i32 / art.scale * s;
    let (x0, y0) = (r.x + (r.width - n) / 2, r.y + (r.height - n) / 2);
    if art.scale == s {
        canvas.blit_over(x0, y0, frame);
    } else {
        canvas.blit_over(x0, y0, &frame.resample_box(n as u32, n as u32));
    }
}

fn popup_state(cell: PopupCell) -> Option<State> {
    if cell.held {
        Some(State::Pressed)
    } else if cell.open {
        Some(State::Checked)
    } else if cell.hot {
        Some(State::Hot)
    } else {
        None
    }
}

fn start_state(state: &TaskbarState) -> State {
    if state.start_pressed {
        State::Pressed
    } else if state.start_hot {
        State::Hot
    } else {
        State::Normal
    }
}

#[cfg(test)]
mod tests;
