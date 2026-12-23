//! The window overview as a model: every window of the current desktop
//! in a grid over the dimmed screen, one cell each, a picture of the
//! window above its icon and title. Each output shows a grid of the
//! windows on it ([`assign`]); the windows are numbered grid by grid. The
//! arrows move the selection and cross to the next output at a grid's
//! edge, Enter or a click activates a window, Escape closes.
//!
//! With more than one desktop, a row of them runs across each output's top
//! ([`desktops_row`]), the grid under it: each desktop a cell like a
//! window's, its windows drawn as outlines in its picture ([`draw_map`]) or
//! left to the host's live pictures, and the current one selected. A host
//! stacking outlines with its live pictures draws each with [`draw_outline`].
//! A click on one shows that desktop with the overview still open; a
//! window's cell dragged onto one moves the window there
//! ([`Overview::press`], [`Overview::motion`], [`Overview::release`]).
//! Up from a grid's top row takes the keys into its row, a focus ring on the
//! desktop they are on: Left and Right move along it, Enter shows that
//! desktop as a click does, and Down or Tab goes back to the windows.
//!
//! The grid is the same in every look: [`OverviewLayout::compute`] picks
//! the column count that gives the largest pictures for the area's shape,
//! centres each row and the rows as a block. [`hit`] finds the cell under
//! the pointer and [`access`] lists the windows. The looks draw the cells
//! (`controls::overview` for Classic, `blue::overview`, `glass::overview`,
//! dispatched by `interfaces::draw_overview`); the host lays the live
//! pictures over them.
//!
//! Snap assist offers the other windows in a snapped zone's free part as
//! cards: [`OverviewLayout::compute_assist`] lays them out in the zone's
//! [`assist_panel`], each a header over its picture, and
//! `interfaces::draw_snap_assist` draws them.

use crate::access::{self, Tree, accesskit};
use crate::raster::{Canvas, Rect};
use accesskit::{Node, NodeId, Role};

/// Space kept clear round the grid, inside the area.
pub const MARGIN: i32 = 48;
/// Space between two cells, across and down.
pub const GAP: i32 = 24;
/// The picture's inset from its cell's top, left and right edges.
pub const PAD: i32 = 8;
/// The title row under the picture: the 16 px icon and the title.
pub const TITLE_H: i32 = 24;
/// Below the title row, to the cell's bottom.
pub const BOTTOM: i32 = 4;
/// The small icon in the title row and the gap after it.
pub const ICON_PX: i32 = 16;
pub const ICON_GAP: i32 = 4;
/// The icon centred in the box of a window with no picture.
pub const STAND_IN_PX: i32 = 48;
/// The dim over the screen behind the overview (premultiplied RGBA); Glass draws its own
/// ([`crate::interfaces::overview_dim`]).
pub const DIM: [f32; 4] = [0.0, 0.0, 0.0, 0.6];
/// The desktops row's top, below the area's.
pub const DESK_TOP: i32 = 16;
/// A desktop's picture height at the default text size.
pub const DESK_H: i32 = 54;
/// The space between two desktops in the row.
pub const DESK_GAP: i32 = 12;
/// The focus ring's inset from the cell of the desktop the keys are on: inside the selected
/// cell's frame, outside its picture.
pub const DESK_RING: i32 = 4;
/// The least width and height of a window in a desktop's picture.
const MAP_LEAST: i32 = 4;
/// The title strip of a window in a desktop's picture.
const MAP_TITLE: i32 = 2;
/// The least width and height of a window in a desktop's picture that carries its
/// [`ICON_PX`] icon.
pub const MAP_ICON_LEAST: i32 = 24;
/// The widest a picture box gets, in fifths of the grid's width: one
/// window shows at two fifths, not across the screen.
const MAX_FIFTHS: i32 = 2;
/// Snap assist: the panel's inset from its zone, a card's header, the
/// largest space between cards and round them inside the panel, the frame
/// round a card's picture, and its close button.
pub const ASSIST_INSET: i32 = 13;
pub const ASSIST_HEADER: i32 = 39;
pub const ASSIST_GAP: i32 = 26;
/// The smallest space between and round the cards, and the share of the
/// zone's shorter side it takes between that and [`ASSIST_GAP`].
pub const ASSIST_GAP_MIN: i32 = 8;
pub const ASSIST_GAP_DIVISOR: i32 = 24;
pub const ASSIST_FRAME: i32 = 8;
pub const ASSIST_CLOSE: i32 = 28;

/// The cells of the overview, relative to `area`'s top-left: each cell
/// (the selection box), the box its picture fits in and its title row,
/// in reading order, and the index of each row's first cell. `scale` is
/// device pixels per logical pixel: 1 from `compute`, `n` from
/// `scaled(n)`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OverviewLayout {
    pub area: Rect,
    pub cells: Vec<Rect>,
    pub pictures: Vec<Rect>,
    pub titles: Vec<Rect>,
    pub rows: Vec<usize>,
    pub scale: i32,
}

impl OverviewLayout {
    /// Lay `count` windows out over `area`: every picture box the area's
    /// shape, as large as the column count that suits them best allows
    /// (capped at two fifths of the grid's width), `GAP` between cells, the
    /// rows centred and the block of rows centred in the area less
    /// `MARGIN`. The title row is `grow` px taller than [`TITLE_H`] ([`Theme::line_growth`]).
    ///
    /// [`Theme::line_growth`]: crate::theme::Theme::line_growth
    pub fn compute(count: usize, area: Rect, grow: i32) -> OverviewLayout {
        Self::compute_under(count, area, grow, &OverviewLayout::default())
    }

    /// [`OverviewLayout::compute`] in the part of `area` under the desktops
    /// `row` ([`desktops_row`]), `GAP` below it.
    pub fn compute_under(
        count: usize,
        area: Rect,
        grow: i32,
        row: &OverviewLayout,
    ) -> OverviewLayout {
        let top = (row.cells.iter().map(|c| c.bottom() + GAP - MARGIN).max()).unwrap_or(0);
        Self::lay_out(
            count,
            area,
            (area.width, area.height),
            MAX_FIFTHS,
            TITLE_H + grow,
            top.max(0),
        )
    }

    /// Lay `count` windows out over `area`, a part of a screen `screen`
    /// big (snap assist's zone): every picture box the screen's shape, as
    /// large as the area allows, with no cap on its width.
    pub fn compute_in(count: usize, area: Rect, screen: (i32, i32)) -> OverviewLayout {
        Self::lay_out(count, area, screen, 5, TITLE_H, 0)
    }

    /// The grid over `area` less `top` px at its top, with picture boxes
    /// of `shape`, each at most `fifths` fifths of the grid's width.
    fn lay_out(
        count: usize,
        area: Rect,
        shape: (i32, i32),
        fifths: i32,
        title_h: i32,
        top: i32,
    ) -> OverviewLayout {
        let inner = Rect::new(
            MARGIN,
            MARGIN + top,
            (area.width - 2 * MARGIN).max(1),
            (area.height - 2 * MARGIN - top).max(1),
        );
        let (aw, ah) = (i64::from(shape.0.max(1)), i64::from(shape.1.max(1)));
        let chrome = (2 * PAD, PAD + title_h + BOTTOM);
        let (cols, bw, bh) = best_box(
            count,
            inner,
            GAP,
            chrome,
            (aw, ah),
            inner.width * fifths / 5,
        );
        let (cw, ch) = (bw + 2 * PAD, PAD + bh + title_h + BOTTOM);
        let nrows = count.div_ceil(cols);
        let block_h = nrows as i32 * ch + (nrows as i32 - 1).max(0) * GAP;
        let top = inner.y + (inner.height - block_h) / 2;
        let mut cells = Vec::with_capacity(count);
        let mut rows = Vec::with_capacity(nrows);
        for r in 0..nrows {
            let first = r * cols;
            rows.push(first);
            let k = (count - first).min(cols) as i32;
            let row_w = k * cw + (k - 1) * GAP;
            let left = inner.x + (inner.width - row_w) / 2;
            let y = top + r as i32 * (ch + GAP);
            for c in 0..k {
                cells.push(Rect::new(left + c * (cw + GAP), y, cw, ch));
            }
        }
        let pictures = cells
            .iter()
            .map(|c| Rect::new(c.x + PAD, c.y + PAD, bw, bh))
            .collect();
        let titles = cells
            .iter()
            .map(|c| Rect::new(c.x + PAD, c.y + PAD + bh, bw, title_h))
            .collect();
        OverviewLayout {
            area,
            cells,
            pictures,
            titles,
            rows,
            scale: 1,
        }
    }

    /// Snap assist's cards for `count` windows in zone `area` of a screen
    /// `screen` big: a centred grid in the panel, [`assist_gap`] apart and
    /// round, each card its [`ASSIST_HEADER`] row (icon and title) over a
    /// picture box of the screen's shape inside an [`ASSIST_FRAME`].
    /// `titles` are the headers.
    pub fn compute_assist(count: usize, area: Rect, screen: (i32, i32)) -> OverviewLayout {
        let panel = assist_panel((area.width, area.height), 1);
        let gap = assist_gap((area.width, area.height));
        let inner = Rect::new(
            panel.x + gap,
            panel.y + gap,
            (panel.width - 2 * gap).max(1),
            (panel.height - 2 * gap).max(1),
        );
        let shape = (i64::from(screen.0.max(1)), i64::from(screen.1.max(1)));
        let chrome = (2 * ASSIST_FRAME, ASSIST_HEADER + ASSIST_FRAME);
        let (cols, bw, bh) = best_box(count, inner, gap, chrome, shape, inner.width);
        let (cw, ch) = (bw + chrome.0, bh + chrome.1);
        let nrows = count.div_ceil(cols.max(1));
        let block_h = nrows as i32 * ch + (nrows as i32 - 1).max(0) * gap;
        let top = inner.y + (inner.height - block_h) / 2;
        let (mut cells, mut rows) = (Vec::with_capacity(count), Vec::with_capacity(nrows));
        for r in 0..nrows {
            let first = r * cols;
            rows.push(first);
            let k = (count - first).min(cols) as i32;
            let row_w = k * cw + (k - 1) * gap;
            let left = inner.x + (inner.width - row_w) / 2;
            let y = top + r as i32 * (ch + gap);
            for c in 0..k {
                cells.push(Rect::new(left + c * (cw + gap), y, cw, ch));
            }
        }
        let pictures = (cells.iter())
            .map(|c| Rect::new(c.x + ASSIST_FRAME, c.y + ASSIST_HEADER, bw, bh))
            .collect();
        let titles = (cells.iter())
            .map(|c| Rect::new(c.x, c.y, c.width, ASSIST_HEADER))
            .collect();
        OverviewLayout {
            area,
            cells,
            pictures,
            titles,
            rows,
            scale: 1,
        }
    }

    /// How many of `count` cards [`compute_assist`](Self::compute_assist)
    /// fits in zone `area`'s panel, none of them past its edges.
    pub fn assist_fits(count: usize, area: Rect, screen: (i32, i32)) -> usize {
        let panel = assist_panel((area.width, area.height), 1);
        (1..=count)
            .rev()
            .find(|&n| {
                let l = Self::compute_assist(n, area, screen);
                l.cells.iter().all(|c| c.intersect(&panel) == *c)
            })
            .unwrap_or(0)
    }

    /// Card `i`'s close button: square, at its header's right end, 5 px
    /// in, centred down the header.
    pub fn assist_close(&self, i: usize) -> Option<Rect> {
        let s = self.scale.max(1);
        let t = *self.titles.get(i)?;
        let side = ASSIST_CLOSE * s;
        Some(Rect::new(
            t.right() - 5 * s - side,
            t.y + (t.height - side) / 2,
            side,
            side,
        ))
    }

    /// The same layout in device pixels for drawing at scale `n`.
    pub fn scaled(&self, n: i32) -> OverviewLayout {
        let n = n.max(1);
        let all = |v: &[Rect]| v.iter().map(|r| r.scaled(n)).collect();
        OverviewLayout {
            area: self.area.scaled(n),
            cells: all(&self.cells),
            pictures: all(&self.pictures),
            titles: all(&self.titles),
            rows: self.rows.clone(),
            scale: self.scale * n,
        }
    }

    /// The box a picture fits in widened by the 2 px edge
    /// `taskpreview::fit` takes off, for the host's live picture.
    pub fn well(&self, i: usize) -> Option<Rect> {
        let s = self.scale.max(1);
        self.pictures
            .get(i)
            .map(|r| Rect::new(r.x - 2 * s, r.y - 2 * s, r.width + 4 * s, r.height + 4 * s))
    }

    /// Cell `i` of a grid (not snap assist's cards) laid out alone in the box of the canvas over
    /// `area` that everything the looks draw for it stays inside: half of [`GAP`] round the cell.
    /// The layout's `area` is that box, relative to this one's.
    pub fn alone(&self, i: usize) -> Option<OverviewLayout> {
        let reach = GAP / 2 * self.scale.max(1);
        let canvas = Rect::new(0, 0, self.area.width, self.area.height);
        let area = self.cells.get(i)?.inset(-reach).intersect(&canvas);
        let at = |r: Rect| vec![Rect::new(r.x - area.x, r.y - area.y, r.width, r.height)];
        Some(OverviewLayout {
            area,
            cells: at(self.cells[i]),
            pictures: at(self.pictures[i]),
            titles: at(self.titles[i]),
            rows: vec![0],
            scale: self.scale,
        })
    }

    /// The row cell `i` is in.
    fn row_of(&self, i: usize) -> usize {
        self.rows.iter().rposition(|&f| f <= i).unwrap_or(0)
    }

    /// The cells of row `r`.
    fn row(&self, r: usize) -> std::ops::Range<usize> {
        let start = self.rows[r];
        let end = self.rows.get(r + 1).copied().unwrap_or(self.cells.len());
        start..end
    }
}

/// The desktops row across an overview `area`'s top, a centred cell per desktop, each picture
/// of the area's shape and grown with the title row; narrower when `count` overflows. Empty for one.
pub fn desktops_row(count: usize, area: Rect, grow: i32) -> OverviewLayout {
    let mut l = OverviewLayout {
        area,
        scale: 1,
        ..OverviewLayout::default()
    };
    if count < 2 || area.width <= 0 || area.height <= 0 {
        return l;
    }
    let n = count as i32;
    let title_h = TITLE_H + grow;
    let fits = (area.width - 2 * MARGIN - (n - 1) * DESK_GAP) / n - 2 * PAD;
    let tall = DESK_H * title_h / TITLE_H;
    let natural = tall * area.width / area.height;
    let (bw, bh) = if fits >= natural {
        (natural, tall)
    } else {
        let bw = fits.max(1);
        (bw, (bw * area.height / area.width).max(1))
    };
    let (cw, ch) = (bw + 2 * PAD, PAD + bh + title_h + BOTTOM);
    let left = (area.width - (n * cw + (n - 1) * DESK_GAP)) / 2;
    for i in 0..n {
        let cell = Rect::new(left + i * (cw + DESK_GAP), DESK_TOP, cw, ch);
        l.cells.push(cell);
        l.pictures
            .push(Rect::new(cell.x + PAD, cell.y + PAD, bw, bh));
        l.titles
            .push(Rect::new(cell.x + PAD, cell.y + PAD + bh, bw, title_h));
    }
    l.rows.push(0);
    l
}

/// The window or desktop under `(x, y)` over `grids` and their desktops
/// `rows` (one per grid), in the coordinates their areas are in.
pub fn spot(grids: &[OverviewLayout], rows: &[OverviewLayout], x: i32, y: i32) -> Option<Spot> {
    let desk = rows
        .iter()
        .find_map(|r| hit(r, x - r.area.x, y - r.area.y))
        .map(Spot::Desktop);
    desk.or_else(|| hit_grids(grids, x, y).map(Spot::Window))
}

/// One desktop's cell in the row: its name, and the frames of the windows
/// it shows on the row's screen, bottom to top.
#[derive(Clone, Copy)]
pub struct Desk<'a> {
    pub name: &'a str,
    pub windows: &'a [Rect],
    /// Per window: the host lays a live picture of it over its [`map_box`], so the map leaves it
    /// out. A missing entry is false.
    pub live: &'a [bool],
    /// Per window: its [`ICON_PX`] icon at the scale drawn, centred in its outline. A missing
    /// entry is none.
    pub icons: &'a [Option<&'a Canvas>],
    /// Its wallpaper shrunk to the picture box inside its 1 px frame ([`wallpaper_box`]), in
    /// place of the desktop colour.
    pub wallpaper: Option<&'a Canvas>,
}

/// The part of desktop picture `r` at scale `s` its wallpaper fills: inside the frame.
pub fn wallpaper_box(r: Rect, s: i32) -> Rect {
    r.inset(s)
}

/// Window frame `w`'s box in desktop picture `r` of `screen`, at least 4 px a side at scale `s`;
/// not clipped to `r`.
pub fn map_box(r: Rect, screen: Rect, w: Rect, s: i32) -> Rect {
    let (sw, sh) = (
        i64::from(screen.width.max(1)),
        i64::from(screen.height.max(1)),
    );
    let x = |v: i32| r.x + (i64::from(v - screen.x) * i64::from(r.width) / sw) as i32;
    let y = |v: i32| r.y + (i64::from(v - screen.y) * i64::from(r.height) / sh) as i32;
    let least = MAP_LEAST * s;
    let (x0, y0) = (x(w.x), y(w.y));
    Rect::new(
        x0,
        y0,
        (x(w.right()) - x0).max(least),
        (y(w.bottom()) - y0).max(least),
    )
}

/// Desktop `d`'s picture in box `r`: `screen` shrunk into it over its wallpaper, each window not
/// `live` an outline with a title strip, the top one's active. `s` is the scale `r` is drawn at.
pub fn draw_map(
    canvas: &mut Canvas,
    colors: &crate::theme::ColorScheme,
    r: Rect,
    screen: Rect,
    d: &Desk,
    s: i32,
) {
    canvas.fill_rect(r, colors.window_frame);
    let inside = wallpaper_box(r, s);
    canvas.fill_rect(inside, colors.background);
    if let Some(still) = d.wallpaper {
        canvas.with_clip(inside, |c| c.blit_canvas(inside.x, inside.y, still));
    }
    for (i, w) in d.windows.iter().enumerate() {
        if d.live.get(i).copied().unwrap_or(false) {
            continue;
        }
        let b = map_box(r, screen, *w, s).intersect(&r);
        if b.width <= 0 || b.height <= 0 {
            continue;
        }
        let icon = d.icons.get(i).copied().flatten();
        draw_outline(canvas, colors, b, i + 1 == d.windows.len(), icon, s);
    }
}

/// One window's outline in a desktop's picture, filling `b`: a frame round the face, a title strip
/// on top, `active` for the desktop's top window, and its `icon` centred under the strip once `b`
/// is [`MAP_ICON_LEAST`] a side. `s` is the scale `b` is drawn at.
pub fn draw_outline(
    canvas: &mut Canvas,
    colors: &crate::theme::ColorScheme,
    b: Rect,
    active: bool,
    icon: Option<&Canvas>,
    s: i32,
) {
    let title = if active {
        colors.active_title
    } else {
        colors.inactive_title
    };
    canvas.fill_rect(b, colors.window_frame);
    let inner = b.inset(s);
    canvas.fill_rect(inner, colors.button_face);
    let strip = (MAP_TITLE * s).min(inner.height);
    canvas.fill_rect(Rect::new(inner.x, inner.y, inner.width, strip), title);
    let least = MAP_ICON_LEAST * s;
    if let Some(icon) = icon.filter(|_| b.width >= least && b.height >= least) {
        let (w, h) = (icon.width as i32, icon.height as i32);
        let face = Rect::new(inner.x, inner.y + strip, inner.width, inner.height - strip);
        let (x, y) = (
            face.x + (face.width - w) / 2,
            face.y + (face.height - h) / 2,
        );
        canvas.with_clip(face, |c| c.blit_canvas(x, y, icon));
    }
}

/// The column count giving the widest picture boxes for `count` windows
/// in `inner`, cells `gap` apart, each box `chrome` (w, h) smaller than
/// its cell and of `shape`, at most `max_w` wide: (columns, box w, box h).
/// Of the column counts giving the widest boxes, the fewest.
fn best_box(
    count: usize,
    inner: Rect,
    gap: i32,
    chrome: (i32, i32),
    shape: (i64, i64),
    max_w: i32,
) -> (usize, i32, i32) {
    let (aw, ah) = shape;
    // The box width `cols` columns allow: limited by the cell's width,
    // and by its height through the shape.
    let box_w = |cols: usize| -> i32 {
        let cols = cols as i32;
        let rows = count.div_ceil(cols as usize).max(1) as i32;
        let cell_w = (inner.width - (cols - 1) * gap) / cols;
        let cell_h = (inner.height - (rows - 1) * gap) / rows;
        let by_w = cell_w - chrome.0;
        let by_h = ((i64::from(cell_h - chrome.1) * aw) / ah) as i32;
        by_w.min(by_h)
    };
    let n = count.max(1);
    let cols = (1..=n)
        .max_by_key(|&c| (box_w(c), std::cmp::Reverse(c)))
        .unwrap_or(1);
    let bw = box_w(cols).min(max_w).max(1);
    let bh = ((i64::from(bw) * ah / aw) as i32).max(1);
    (cols, bw, bh)
}

/// Snap assist's panel in a zone `size` big at scale `s`, local to the
/// zone.
pub fn assist_panel(size: (i32, i32), s: i32) -> Rect {
    let i = ASSIST_INSET * s;
    Rect::new(i, i, size.0 - 2 * i, size.1 - 2 * i)
}

/// The space between snap assist's cards and round them in a zone `size`
/// big: a share of its shorter side, so a small zone gives it to the cards.
pub fn assist_gap(size: (i32, i32)) -> i32 {
    (size.0.min(size.1) / ASSIST_GAP_DIVISOR).clamp(ASSIST_GAP_MIN, ASSIST_GAP)
}

/// The card whose close button is at (`x`, `y`), from the area's
/// top-left: only the `hot` card shows one.
pub fn assist_close_hit(
    layout: &OverviewLayout,
    hot: Option<usize>,
    x: i32,
    y: i32,
) -> Option<usize> {
    hot.filter(|&i| layout.assist_close(i).is_some_and(|r| r.contains(x, y)))
}

/// The cell under `(x, y)`, relative to the area's top-left in the
/// layout's own pixels; the gaps and the margin hit nothing.
pub fn hit(layout: &OverviewLayout, x: i32, y: i32) -> Option<usize> {
    layout.cells.iter().position(|c| c.contains(x, y))
}

/// The window under `(x, y)` over `grids`, in the coordinates their
/// areas are in, numbered grid by grid.
pub fn hit_grids(grids: &[OverviewLayout], x: i32, y: i32) -> Option<usize> {
    let mut first = 0;
    for g in grids {
        if let Some(i) = hit(g, x - g.area.x, y - g.area.y) {
            return Some(first + i);
        }
        first += g.cells.len();
    }
    None
}

/// Which of `outputs` each of `windows` goes to: the one holding most of
/// its frame, the first of equals. A window off every output goes to the
/// one nearest its centre. All go to 0 with no output.
pub fn assign(windows: &[Rect], outputs: &[Rect]) -> Vec<usize> {
    let area = |r: Rect| i64::from(r.width.max(0)) * i64::from(r.height.max(0));
    windows
        .iter()
        .map(|w| {
            let best = outputs
                .iter()
                .enumerate()
                .map(|(i, o)| (area(w.intersect(o)), i))
                .max_by_key(|&(a, i)| (a, std::cmp::Reverse(i)));
            match best {
                Some((a, i)) if a > 0 => i,
                _ => {
                    let (cx, cy) = (w.x + w.width / 2, w.y + w.height / 2);
                    let dist = |o: &Rect| {
                        let dx = (o.x - cx).max(cx - o.right() + 1).max(0);
                        let dy = (o.y - cy).max(cy - o.bottom() + 1).max(0);
                        i64::from(dx) * i64::from(dx) + i64::from(dy) * i64::from(dy)
                    };
                    (0..outputs.len())
                        .min_by_key(|&i| dist(&outputs[i]))
                        .unwrap_or(0)
                }
            }
        })
        .collect()
}

/// Global window `i` as its grid and its cell there.
fn locate(grids: &[OverviewLayout], i: usize) -> Option<(usize, usize)> {
    let mut first = 0;
    for (g, l) in grids.iter().enumerate() {
        if i < first + l.cells.len() {
            return Some((g, i - first));
        }
        first += l.cells.len();
    }
    None
}

/// The number of grid `g`'s first window.
fn first_of(grids: &[OverviewLayout], g: usize) -> usize {
    grids[..g].iter().map(|l| l.cells.len()).sum()
}

/// A key the overview acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Tab,
    BackTab,
    Enter,
    Escape,
}

/// What the pointer is on: window `i`'s cell or desktop `n`'s in the desktops row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    Window(usize),
    Desktop(usize),
}

/// What the host does after the model took an input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Redraw,
    /// Activate window `i` and close.
    Activate(usize),
    Close,
    /// Show desktop `n`, the overview staying open on its windows.
    Switch(usize),
    /// Put window `i` on desktop `n`.
    MoveTo(usize, usize),
}

/// The travel that turns a press on a window's cell into a drag.
pub const DRAG_PX: i32 = 4;

/// A press on window `cell`'s cell at `from`, until its release; `moving` once it travelled
/// [`DRAG_PX`] where a desktop can take it, `strayed` once it left the cell while moving.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drag {
    pub cell: usize,
    pub from: (i32, i32),
    pub moving: bool,
    pub strayed: bool,
}

/// The overview's state: how many windows it shows, the selected one
/// (the keys move it), the desktop the keys moved to in a desktops row, the window and the
/// desktop under the pointer, and the press on a window's cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overview {
    pub len: usize,
    pub selected: usize,
    /// (row, desktop): the keys are in grid `row`'s desktops row on that desktop, the window
    /// selection kept for their way back.
    pub desk_focus: Option<(usize, usize)>,
    pub hot: Option<usize>,
    pub hot_desk: Option<usize>,
    pub drag: Option<Drag>,
}

impl Overview {
    pub fn new(len: usize) -> Overview {
        Overview {
            len,
            selected: 0,
            desk_focus: None,
            hot: None,
            hot_desk: None,
            drag: None,
        }
    }

    /// The window list changed to `len` entries: the selection stays in range, the hovered cell
    /// goes, and a press moves to `held`, its window's new index, or goes with its window.
    pub fn set_len(&mut self, len: usize, held: Option<usize>) {
        self.len = len;
        self.selected = self.selected.min(len.saturating_sub(1));
        self.hot = None;
        let held = held.filter(|&i| i < len);
        self.drag = (self.drag.zip(held)).map(|(d, cell)| Drag { cell, ..d });
    }

    /// The desktops rows changed from `old` to `rows`, a row per output in the same order: the
    /// keys stay in their row on the nearest desktop still there, and leave the rows when theirs
    /// is empty.
    pub fn set_rows(&mut self, old: &[OverviewLayout], rows: &[OverviewLayout]) {
        debug_assert_eq!(
            old.len(),
            rows.len(),
            "a row per output the overview opened on"
        );
        self.desk_focus = self.desk_focus.and_then(|(r, d)| {
            let row = rows.get(r).filter(|l| !l.cells.is_empty())?;
            Some((r, d.min(row.cells.len() - 1)))
        });
    }

    /// The press on a window's cell, dragged or not, is let go without a release: nothing
    /// activates or moves. Redraw when a drag ended.
    pub fn cancel(&mut self) -> Event {
        match self.drag.take() {
            Some(d) if d.moving => Event::Redraw,
            _ => Event::None,
        }
    }

    /// Window `i` is being dragged.
    pub fn dragging(&self) -> Option<usize> {
        self.drag.filter(|d| d.moving).map(|d| d.cell)
    }

    /// A key, on `grids` (one per output, in their areas' coordinates) under their desktops
    /// `rows` (one per grid, or none): Left and Right step in reading order, Up and Down go to
    /// the nearest cell of the row above or below, and at the grid's edge each crosses to the
    /// nearest cell of the next grid that way; Up from a grid's top row goes to the nearest
    /// desktop of its desktops row instead. Home and End go to the grid's first and last, Tab
    /// and Shift+Tab step through every window and wrap. Enter activates the selection, Escape
    /// closes. In a desktops row the keys move along it (`row_key`).
    pub fn key(&mut self, grids: &[OverviewLayout], rows: &[OverviewLayout], key: Key) -> Event {
        if key == Key::Escape {
            return Event::Close;
        }
        let in_row = self.desk_focus.and_then(|(r, d)| {
            let n = rows.get(r)?.cells.len();
            (n > 0).then(|| (r, d.min(n - 1)))
        });
        if let Some((r, d)) = in_row {
            return self.row_key(grids, rows, r, d, key);
        }
        self.desk_focus = None;
        if self.len == 0 {
            let first = rows.iter().position(|r| !r.cells.is_empty());
            return match (key, first) {
                (Key::Enter, _) => Event::Close,
                (Key::Up | Key::Down, Some(r)) => {
                    let a = rows[r].area;
                    let d = nearest_across(&rows[r], 0, a.x + a.width / 2).unwrap_or(0);
                    self.focus_desk(r, d)
                }
                _ => Event::None,
            };
        }
        let (n, at) = (self.len, self.selected.min(self.len - 1));
        let to = match key {
            Key::Enter => return Event::Activate(at),
            Key::Tab => (at + 1) % n,
            Key::BackTab => (at + n - 1) % n,
            _ => match locate(grids, at) {
                Some((g, j)) => {
                    let base = first_of(grids, g);
                    let l = &grids[g];
                    let last = l.cells.len() - 1;
                    let row = l.row(l.row_of(j));
                    let within = match key {
                        Key::Home => Some(0),
                        Key::End => Some(last),
                        Key::Left if j != row.start => Some(j - 1),
                        Key::Right if j + 1 != row.end => Some(j + 1),
                        Key::Up | Key::Down => vertical(l, j, key == Key::Down),
                        _ => None,
                    };
                    let c = l.cells[j];
                    let mid = (l.area.x + c.x + c.width / 2, l.area.y + c.y + c.height / 2);
                    let desks = rows.get(g).filter(|r| !r.cells.is_empty());
                    match (within, desks) {
                        (Some(j), _) => base + j,
                        (None, Some(desks)) if key == Key::Up => {
                            let d = nearest_across(desks, 0, mid.0).unwrap_or(0);
                            return self.focus_desk(g, d);
                        }
                        // At the edge: the next grid that way, else on in
                        // reading order inside this one.
                        (None, _) => cross(grids, g, mid, key).unwrap_or(match key {
                            Key::Left => base + j.saturating_sub(1),
                            Key::Right => base + (j + 1).min(last),
                            _ => at,
                        }),
                    }
                }
                None => at,
            },
        };
        let to = to.min(n - 1);
        if to == self.selected && self.hot.is_none() {
            return Event::None;
        }
        self.selected = to;
        // The keys own the highlight until the pointer next moves.
        self.hot = None;
        Event::Redraw
    }

    /// A key on desktop `d` of grid `r`'s desktops row: Left and Right step along it and stop at
    /// its ends, Home and End go to its first and last. Down goes back to the nearest window of
    /// the grid's top row (the selected window when the grid has none), Up to the bottom row of
    /// an output above, Tab and Shift+Tab to the selected window. Enter shows the desktop, as a
    /// click on it does, the keys staying on it.
    fn row_key(
        &mut self,
        grids: &[OverviewLayout],
        rows: &[OverviewLayout],
        r: usize,
        d: usize,
        key: Key,
    ) -> Event {
        let row = &rows[r];
        let last = row.cells.len() - 1;
        let c = row.cells[d];
        let mid = (
            row.area.x + c.x + c.width / 2,
            row.area.y + c.y + c.height / 2,
        );
        let to = match key {
            Key::Enter => return Event::Switch(d),
            Key::Left => d.saturating_sub(1),
            Key::Right => (d + 1).min(last),
            Key::Home => 0,
            Key::End => last,
            _ => {
                let window = match key {
                    Key::Down => grids
                        .get(r)
                        .filter(|l| !l.cells.is_empty())
                        .and_then(|l| nearest_across(l, 0, mid.0))
                        .map(|k| first_of(grids, r) + k)
                        .or(Some(self.selected)),
                    Key::Up if r < grids.len() => cross(grids, r, mid, key),
                    Key::Tab | Key::BackTab => Some(self.selected),
                    _ => None,
                };
                let Some(i) = window.filter(|&i| i < self.len) else {
                    return Event::None;
                };
                self.desk_focus = None;
                self.selected = i;
                self.hot = None;
                return Event::Redraw;
            }
        };
        self.focus_desk(r, to)
    }

    /// The keys move to desktop `d` of grid `r`'s desktops row.
    fn focus_desk(&mut self, r: usize, d: usize) -> Event {
        if self.desk_focus == Some((r, d)) && self.hot.is_none() {
            return Event::None;
        }
        self.desk_focus = Some((r, d));
        self.hot = None;
        Event::Redraw
    }

    /// A reader's focus on desktop `d` of grid `r`'s desktops row: the keys move there, and no
    /// desktop shows.
    pub fn select_desk(&mut self, r: usize, d: usize) -> Event {
        self.focus_desk(r, d)
    }

    /// The pointer is on `spot`, or off every cell. A dragged window's
    /// cell lights no other window.
    pub fn hover(&mut self, spot: Option<Spot>) -> Event {
        let (hot, desk) = match spot {
            Some(Spot::Window(i)) if i < self.len && self.dragging().is_none() => (Some(i), None),
            Some(Spot::Desktop(n)) => (None, Some(n)),
            _ => (None, None),
        };
        if (self.hot, self.hot_desk) == (hot, desk) {
            return Event::None;
        }
        (self.hot, self.hot_desk) = (hot, desk);
        Event::Redraw
    }

    /// A reader's focus on `cell`: it takes the selection as the keys
    /// would, and nothing activates.
    pub fn select(&mut self, cell: usize) -> Event {
        let unmoved = cell == self.selected && self.hot.is_none() && self.desk_focus.is_none();
        if cell >= self.len || unmoved {
            return Event::None;
        }
        self.selected = cell;
        self.desk_focus = None;
        self.hot = None;
        Event::Redraw
    }

    /// A left press at `at` on `spot`: a window's cell selects and holds it for
    /// [`Overview::release`], a desktop shows, and off every cell the overview closes.
    pub fn press(&mut self, spot: Option<Spot>, at: (i32, i32)) -> Event {
        self.drag = None;
        self.desk_focus = None;
        match spot {
            Some(Spot::Window(i)) if i < self.len => {
                self.selected = i;
                self.drag = Some(Drag {
                    cell: i,
                    from: at,
                    moving: false,
                    strayed: false,
                });
                Event::Redraw
            }
            Some(Spot::Desktop(n)) => Event::Switch(n),
            _ => Event::Close,
        }
    }

    /// The pointer moved to `at` on `spot`: a held window starts its drag once it travelled
    /// [`DRAG_PX`], only when `drops` (a desktop can take it).
    pub fn motion(&mut self, at: (i32, i32), spot: Option<Spot>, drops: bool) -> Event {
        let Some(d) = self.drag.as_mut() else {
            return Event::None;
        };
        let far = (at.0 - d.from.0).abs() >= DRAG_PX || (at.1 - d.from.1).abs() >= DRAG_PX;
        let starts = !d.moving && drops && far;
        d.moving |= starts;
        d.strayed |= d.moving && spot != Some(Spot::Window(d.cell));
        if !starts {
            return Event::None;
        }
        self.hot = None;
        Event::Redraw
    }

    /// The left button came up on `spot`: a held window activates over its cell unless a drag
    /// took it off, a dragged one dropped on a desktop moves there, and anywhere else goes back.
    pub fn release(&mut self, spot: Option<Spot>) -> Event {
        let Some(d) = self.drag.take() else {
            return Event::None;
        };
        match spot {
            Some(Spot::Window(i)) if i == d.cell && !d.strayed => Event::Activate(i),
            Some(Spot::Desktop(n)) if d.moving => Event::MoveTo(d.cell, n),
            _ if d.moving => Event::Redraw,
            _ => Event::None,
        }
    }
}

/// The cell of the row above (`down` false) or below `at` whose centre
/// lies nearest across; None from the first or last row.
fn vertical(layout: &OverviewLayout, at: usize, down: bool) -> Option<usize> {
    let r = layout.row_of(at);
    let r = if down {
        Some(r + 1).filter(|&r| r < layout.rows.len())?
    } else {
        r.checked_sub(1)?
    };
    let mid = |i: usize| layout.cells[i].x + layout.cells[i].width / 2;
    let x = mid(at);
    layout.row(r).min_by_key(|&i| (mid(i) - x).abs())
}

/// The cell of `l`'s row `r` whose centre lies nearest `x` across, in the coordinates `l.area`
/// is in.
fn nearest_across(l: &OverviewLayout, r: usize, x: i32) -> Option<usize> {
    let mid = |k: usize| l.area.x + l.cells[k].x + l.cells[k].width / 2;
    l.row(r).min_by_key(|&k| (mid(k) - x).abs())
}

/// The window `key` reaches from `(cx, cy)` in grid `g` (a cell's centre, or a desktop's in its
/// row) across that grid's edge, in the nearest grid with windows lying wholly that way: Left
/// and Right enter the row nearest down at its near end, Up and Down the bottom or top row at
/// the cell nearest across.
fn cross(grids: &[OverviewLayout], g: usize, (cx, cy): (i32, i32), key: Key) -> Option<usize> {
    let from = grids[g].area;
    let gap = |o: Rect| match key {
        Key::Left => from.x - o.right(),
        Key::Right => o.x - from.right(),
        Key::Up => from.y - o.bottom(),
        _ => o.y - from.bottom(),
    };
    let sideways = matches!(key, Key::Left | Key::Right);
    let target = (0..grids.len())
        .filter(|&o| o != g && !grids[o].cells.is_empty() && gap(grids[o].area) >= 0)
        .min_by_key(|&o| {
            let a = grids[o].area;
            let off = if sideways {
                (a.y + a.height / 2 - cy).abs()
            } else {
                (a.x + a.width / 2 - cx).abs()
            };
            (gap(a), off)
        })?;
    let l = &grids[target];
    let a = l.area;
    let mid_y = |k: usize| a.y + l.cells[k].y + l.cells[k].height / 2;
    let k = match key {
        Key::Left | Key::Right => {
            let r = (0..l.rows.len()).min_by_key(|&r| (mid_y(l.rows[r]) - cy).abs())?;
            let row = l.row(r);
            if key == Key::Left {
                row.end - 1
            } else {
                row.start
            }
        }
        _ => {
            let r = if key == Key::Up { l.rows.len() - 1 } else { 0 };
            nearest_across(l, r, cx)?
        }
    };
    Some(first_of(grids, target) + k)
}

/// One window's cell, for the painters: its title, its 16 px icon (at
/// the layout's scale), and either the picture's rect (fitted inside the
/// cell's picture box by the host, which draws the picture) or the icon
/// centred in the box in its place.
#[derive(Clone, Copy)]
pub struct Cell<'a> {
    pub title: &'a str,
    pub icon: Option<&'a Canvas>,
    pub picture: Option<Rect>,
    pub stand_in: Option<&'a Canvas>,
}

/// How far from the icon's x a title starts, at scale `s`.
pub(crate) fn title_lead(has_icon: bool, s: i32) -> i32 {
    match has_icon {
        true => (ICON_PX + ICON_GAP) * s,
        false => 0,
    }
}

/// Where a title row's icon and text go: the icon's x, the text's pen x
/// and the text as it fits. The icon, `ICON_GAP` and the text are
/// centred as one in `row` (device pixels at scale `s`); `width` measures
/// the cut, `fit` shortens a string to a width.
pub fn title_run<'t>(
    row: Rect,
    title: &'t str,
    s: i32,
    has_icon: bool,
    width: impl Fn(&crate::text::Cut) -> i32,
    fit: impl Fn(&'t str, i32) -> crate::text::Cut<'t>,
) -> (i32, i32, crate::text::Cut<'t>) {
    let lead = title_lead(has_icon, s);
    let text = fit(title, row.width - lead);
    let w = lead + width(&text);
    let x = row.x + (row.width - w) / 2;
    (x, x + lead, text)
}

/// The overview's `access` part over `grids`, relative to `origin` (the
/// box the tree covers, in the grids' coordinates): a list of every
/// window by its title, the `selected` one selected, and under snap
/// assist (`close`) each card's close button, named "Close" and the
/// title. The pointer sees a card's button only while on that card; a
/// reader finds every one. Returns the selected entry's node, which has
/// the focus while the overview is up.
pub fn access<S: AsRef<str>>(
    titles: &[S],
    selected: usize,
    close: bool,
    grids: &[OverviewLayout],
    origin: Rect,
    tree: &mut Tree,
    parent: NodeId,
) -> NodeId {
    let all = Rect::new(0, 0, origin.width, origin.height);
    let list = tree.push(parent, "windows", access::node(Role::ListBox, all));
    let mut focus = list;
    for (i, title) in titles.iter().enumerate() {
        let mut o = Node::new(Role::ListBoxOption);
        o.set_label(title.as_ref());
        let place = locate(grids, i).map(|(g, j)| {
            let a = grids[g].area;
            let at = move |c: Rect| {
                Rect::new(
                    c.x + a.x - origin.x,
                    c.y + a.y - origin.y,
                    c.width,
                    c.height,
                )
            };
            (at, g, j)
        });
        if let Some((at, g, j)) = place {
            o.set_bounds(access::bounds(at(grids[g].cells[j])));
        }
        o.set_selected(i == selected);
        let id = tree.push(list, i, o);
        let button = place
            .filter(|_| close)
            .and_then(|(at, g, j)| Some(at(grids[g].assist_close(j)?)));
        if let Some(r) = button {
            let name = tr!("overview-close", title = title.as_ref());
            tree.push(id, "close", access::button(r, &name, true, false));
        }
        if i == selected {
            focus = id;
        }
    }
    focus
}

/// The desktops `row`'s `access` part, relative to `origin` as in [`access`]: a toolbar of a
/// toggle button per desktop in `names`, the `current` one on. Returns the node of the `focused`
/// desktop, the one the keys are on, which takes the focus from the windows.
pub fn access_desktops<S: AsRef<str>>(
    names: &[S],
    current: usize,
    focused: Option<usize>,
    row: &OverviewLayout,
    origin: Rect,
    tree: &mut Tree,
    parent: NodeId,
) -> Option<NodeId> {
    if row.cells.is_empty() {
        return None;
    }
    let at = |c: Rect| {
        Rect::new(
            c.x + row.area.x - origin.x,
            c.y + row.area.y - origin.y,
            c.width,
            c.height,
        )
    };
    let all = row.cells.iter().fold(row.cells[0], |a, c| a.union(c));
    let name = tr!("overview-desktops");
    let bar = tree.push(
        parent,
        "desktops",
        access::titled(Role::Toolbar, at(all), &name),
    );
    let mut focus = None;
    for (i, (c, name)) in row.cells.iter().zip(names).enumerate() {
        let mut n = access::titled(Role::Button, at(*c), name.as_ref());
        access::focusable(&mut n, true);
        n.set_toggled((i == current).into());
        let id = tree.push(bar, i, n);
        if focused == Some(i) {
            focus = Some(id);
        }
    }
    focus
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::TextRenderer;
    use crate::theme::{Color, FontConfig};

    const SCREEN: Rect = Rect::new(0, 0, 1920, 1050);

    #[test]
    fn assist_cards_sit_in_a_panel_inset_13_px_26_apart() {
        let zone = Rect::new(960, 0, 960, 1032);
        let l = OverviewLayout::compute_assist(3, zone, (1920, 1032));
        assert_eq!(
            assist_panel((zone.width, zone.height), 1),
            Rect::new(13, 13, 934, 1006)
        );
        assert_eq!(l.cells.len(), 3);
        let (a, b) = (l.cells[0], l.cells[1]);
        let apart = if a.y == b.y {
            b.x - a.right()
        } else {
            b.y - a.bottom()
        };
        assert_eq!(apart, ASSIST_GAP);
        assert_eq!(
            l.titles[0],
            Rect::new(a.x, a.y, a.width, ASSIST_HEADER),
            "the header on top"
        );
        assert_eq!(l.pictures[0].y, a.y + ASSIST_HEADER);
        assert_eq!(l.pictures[0].x, a.x + ASSIST_FRAME);
        let p = l.pictures[0];
        assert_eq!(p.width * 1032 / 1920, p.height, "the screen's shape");
        for c in &l.cells {
            assert!(Rect::new(13 + 26, 13 + 26, 934 - 52, 1006 - 52).contains(c.x, c.y));
        }
    }

    #[test]
    fn assist_offers_only_the_cards_its_panel_holds() {
        let quarter = Rect::new(0, 0, 683, 369);
        let screen = (1366, 738);
        let panel = assist_panel((quarter.width, quarter.height), 1);
        let inside = |l: &OverviewLayout| l.cells.iter().all(|c| c.intersect(&panel) == *c);
        assert!(!inside(&OverviewLayout::compute_assist(
            200, quarter, screen
        )));
        let n = OverviewLayout::assist_fits(200, quarter, screen);
        assert_eq!(n, 105);
        assert!(inside(&OverviewLayout::compute_assist(n, quarter, screen)));
        assert_eq!(OverviewLayout::assist_fits(6, quarter, screen), 6);
        assert_eq!(
            OverviewLayout::assist_fits(3, Rect::new(0, 0, 60, 60), screen),
            0
        );
    }

    #[test]
    fn assist_gap_follows_the_zones_shorter_side_within_its_bounds() {
        assert_eq!(assist_gap((960, 1032)), ASSIST_GAP, "half of 1920x1032");
        assert_eq!(assist_gap((640, 692)), ASSIST_GAP, "half of 1280x692");
        assert_eq!(assist_gap((640, 346)), 14, "quarter of 1280x692");
        assert_eq!(assist_gap((150, 90)), ASSIST_GAP_MIN);
    }

    #[test]
    fn a_quarter_zone_gives_its_spare_gap_to_the_cards() {
        let (screen, quarter) = ((1280, 692), Rect::new(0, 0, 640, 346));
        let l = OverviewLayout::compute_assist(2, quarter, screen);
        assert_eq!(l.cells[1].x - l.cells[0].right(), 14);
        assert_eq!(
            (l.pictures[0].width, l.pictures[0].height),
            (270, 145),
            "wider than the 252x136 a {ASSIST_GAP} px gap leaves"
        );
    }

    #[test]
    fn only_the_hot_card_has_a_close_button() {
        let l = OverviewLayout::compute_assist(2, Rect::new(0, 0, 960, 1032), (1920, 1032));
        let c = l.assist_close(1).unwrap();
        let t = l.titles[1];
        assert_eq!((c.width, c.height), (ASSIST_CLOSE, ASSIST_CLOSE));
        assert_eq!(c.right(), t.right() - 5);
        assert_eq!(assist_close_hit(&l, Some(1), c.x + 3, c.y + 3), Some(1));
        assert_eq!(assist_close_hit(&l, Some(0), c.x + 3, c.y + 3), None);
    }

    #[test]
    fn access_names_every_cards_close_button_for_its_window() {
        let zone = Rect::new(960, 0, 960, 1032);
        let l = OverviewLayout::compute_assist(2, zone, (1920, 1032));
        let mut t = Tree::window("", (zone.width, zone.height));
        access(
            &["Notes", "Mail"],
            0,
            true,
            std::slice::from_ref(&l),
            zone,
            &mut t,
            access::ROOT,
        );
        for (i, name) in [(0, "Close Notes"), (1, "Close Mail")] {
            let id = t.find(Role::Button, name).expect(name);
            assert_eq!(
                t.get(id).unwrap().bounds(),
                Some(access::bounds(l.assist_close(i).unwrap())),
                "{name} at its place on its card, hovered or not"
            );
            let n = t.get(id).unwrap();
            assert!(
                n.supports_action(accesskit::Action::Click),
                "a reader can press it"
            );
        }
        let mut t = Tree::window("", (1920, 1032));
        let all = Rect::new(0, 0, 1920, 1032);
        access(&["Notes"], 0, false, &[l], all, &mut t, access::ROOT);
        assert_eq!(
            t.find(Role::Button, "Close Notes"),
            None,
            "the overview has none"
        );
    }

    /// Snap assist in the right third: the pictures keep the screen's
    /// shape, not the tall zone's, and fill the zone's width.
    #[test]
    fn a_zone_lays_its_pictures_out_in_the_screens_shape() {
        let zone = Rect::new(1280, 0, 640, 1050);
        let l = OverviewLayout::compute_in(2, zone, (1920, 1050));
        assert_eq!(l.rows, vec![0, 1], "one above the other");
        let p = l.pictures[0];
        // 640 - 2 * 48 - 2 * 8 = 528 wide, 528 x 1050 / 1920 = 288 tall.
        assert_eq!((p.width, p.height), (528, 288));
        let tall = OverviewLayout::compute(2, zone, 0);
        assert!(
            tall.pictures[0].height > tall.pictures[0].width,
            "the zone's shape"
        );
    }

    #[test]
    fn a_grown_title_row_is_taller_by_the_growth_and_still_ends_its_cell() {
        let grown = OverviewLayout::compute(3, SCREEN, 13);
        assert_eq!(grown.titles[0].height, TITLE_H + 13);
        assert_eq!(grown.titles[0].bottom() + BOTTOM, grown.cells[0].bottom());
    }

    #[test]
    fn a_cell_drawn_alone_is_its_box_of_the_whole_grid_in_every_look() {
        let text = TextRenderer::load(&FontConfig::default());
        let mut small = Canvas::new(ICON_PX as u32, ICON_PX as u32);
        small.fill_rect(small.bounds(), Color::rgb(255, 0, 0));
        let titles = [
            "Terminal",
            "A title far too long for the row under its picture, so it ends in dots",
            "",
            "Files",
            "Notes",
        ];
        for (name, theme) in crate::interfaces::every_look() {
            for scale in [1, 2] {
                let theme = theme.scaled(scale);
                // A narrow area, so the long title is cut and cells sit a gap apart.
                let l = OverviewLayout::compute(5, Rect::new(30, 40, 640, 480), 0).scaled(scale);
                let cell = |i: usize, l: &OverviewLayout, at: usize| Cell {
                    title: titles[i],
                    icon: (i != 3).then_some(&small),
                    picture: i.is_multiple_of(2).then(|| l.pictures[at]),
                    stand_in: None,
                };
                let cells: Vec<Cell> = (0..5).map(|i| cell(i, &l, i)).collect();
                let draw = |l: &OverviewLayout, cells: &[Cell], selected, hot| {
                    let mut c = Canvas::new(l.area.width as u32, l.area.height as u32);
                    crate::interfaces::draw_overview(
                        &mut c, &theme, &text, l, cells, selected, hot,
                    );
                    c
                };
                for lit in 0..5 {
                    let whole = draw(&l, &cells, lit, Some((lit + 1) % 5));
                    let mut patched = draw(&l, &cells, (lit + 2) % 5, Some((lit + 3) % 5));
                    for i in 0..5 {
                        let one = l.alone(i).expect("a cell");
                        let selected = if i == lit { 0 } else { usize::MAX };
                        let hot = (i == (lit + 1) % 5).then_some(0);
                        let c = draw(&one, &[cell(i, &one, 0)], selected, hot);
                        for y in 0..one.area.height {
                            for x in 0..one.area.width {
                                patched.put_raw(one.area.x + x, one.area.y + y, c.get(x, y));
                            }
                        }
                    }
                    assert!(patched == whole, "{name}@{scale}, cell {lit} selected");
                }
            }
        }
    }

    #[test]
    fn one_window_is_two_fifths_of_the_grid_and_centred() {
        let l = OverviewLayout::compute(1, SCREEN, 0);
        // The grid is 1824 wide; two fifths is 729, the box 729x398.
        assert_eq!(l.pictures[0], Rect::new(595, 316, 729, 398));
        assert_eq!(l.cells[0], Rect::new(587, 308, 745, 434));
        assert_eq!(l.titles[0], Rect::new(595, 714, 729, 24));
        assert_eq!(l.rows, [0]);
    }

    #[test]
    fn five_windows_take_three_columns_and_centre_the_short_row() {
        let l = OverviewLayout::compute(5, SCREEN, 0);
        assert_eq!(l.rows, [0, 3]);
        let (a, d) = (l.cells[0], l.cells[3]);
        assert_eq!(a.width, d.width);
        assert_eq!(l.cells[1].x - a.right(), GAP, "cells sit a gap apart");
        assert_eq!(d.y - a.bottom(), GAP, "rows sit a gap apart");
        let mid = |r: Rect| r.x + r.width / 2;
        assert!((mid(l.cells[1]) - 960).abs() <= 1);
        assert!(((l.cells[3].x + l.cells[4].right()) / 2 - 960).abs() <= 1);
        let (top, bottom) = (a.y, l.cells[4].bottom());
        assert!(((top + bottom) / 2 - 525).abs() <= 1, "{top}..{bottom}");
        let p = l.pictures[0];
        assert!((p.width * 1050 / 1920 - p.height).abs() <= 1, "{p:?}");
    }

    #[test]
    fn many_windows_stay_inside_the_margin() {
        for n in [2, 7, 12, 30] {
            let l = OverviewLayout::compute(n, SCREEN, 0);
            assert_eq!(l.cells.len(), n);
            for c in &l.cells {
                assert!(c.x >= MARGIN && c.right() <= 1920 - MARGIN, "{n}: {c:?}");
                assert!(c.y >= MARGIN && c.bottom() <= 1050 - MARGIN, "{n}: {c:?}");
            }
        }
    }

    #[test]
    fn hit_finds_cells_and_not_the_gaps() {
        let l = OverviewLayout::compute(3, SCREEN, 0);
        let c = l.cells[1];
        assert_eq!(hit(&l, c.x + 1, c.y + 1), Some(1));
        assert_eq!(hit(&l, c.x - GAP / 2, c.y + 10), None);
        assert_eq!(hit(&l, 5, 5), None);
    }

    #[test]
    fn up_and_down_go_to_the_nearest_cell_across() {
        let l = OverviewLayout::compute(5, SCREEN, 0);
        let mut o = Overview::new(5);
        o.selected = 1;
        assert_eq!(
            o.key(std::slice::from_ref(&l), &[], Key::Down),
            Event::Redraw
        );
        // Cell 1 is in the middle; of 3 and 4 below, 3 is no farther.
        assert!(o.selected == 3 || o.selected == 4);
        let below = o.selected;
        assert_eq!(
            o.key(std::slice::from_ref(&l), &[], Key::Down),
            Event::None,
            "no row below"
        );
        assert_eq!(o.selected, below);
        o.selected = 4;
        o.key(std::slice::from_ref(&l), &[], Key::Up);
        // Cells 1 and 2 are as near across; a tie goes to the left.
        assert_eq!(o.selected, 1);
        assert_eq!(
            o.key(std::slice::from_ref(&l), &[], Key::Up),
            Event::None,
            "no row above"
        );
    }

    #[test]
    fn left_right_stop_at_the_ends_and_tab_wraps() {
        let l = OverviewLayout::compute(3, SCREEN, 0);
        let mut o = Overview::new(3);
        assert_eq!(o.key(std::slice::from_ref(&l), &[], Key::Left), Event::None);
        o.key(std::slice::from_ref(&l), &[], Key::Right);
        o.key(std::slice::from_ref(&l), &[], Key::Right);
        assert_eq!(o.selected, 2);
        assert_eq!(
            o.key(std::slice::from_ref(&l), &[], Key::Right),
            Event::None
        );
        o.key(std::slice::from_ref(&l), &[], Key::Tab);
        assert_eq!(o.selected, 0);
        o.key(std::slice::from_ref(&l), &[], Key::BackTab);
        assert_eq!(o.selected, 2);
        o.key(std::slice::from_ref(&l), &[], Key::Home);
        assert_eq!(o.selected, 0);
        o.key(std::slice::from_ref(&l), &[], Key::End);
        assert_eq!(o.selected, 2);
        assert_eq!(
            o.key(std::slice::from_ref(&l), &[], Key::Enter),
            Event::Activate(2)
        );
        assert_eq!(
            o.key(std::slice::from_ref(&l), &[], Key::Escape),
            Event::Close
        );
    }

    #[test]
    fn a_key_drops_the_hover_and_a_click_off_the_cells_closes() {
        let l = OverviewLayout::compute(3, SCREEN, 0);
        let mut o = Overview::new(3);
        let w = |i| Some(Spot::Window(i));
        assert_eq!(o.hover(w(2)), Event::Redraw);
        assert_eq!(o.hover(w(2)), Event::None);
        assert_eq!(o.hover(w(9)), Event::Redraw, "past the list is off");
        assert_eq!(o.hot, None);
        o.hover(w(1));
        assert_eq!(
            o.key(std::slice::from_ref(&l), &[], Key::Left),
            Event::Redraw,
            "the hover goes"
        );
        assert_eq!(o.hot, None);
        assert_eq!(o.press(w(1), (0, 0)), Event::Redraw);
        assert_eq!(o.release(w(1)), Event::Activate(1));
        assert_eq!(o.press(None, (0, 0)), Event::Close);
    }

    #[test]
    fn a_selected_cell_takes_the_selection_and_activates_nothing() {
        let mut o = Overview::new(3);
        o.hover(Some(Spot::Window(0)));
        assert_eq!(o.select(2), Event::Redraw);
        assert_eq!(
            (o.selected, o.hot),
            (2, None),
            "the hover goes, as with a key"
        );
        assert_eq!(o.select(2), Event::None);
        assert_eq!(o.select(3), Event::None, "past the list");
        assert_eq!(o.selected, 2);
    }

    #[test]
    fn an_empty_overview_closes_on_enter() {
        let l = OverviewLayout::compute(0, SCREEN, 0);
        assert!(l.cells.is_empty());
        let mut o = Overview::new(0);
        assert_eq!(
            o.key(std::slice::from_ref(&l), &[], Key::Right),
            Event::None
        );
        assert_eq!(
            o.key(std::slice::from_ref(&l), &[], Key::Enter),
            Event::Close
        );
    }

    #[test]
    fn a_shorter_list_keeps_the_selection_in_range() {
        let mut o = Overview::new(4);
        o.selected = 3;
        o.hot = Some(2);
        o.set_len(2, None);
        assert_eq!((o.selected, o.hot), (1, None));
    }

    #[test]
    fn the_title_run_centres_icon_and_text_together() {
        let row = Rect::new(100, 0, 200, 24);
        let (ix, tx, t) = title_run(
            row,
            "abcd",
            1,
            true,
            |s| 10 * s.text.len() as i32,
            |s, _| crate::text::Cut {
                text: s.into(),
                lang: None,
            },
        );
        // 16 + 4 + 40 = 60 wide, centred in 200: from 170.
        assert_eq!((ix, tx, t.text.as_ref()), (170, 190, "abcd"));
        let (ix, tx, _) = title_run(
            row,
            "abcd",
            1,
            false,
            |s| 10 * s.text.len() as i32,
            |s, _| crate::text::Cut {
                text: s.into(),
                lang: None,
            },
        );
        assert_eq!((ix, tx), (180, 180));
    }

    #[test]
    fn scaled_doubles_and_the_well_widens_the_box() {
        let l = OverviewLayout::compute(2, SCREEN, 0);
        let s = l.scaled(2);
        assert_eq!(s.cells[1], l.cells[1].scaled(2));
        assert_eq!(s.pictures[1], l.pictures[1].scaled(2));
        let w = l.well(0).unwrap();
        assert_eq!(w.inset(2), l.pictures[0]);
        assert_eq!(s.well(0).unwrap(), w.scaled(2));
    }

    #[test]
    fn the_selected_window_has_the_focus() {
        let l = OverviewLayout::compute(3, SCREEN, 0);
        let mut t = Tree::window("", (1920, 1050));
        let titles = ["a", "b", "c"];
        let focus = access(
            &titles,
            1,
            false,
            std::slice::from_ref(&l),
            SCREEN,
            &mut t,
            access::ROOT,
        );
        let n = t.get(focus).unwrap();
        assert_eq!(n.label(), Some("b"));
        assert_eq!(n.is_selected(), Some(true));
        assert_eq!(n.bounds(), Some(access::bounds(l.cells[1])));
    }
    const RIGHT: Rect = Rect::new(1920, 0, 1280, 1024);

    #[test]
    fn a_window_goes_to_the_output_holding_most_of_it() {
        let outs = [SCREEN, RIGHT];
        let w = [
            Rect::new(100, 100, 800, 600),
            // 300 px on the left, 500 on the right.
            Rect::new(1620, 100, 800, 600),
            // 500 on the left, 300 on the right.
            Rect::new(1420, 100, 800, 600),
            // Off every output: nearest the right one.
            Rect::new(3400, 200, 100, 100),
            // Below the left one.
            Rect::new(200, 1400, 100, 100),
        ];
        assert_eq!(assign(&w, &outs), [0, 1, 0, 1, 0]);
        // An even split goes to the first.
        assert_eq!(assign(&[Rect::new(1820, 0, 200, 100)], &outs), [0]);
        assert_eq!(assign(&w[..1], &[]), [0]);
    }

    /// Three windows on the left output, two on the right one.
    fn two_grids() -> [OverviewLayout; 2] {
        [
            OverviewLayout::compute(3, SCREEN, 0),
            OverviewLayout::compute(2, RIGHT, 0),
        ]
    }

    #[test]
    fn hit_grids_numbers_the_windows_grid_by_grid() {
        let g = two_grids();
        let c = g[1].cells[1];
        assert_eq!(hit_grids(&g, RIGHT.x + c.x + 1, c.y + 1), Some(4));
        let c = g[0].cells[2];
        assert_eq!(hit_grids(&g, c.x + 1, c.y + 1), Some(2));
        assert_eq!(hit_grids(&g, RIGHT.x + 2, 2), None);
    }

    #[test]
    fn right_at_the_edge_crosses_to_the_next_output_and_left_comes_back() {
        let g = two_grids();
        assert_eq!(g[0].rows, [0, 2]);
        assert_eq!(g[1].rows, [0]);
        let mut o = Overview::new(5);
        o.selected = 1;
        assert_eq!(o.key(&g, &[], Key::Right), Event::Redraw);
        assert_eq!(o.selected, 3, "the right output's nearest cell");
        o.key(&g, &[], Key::Right);
        assert_eq!(o.selected, 4);
        assert_eq!(
            o.key(&g, &[], Key::Right),
            Event::None,
            "nothing further right"
        );
        o.selected = 3;
        o.key(&g, &[], Key::Left);
        assert_eq!(o.selected, 1, "back to the left grid's nearest cell");
        o.selected = 2;
        o.key(&g, &[], Key::Left);
        assert_eq!(o.selected, 1);
        o.key(&g, &[], Key::Left);
        assert_eq!(o.selected, 0);
        assert_eq!(o.key(&g, &[], Key::Left), Event::None);
    }

    #[test]
    fn home_and_end_stay_in_the_grid_and_tab_goes_through_every_window() {
        let g = two_grids();
        let mut o = Overview::new(5);
        o.selected = 4;
        o.key(&g, &[], Key::Home);
        assert_eq!(o.selected, 3);
        o.key(&g, &[], Key::End);
        assert_eq!(o.selected, 4);
        o.key(&g, &[], Key::Tab);
        assert_eq!(o.selected, 0);
        o.key(&g, &[], Key::End);
        assert_eq!(o.selected, 2);
        o.key(&g, &[], Key::Tab);
        assert_eq!(o.selected, 3);
    }

    #[test]
    fn up_and_down_cross_to_an_output_above_or_below() {
        let below = Rect::new(0, 1050, 1920, 1080);
        let g = [
            OverviewLayout::compute(1, SCREEN, 0),
            OverviewLayout::compute(0, RIGHT, 0),
            OverviewLayout::compute(3, below, 0),
        ];
        assert_eq!(g[2].rows, [0, 2]);
        let mut o = Overview::new(4);
        o.key(&g, &[], Key::Down);
        assert_eq!(o.selected, 1, "the top row below, the left of two as near");
        o.selected = 3;
        o.key(&g, &[], Key::Up);
        assert_eq!(o.selected, 1, "up inside the grid first");
        o.key(&g, &[], Key::Up);
        assert_eq!(o.selected, 0, "then across to the output above");
        assert_eq!(o.key(&g, &[], Key::Up), Event::None);
        o.selected = 3;
        assert_eq!(
            o.key(&g, &[], Key::Right),
            Event::None,
            "no output to the right below"
        );
    }

    #[test]
    fn access_places_each_window_on_its_own_output() {
        let g = two_grids();
        let whole = Rect::new(0, 0, 3200, 1050);
        let mut t = Tree::window("", (3200, 1050));
        let focus = access(
            &["a", "b", "c", "d", "e"],
            4,
            false,
            &g,
            whole,
            &mut t,
            access::ROOT,
        );
        let c = g[1].cells[1];
        let r = Rect::new(c.x + RIGHT.x, c.y, c.width, c.height);
        assert_eq!(t.get(focus).unwrap().bounds(), Some(access::bounds(r)));
    }

    #[test]
    fn one_desktop_has_no_row_and_leaves_the_grid_as_it_was() {
        let row = desktops_row(1, SCREEN, 0);
        assert!(row.cells.is_empty());
        assert_eq!(
            OverviewLayout::compute_under(3, SCREEN, 0, &row),
            OverviewLayout::compute(3, SCREEN, 0)
        );
    }

    #[test]
    fn the_row_centres_screen_shaped_desktops_and_the_grid_starts_under_it() {
        let row = desktops_row(4, SCREEN, 0);
        assert_eq!(row.cells.len(), 4);
        let p = row.pictures[0];
        assert_eq!((p.height, p.width), (DESK_H, DESK_H * 1920 / 1050));
        assert_eq!(row.cells[0].y, DESK_TOP);
        assert_eq!(row.cells[1].x - row.cells[0].right(), DESK_GAP);
        let (l, r) = (row.cells[0].x, SCREEN.width - row.cells[3].right());
        assert!((l - r).abs() <= 1, "centred: {l} and {r}");
        let grid = OverviewLayout::compute_under(3, SCREEN, 0, &row);
        let top = grid.cells.iter().map(|c| c.y).min().unwrap();
        assert!(top >= row.cells[0].bottom() + GAP, "{top}");
    }

    #[test]
    fn larger_text_grows_the_desktops_with_their_title_row() {
        let row = desktops_row(4, SCREEN, 12);
        assert_eq!(row.pictures[0].height, DESK_H * (TITLE_H + 12) / TITLE_H);
        assert_eq!(row.titles[0].height, TITLE_H + 12);
    }

    #[test]
    fn sixteen_desktops_shrink_to_fit_inside_the_margin() {
        let row = desktops_row(16, SCREEN, 0);
        assert!(row.cells[0].x >= MARGIN && row.cells[15].right() <= SCREEN.width - MARGIN);
        let p = row.pictures[0];
        assert!(p.height < DESK_H);
        assert!(
            (p.width * 1050 - p.height * 1920).abs() <= 1920,
            "keeps the screen's shape"
        );
    }

    #[test]
    fn spot_finds_a_desktop_on_any_outputs_row_and_a_window_under_it() {
        let g = two_grids();
        let rows: Vec<OverviewLayout> = g.iter().map(|l| desktops_row(3, l.area, 0)).collect();
        let d = rows[1].cells[2];
        let at = (RIGHT.x + d.x + 1, d.y + 1);
        assert_eq!(spot(&g, &rows, at.0, at.1), Some(Spot::Desktop(2)));
        let c = g[0].cells[0];
        assert_eq!(spot(&g, &rows, c.x + 1, c.y + 1), Some(Spot::Window(0)));
        assert_eq!(spot(&g, &rows, 0, 0), None);
    }

    #[test]
    fn a_click_on_a_desktop_shows_it_and_a_held_window_activates_on_release() {
        let mut o = Overview::new(3);
        let w = |i| Some(Spot::Window(i));
        assert_eq!(o.press(Some(Spot::Desktop(2)), (0, 0)), Event::Switch(2));
        o.press(w(1), (10, 10));
        assert_eq!(o.selected, 1, "the press selects");
        assert_eq!(
            o.motion((12, 13), w(1), true),
            Event::None,
            "under the drag travel"
        );
        assert_eq!(o.release(w(1)), Event::Activate(1));
        o.press(w(1), (10, 10));
        assert_eq!(o.release(w(2)), Event::None, "released off its cell");
    }

    #[test]
    fn with_nowhere_to_drop_a_drifting_press_drags_nothing_and_activates() {
        let mut o = Overview::new(3);
        let w = |i| Some(Spot::Window(i));
        o.press(w(1), (10, 10));
        assert_eq!(o.motion((15, 10), w(1), false), Event::None);
        assert_eq!(o.dragging(), None);
        assert_eq!(o.release(w(1)), Event::Activate(1));
        o.press(w(1), (10, 10));
        o.motion((300, 10), None, false);
        o.motion((15, 10), w(1), false);
        assert_eq!(o.release(w(1)), Event::Activate(1), "back over its cell");
    }

    #[test]
    fn a_drag_that_never_left_its_cell_activates_and_one_that_came_back_does_not() {
        let mut o = Overview::new(3);
        let w = |i| Some(Spot::Window(i));
        o.press(w(1), (10, 10));
        assert_eq!(o.motion((15, 10), w(1), true), Event::Redraw);
        assert_eq!(o.dragging(), Some(1));
        assert_eq!(o.release(w(1)), Event::Activate(1), "a drift");
        o.press(w(1), (10, 10));
        o.motion((15, 10), w(1), true);
        o.motion((300, 10), None, true);
        o.motion((15, 10), w(1), true);
        assert_eq!(o.release(w(1)), Event::Redraw, "put back");
    }

    #[test]
    fn a_window_dragged_onto_a_desktop_moves_there_and_anywhere_else_goes_back() {
        let mut o = Overview::new(3);
        let w = |i| Some(Spot::Window(i));
        o.press(w(2), (10, 10));
        assert_eq!(o.motion((10, 10 + DRAG_PX), w(2), true), Event::Redraw);
        assert_eq!(o.dragging(), Some(2));
        assert_eq!(o.hover(w(0)), Event::None, "lights no window");
        assert_eq!(o.hover(Some(Spot::Desktop(3))), Event::Redraw);
        assert_eq!(o.hot_desk, Some(3));
        assert_eq!(o.release(Some(Spot::Desktop(3))), Event::MoveTo(2, 3));
        assert_eq!(o.dragging(), None);
        o.press(w(2), (10, 10));
        o.motion((40, 10), w(1), true);
        assert_eq!(o.release(w(1)), Event::Redraw);
        assert_eq!(
            o.release(Some(Spot::Desktop(0))),
            Event::None,
            "no press held"
        );
    }

    #[test]
    fn a_new_window_list_moves_the_press_with_its_window_or_drops_it() {
        let mut o = Overview::new(3);
        let w = |i| Some(Spot::Window(i));
        o.press(w(2), (0, 0));
        o.motion((20, 0), w(2), true);
        o.set_len(4, Some(0));
        assert_eq!(o.dragging(), Some(0), "the window is first now");
        o.set_len(2, None);
        assert_eq!(o.drag, None, "the window left");
        assert_eq!(o.release(w(0)), Event::None);
    }

    #[test]
    fn a_cancelled_press_or_drag_activates_and_moves_nothing() {
        let mut o = Overview::new(3);
        let w = |i| Some(Spot::Window(i));
        o.press(w(1), (10, 10));
        assert_eq!(o.cancel(), Event::None);
        assert_eq!(o.release(w(1)), Event::None);
        o.press(w(1), (10, 10));
        o.motion((10, 40), Some(Spot::Desktop(2)), true);
        assert_eq!(o.cancel(), Event::Redraw, "the drag ends");
        assert_eq!(o.release(Some(Spot::Desktop(2))), Event::None);
    }

    /// One grid of `windows` under a row of three desktops on SCREEN.
    fn grid_under_desks(windows: usize) -> ([OverviewLayout; 1], [OverviewLayout; 1]) {
        let row = desktops_row(3, SCREEN, 0);
        let grid = OverviewLayout::compute_under(windows, SCREEN, 0, &row);
        ([grid], [row])
    }

    #[test]
    fn up_from_the_top_row_enters_the_desktops_row_at_the_nearest_desktop() {
        let (g, r) = grid_under_desks(5);
        let mut o = Overview::new(5);
        o.selected = 3;
        o.hot = Some(4);
        assert_eq!(o.key(&g, &r, Key::Up), Event::Redraw);
        assert_eq!(o.desk_focus, None, "up inside the grid first");
        o.selected = 0;
        assert_eq!(o.key(&g, &r, Key::Up), Event::Redraw);
        let mid = |c: Rect| c.x + c.width / 2;
        let near = (0..3)
            .min_by_key(|&d| (mid(r[0].cells[d]) - mid(g[0].cells[0])).abs())
            .unwrap();
        assert_eq!(o.desk_focus, Some((0, near)));
        assert_eq!(o.hot, None, "the keys own the highlight");
        assert_eq!(o.selected, 0, "the window selection is kept");
        assert_eq!(o.key(&g, &r, Key::Up), Event::None, "nothing above the row");
    }

    #[test]
    fn left_right_home_and_end_move_along_the_row_and_enter_shows_the_desktop() {
        let (g, r) = grid_under_desks(1);
        let mut o = Overview::new(1);
        o.key(&g, &r, Key::Up);
        assert_eq!(
            o.desk_focus,
            Some((0, 1)),
            "the middle desktop, over the one window"
        );
        o.key(&g, &r, Key::Left);
        assert_eq!(o.desk_focus, Some((0, 0)));
        assert_eq!(o.key(&g, &r, Key::Left), Event::None, "stops at the first");
        o.key(&g, &r, Key::End);
        assert_eq!(o.desk_focus, Some((0, 2)));
        assert_eq!(o.key(&g, &r, Key::Right), Event::None, "stops at the last");
        o.key(&g, &r, Key::Home);
        assert_eq!(o.desk_focus, Some((0, 0)));
        o.key(&g, &r, Key::Right);
        assert_eq!(o.key(&g, &r, Key::Enter), Event::Switch(1));
        assert_eq!(
            o.desk_focus,
            Some((0, 1)),
            "the keys stay on the desktop shown"
        );
        assert_eq!(o.key(&g, &r, Key::Escape), Event::Close);
    }

    #[test]
    fn down_and_tab_go_back_from_the_row_to_the_windows() {
        let (g, r) = grid_under_desks(5);
        let mut o = Overview::new(5);
        o.selected = 4;
        o.desk_focus = Some((0, 0));
        assert_eq!(o.key(&g, &r, Key::Down), Event::Redraw);
        assert_eq!(o.desk_focus, None);
        let mid = |c: Rect| c.x + c.width / 2;
        let top = g[0].row(0);
        let near = top
            .min_by_key(|&k| (mid(g[0].cells[k]) - mid(r[0].cells[0])).abs())
            .unwrap();
        assert_eq!(o.selected, near, "the top row's window nearest across");
        o.desk_focus = Some((0, 2));
        o.selected = 4;
        assert_eq!(o.key(&g, &r, Key::Tab), Event::Redraw);
        assert_eq!(
            (o.desk_focus, o.selected),
            (None, 4),
            "back to the selected window"
        );
        o.desk_focus = Some((0, 2));
        o.key(&g, &r, Key::BackTab);
        assert_eq!((o.desk_focus, o.selected), (None, 4));
    }

    #[test]
    fn with_no_windows_up_or_down_reaches_the_row_and_nothing_leaves_it() {
        let (g, r) = grid_under_desks(0);
        let mut o = Overview::new(0);
        assert_eq!(o.key(&g, &r, Key::Down), Event::Redraw);
        assert_eq!(o.desk_focus, Some((0, 1)), "the middle desktop");
        assert_eq!(o.key(&g, &r, Key::Down), Event::None);
        assert_eq!(o.key(&g, &r, Key::Tab), Event::None);
        assert_eq!(o.key(&g, &r, Key::Enter), Event::Switch(1));
        let mut o = Overview::new(0);
        assert_eq!(
            o.key(&g, &[], Key::Up),
            Event::None,
            "no row, nowhere to go"
        );
        assert_eq!(o.key(&g, &[], Key::Enter), Event::Close);
    }

    #[test]
    fn up_from_a_row_crosses_to_the_output_above() {
        let below = Rect::new(0, 1050, 1920, 1080);
        let rows = [desktops_row(3, SCREEN, 0), desktops_row(3, below, 0)];
        let g = [
            OverviewLayout::compute_under(1, SCREEN, 0, &rows[0]),
            OverviewLayout::compute_under(2, below, 0, &rows[1]),
        ];
        let mut o = Overview::new(3);
        o.selected = 1;
        o.key(&g, &rows, Key::Up);
        assert_eq!(o.desk_focus.map(|f| f.0), Some(1), "the lower output's row");
        assert_eq!(o.key(&g, &rows, Key::Up), Event::Redraw);
        assert_eq!((o.desk_focus, o.selected), (None, 0), "the window above");
    }

    #[test]
    fn the_row_focus_follows_a_shorter_row_and_leaves_with_its_row() {
        let (g, r) = grid_under_desks(2);
        let mut o = Overview::new(2);
        o.desk_focus = Some((0, 5));
        o.key(&g, &r, Key::Left);
        assert_eq!(o.desk_focus, Some((0, 1)), "from the last desktop");
        assert_eq!(o.key(&g, &[], Key::Right), Event::Redraw);
        assert_eq!(
            (o.desk_focus, o.selected),
            (None, 1),
            "the grid's keys again"
        );
    }

    #[test]
    fn new_rows_keep_the_keys_on_the_nearest_desktop_or_take_them_out() {
        let below = Rect::new(0, 1050, 1920, 1080);
        let four = [desktops_row(4, SCREEN, 0), desktops_row(4, below, 0)];
        let three = [desktops_row(3, SCREEN, 0), desktops_row(3, below, 0)];
        let mut o = Overview::new(2);
        o.desk_focus = Some((1, 3));
        o.set_rows(&four, &three);
        assert_eq!(o.desk_focus, Some((1, 2)), "the last desktop left");
        o.key(&[], &three, Key::Left);
        assert_eq!(o.desk_focus, Some((1, 1)), "Left skips none");
        let halved = [
            three[0].clone(),
            desktops_row(3, Rect::new(0, 1050, 960, 540), 0),
        ];
        o.set_rows(&three, &halved);
        assert_eq!(o.desk_focus, Some((1, 1)), "its output at another scale");
        o.set_rows(&halved, &[three[0].clone(), desktops_row(1, below, 0)]);
        assert_eq!(o.desk_focus, None, "one desktop shows no row");
    }

    #[test]
    fn a_press_or_a_readers_window_focus_takes_the_keys_out_of_the_row() {
        let mut o = Overview::new(3);
        o.desk_focus = Some((0, 1));
        assert_eq!(o.select(0), Event::Redraw, "the selection itself");
        assert_eq!(o.desk_focus, None);
        assert_eq!(o.select_desk(0, 2), Event::Redraw);
        assert_eq!(o.select_desk(0, 2), Event::None);
        o.press(Some(Spot::Desktop(0)), (0, 0));
        assert_eq!(o.desk_focus, None);
    }

    #[test]
    fn access_focuses_the_desktop_the_keys_are_on() {
        let row = desktops_row(3, SCREEN, 0);
        let mut t = Tree::window("", (1920, 1050));
        let names = ["Mail", "Desktop 2", "Code"];
        let focus = access_desktops(&names, 0, Some(1), &row, SCREEN, &mut t, access::ROOT);
        assert_eq!(focus, t.find(Role::Button, "Desktop 2"));
        let mut t = Tree::window("", (1920, 1050));
        assert_eq!(
            access_desktops(&names, 0, None, &row, SCREEN, &mut t, access::ROOT),
            None
        );
    }

    #[test]
    fn access_lists_the_desktops_by_name_the_current_one_on() {
        let row = desktops_row(3, Rect::new(1280, 0, 1920, 1050), 0);
        let whole = Rect::new(0, 0, 3200, 1050);
        let mut t = Tree::window("", (3200, 1050));
        access_desktops(
            &["Mail", "Desktop 2", "Code"],
            2,
            None,
            &row,
            whole,
            &mut t,
            access::ROOT,
        );
        let bar = t.find(Role::Toolbar, "Desktops").expect("the row");
        let code = t.find(Role::Button, "Code").expect("a desktop");
        let n = t.get(code).unwrap();
        assert_eq!(n.toggled(), Some(accesskit::Toggled::True));
        let c = row.cells[2];
        let r = Rect::new(c.x + 1280, c.y, c.width, c.height);
        assert_eq!(n.bounds(), Some(access::bounds(r)));
        let mail = t.get(t.find(Role::Button, "Mail").unwrap()).unwrap();
        assert_eq!(mail.toggled(), Some(accesskit::Toggled::False));
        assert!(t.get(bar).is_some());
    }

    #[test]
    fn a_desktops_picture_outlines_its_windows_the_top_one_active() {
        let colors = crate::theme::ColorScheme::default();
        let mut c = Canvas::new(200, 120);
        let r = Rect::new(10, 10, 160, 100);
        let screen = Rect::new(0, 0, 1600, 1000);
        let windows = [Rect::new(0, 0, 800, 500), Rect::new(800, 500, 800, 500)];
        let d = Desk {
            name: "Desktop 1",
            windows: &windows,
            live: &[],
            icons: &[],
            wallpaper: None,
        };
        draw_map(&mut c, &colors, r, screen, &d, 1);
        assert_eq!(c.get(0, 0), 0, "nothing outside the box");
        assert_eq!(
            c.get(130, 30),
            colors.background.argb(),
            "the desktop between"
        );
        assert_eq!(c.get(10, 10), colors.window_frame.argb());
        assert_eq!(c.get(15, 11), colors.inactive_title.argb());
        assert_eq!(c.get(95, 61), colors.active_title.argb(), "the top window");
        assert_eq!(c.get(120, 90), colors.button_face.argb());
    }

    #[test]
    fn a_live_window_is_left_out_of_its_desktops_picture_for_the_host_to_cover() {
        let colors = crate::theme::ColorScheme::default();
        let mut c = Canvas::new(200, 120);
        let r = Rect::new(10, 10, 160, 100);
        let screen = Rect::new(0, 0, 1600, 1000);
        let windows = [Rect::new(0, 0, 800, 500), Rect::new(800, 500, 800, 500)];
        let d = Desk {
            name: "Desktop 1",
            windows: &windows,
            live: &[false, true],
            icons: &[],
            wallpaper: None,
        };
        draw_map(&mut c, &colors, r, screen, &d, 1);
        assert_eq!(map_box(r, screen, windows[1], 1), Rect::new(90, 60, 80, 50));
        assert_eq!(c.get(120, 90), colors.background.argb(), "the live one");
        assert_eq!(
            c.get(15, 11),
            colors.inactive_title.argb(),
            "the outlined one"
        );
        let tiny = map_box(r, screen, Rect::new(1600, 0, 2, 2), 2);
        assert_eq!(
            (tiny.x, tiny.width, tiny.height),
            (170, 8, 8),
            "unclipped, 4 px a side"
        );
    }
}
