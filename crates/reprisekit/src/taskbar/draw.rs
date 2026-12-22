use super::{ClockLines, TaskbarLayout, TaskbarState};
use crate::art::glyph;
use crate::icon::TrayIcon;
use crate::raster::{Canvas, Rect};
use crate::shape;
use crate::text::{Align, TextRenderer};
use crate::theme::Color;

/// [`glyph::mark_px`] for the mark of a tray cell or arrow, `len` device px along its 16 px side.
pub fn mark_px(len: i32, s: i32) -> i32 {
    glyph::mark_px(len, 16, s)
}

/// The ^ glyph for the tray's chevron cell: a 7x4 triangle times `s`.
pub fn draw_chevron(canvas: &mut Canvas, r: Rect, ink: Color, s: i32) {
    let s = s.max(1);
    let cx = r.x + r.width / 2;
    let top = r.y + (r.height - 4 * s) / 2;
    for i in 0..4 {
        canvas.fill_rect(Rect::new(cx - i * s, top + i * s, (2 * i + 1) * s, s), ink);
    }
}

fn fill_rows(canvas: &mut Canvas, rows: &[&str], x: i32, y: i32, ink: Color, s: i32) {
    for (j, row) in rows.iter().enumerate() {
        for (i, ch) in row.chars().enumerate() {
            if ch == '#' {
                let at = Rect::new(x + i as i32 * s, y + j as i32 * s, s, s);
                canvas.fill_rect(at, ink);
            }
        }
    }
}

/// Two chevrons 8x5 times [`mark_px`]: `«` while the run is shut, `»` while `open`.
pub fn draw_tray_arrow(canvas: &mut Canvas, r: Rect, ink: Color, s: i32, open: bool) {
    const SHUT: [&str; 5] = ["..##..##", ".##..##.", "##..##..", ".##..##.", "..##..##"];
    const OPEN: [&str; 5] = ["##..##..", ".##..##.", "..##..##", ".##..##.", "##..##.."];
    let s = s.max(1);
    let q = mark_px(r.width, s);
    let x = r.x + ((r.width - 8 * q) / s + 1) / 2 * s;
    let y = r.y + ((r.height - 5 * q) / s + 1) / 2 * s;
    fill_rows(canvas, if open { &OPEN } else { &SHUT }, x, y, ink, q);
}

/// Side bar version: two chevrons stacked (5x8 times [`mark_px`]), pointing up while shut and down
/// while open, 2 px off the middle the way they point.
pub fn draw_tray_arrow_side(canvas: &mut Canvas, r: Rect, ink: Color, s: i32, open: bool) {
    const UP: [&str; 8] = [
        "..#..", ".###.", "##.##", "#...#", "..#..", ".###.", "##.##", "#...#",
    ];
    const DOWN: [&str; 8] = [
        "#...#", "##.##", ".###.", "..#..", "#...#", "##.##", ".###.", "..#..",
    ];
    let s = s.max(1);
    let q = mark_px(r.height, s);
    let x = r.x + (r.width - 5 * q) / s / 2 * s;
    let (rows, dy) = if open { (&DOWN, 2) } else { (&UP, -2) };
    let y = r.y + ((r.height - 8 * q) / 2 / s + dy) * s;
    fill_rows(canvas, rows, x, y, ink, q);
}

/// The » glyph's box and each of its two chevrons (solid triangles pointing right), design
/// pixels; the second chevron starts `MORE_PITCH` right of the first.
const MORE_W: i32 = 10;
const MORE_H: i32 = 7;
const MORE_CHEVRON_W: f64 = 4.0;
const MORE_PITCH: f64 = 6.0;

/// The » glyph on an overflow cell (the task row's or Quick Launch's), centred in `r` and drawn
/// at `s` device pixels per design pixel. At scale 1 coverage snaps at a half, so the chevrons
/// are whole-pixel steps (7, 5, 3 and 1 rows) beside the cell's crisp bevels.
pub fn draw_more(canvas: &mut Canvas, r: Rect, ink: Color, s: i32) {
    let s = s.max(1);
    let (k, h) = (f64::from(s), f64::from(MORE_H));
    let chevron = |x: f64| {
        [
            (x * k, 0.0),
            ((x + MORE_CHEVRON_W) * k, h / 2.0 * k),
            (x * k, h * k),
        ]
    };
    let (first, second) = (chevron(0.0), chevron(MORE_PITCH));
    let ink = shape::premul(ink, 0xFF);
    let glyph = shape::draw(MORE_W, MORE_H, s, |x, y| {
        let cover = shape::polygon(x, y, &first).max(shape::polygon(x, y, &second));
        match s {
            1 => shape::scale(ink, f64::from(u8::from(cover >= 0.5))),
            _ => shape::scale(ink, cover),
        }
    });
    let x = r.x + (r.width - MORE_W * s) / 2;
    let y = r.y + (r.height - MORE_H * s) / 2;
    canvas.blit_over(x, y, &glyph);
}

/// The clock on its lines: time over date, or time, weekday and date, each centred across `clock`
/// on its baseline, counted from the top of the [`ClockLines`] box centred in `clock`.
#[expect(clippy::too_many_arguments)]
pub fn draw_clock_lines(
    canvas: &mut Canvas,
    text: &TextRenderer,
    clock: Rect,
    lines: &[&str],
    at: ClockLines,
    ink: Color,
    size: u32,
    s: i32,
) {
    let top = clock.y + (clock.height - at.height * s) / 2;
    let [time, date] = at.baselines;
    let baselines = match at.weekday {
        Some(day) => vec![time, day, date],
        None => vec![time, date],
    };
    for (&line, baseline) in lines.iter().zip(baselines) {
        let pen = Align::Center.pen(clock, text.measure(line, false, size));
        text.draw_run(
            canvas,
            pen,
            top + baseline * s,
            clock,
            line,
            false,
            ink,
            size,
        );
    }
}

/// The font size of a one-line `clock` in `width`: `size`, or on a side bar narrower than the
/// clock the largest that fits, down to half of it.
pub fn clock_px(text: &TextRenderer, clock: &str, width: i32, size: u32) -> u32 {
    (size.div_ceil(2)..=size)
        .rev()
        .find(|&px| !text.cuts(clock, width, false, px))
        .unwrap_or(size.div_ceil(2))
}

/// Icon rect in a Quick Launch cell: 3 px in, centred vertically; the drag image is grabbed from here.
pub fn quick_icon_origin(r: Rect, icon_px: i32, s: i32) -> (i32, i32) {
    (r.x + 3 * s, r.y + (r.height - icon_px) / 2)
}

/// Tray, task or Quick Launch icon `icon` at (x, y). A symbolic one (a single grey at varying
/// coverage) is drawn in `ink`, the label ink over it, so it reads on a pale face and a dark one;
/// a colour icon as it is.
pub fn draw_bar_icon(canvas: &mut Canvas, x: i32, y: i32, icon: &Canvas, ink: Color) {
    if crate::icon::is_symbolic(icon) {
        canvas.blit_canvas(x, y, &crate::icon::inked(icon, ink));
    } else {
        canvas.blit_canvas(x, y, icon);
    }
}

/// Tray icon `tray` at (x, y) as [`draw_bar_icon`] draws its icon, then its badge as it is over
/// the icon's bottom right.
pub fn draw_tray_icon(canvas: &mut Canvas, x: i32, y: i32, tray: &TrayIcon, ink: Color) {
    draw_bar_icon(canvas, x, y, &tray.icon, ink);
    if let Some(b) = &tray.badge {
        let (w, h) = (tray.icon.width as i32, tray.icon.height as i32);
        canvas.blit_canvas(x + w - b.width as i32, y + h - b.height as i32, b);
    }
}

/// How far a dragged tray icon dims toward the bar under it.
const DRAGGED_DIM: f32 = 0.5;

/// The tray's icons in `ink`, and a [`TaskbarState::tray_drag`]'s dimmed icon and drop line: a
/// line two px wide, times `s`, as tall as the cells, in the middle of its gap.
pub(crate) fn draw_tray(
    canvas: &mut Canvas,
    layout: &TaskbarLayout,
    state: &TaskbarState,
    ink: Color,
    s: i32,
) {
    let dim = state.tray_drag.and_then(|d| d.cell);
    for (i, (r, icon)) in layout.tray.iter().zip(&state.tray_icons).enumerate() {
        let Some(ic) = icon else { continue };
        let under = (dim == Some(i)).then(|| canvas.copy_rect(*r));
        draw_tray_icon(canvas, r.x, r.y, ic, ink);
        if let Some(under) = under {
            let cs = canvas.scale();
            canvas.mix_all_at(&[(&under, DRAGGED_DIM)], *r, (r.x * cs, r.y * cs));
        }
    }
    let line = |gap| match layout.tray.as_slice() {
        // An empty row's line stands where its first icon would, past the ^ cell or the arrow
        // leading the row; a side bar's arrow heads the grid in a row of its own.
        [] => (layout.chevron)
            .filter(|_| !(layout.tray_arrow && layout.edge.is_side()))
            .and_then(|c| tray_drop_line(&[c], 1, s)),
        cells => tray_drop_line(cells, gap, s),
    };
    if let Some(line) = state.tray_drag.and_then(|d| d.gap).and_then(line) {
        canvas.fill_rect(line, ink);
    }
}

/// Where the drop line for `gap` among `cells` goes: centred between the cells either side in a
/// row, else as far past the cell before (or ahead of the cell after) as the row's cells sit apart.
pub(crate) fn tray_drop_line(cells: &[Rect], gap: usize, s: i32) -> Option<Rect> {
    let (prev, next) = (
        gap.checked_sub(1).and_then(|i| cells.get(i)),
        cells.get(gap),
    );
    let spacing = (cells.windows(2))
        .find(|w| w[0].y == w[1].y)
        .map_or(2 * s, |w| w[1].x - w[0].right());
    let (centre, row) = match (prev, next) {
        (Some(p), Some(n)) if p.y == n.y => ((p.right() + n.x) / 2, *p),
        (Some(p), _) => (p.right() + spacing / 2, *p),
        (None, Some(n)) => (n.x - (spacing + 1) / 2, *n),
        (None, None) => return None,
    };
    Some(Rect::new(centre - s, row.y, 2 * s, row.height))
}

/// Mixes each of `state`'s ghosts over the bar at its level. A painter calls it before the task
/// buttons, so the buttons sliding into a ghost's place draw over it.
pub(crate) fn draw_ghosts(canvas: &mut Canvas, state: &TaskbarState) {
    let s = canvas.scale();
    for g in &state.task_ghosts {
        canvas.mix_all_at(&[(&g.picture, g.level)], g.at, (g.at.x * s, g.at.y * s));
    }
}

/// Px times the scale that a fading button's box reaches past it along the bar: a part's outset
/// lays art past its box, as `look`'s damage allows for.
const FADE_PAD: i32 = 4;

/// Draws a task button at its [`TaskbarState::task_fade`] opacity: [`ButtonFade::next`] keeps what
/// lies under the button's box before it draws, and the box mixes back toward that, by what the
/// opacity leaves, when the next button starts or at [`ButtonFade::end`]. A painter's loop may
/// then leave a button at any point.
#[derive(Default)]
pub(crate) struct ButtonFade(Option<(Canvas, Rect, f32)>);

impl ButtonFade {
    /// Button `i`, drawn at `at`, starts; `s` is the theme's scale.
    pub(crate) fn next(
        &mut self,
        canvas: &mut Canvas,
        state: &TaskbarState,
        layout: &TaskbarLayout,
        (i, at): (usize, Rect),
        s: i32,
    ) {
        self.end(canvas);
        let Some(level) = state.task_fade.get(i).copied().filter(|&l| l < 1.0) else {
            return;
        };
        let pad = FADE_PAD * s;
        let a = layout.to_along(at);
        let r = layout.to_xy(Rect::new(
            a.x - pad,
            0,
            a.width + 2 * pad,
            layout.thickness(),
        ));
        self.0 = Some((canvas.copy_rect(r), r, level));
    }

    pub(crate) fn end(&mut self, canvas: &mut Canvas) {
        if let Some((under, r, level)) = self.0.take() {
            let s = canvas.scale();
            canvas.mix_all_at(&[(&under, 1.0 - level)], r, (r.x * s, r.y * s));
        }
    }
}
