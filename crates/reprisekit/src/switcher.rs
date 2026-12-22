//! The Alt+Tab switcher as a model: what the panel lists and in what order, where it opens, how the
//! selection steps, and where its cells go. Entries are the windows and open dialogs in focus order
//! (most recent first), with the desktop entry last when the host lists one.
//!
//! Two layouts share [`SwitcherLayout`]. The icon layout ([`SwitcherLayout::compute`]) is a
//! fixed-width panel of 43 px icon cells, seven to a row, with the selected entry's title in a field
//! below and an optional preview well above. The thumbnail layout ([`SwitcherLayout::thumbnails`])
//! puts every entry in a cell of a look's [`Grid`], rows of cells under a title band, each holding a
//! picture box; a look's icon grid laid out this way may take the preview well under its title
//! band ([`SwitcherLayout::thumbnails_with_well`]). [`hit`] finds the entry under the pointer in either. `controls::switcher` draws Classic's panels.

use crate::anim::{self, Ease, RectGlide, Tween};
use crate::raster::{Canvas, Insets, Rect};
use crate::theme::TextUnits;
use std::time::Instant;

/// The icon panel: 330 px wide whatever the count, 43 px icon cells from 19 px below the top, at most
/// 7 per row and 3 rows (more windows page), a 25 px title field (grown with the text size) 14 px in
/// from the sides, 10 px under the icons and 10 px above the bottom.
pub const WIDTH: i32 = 330;
pub const CELL: i32 = 43;
pub const COLS: usize = 7;
pub const MAX_ROWS: usize = 3;
const TOP: i32 = 19;
const SIDE: i32 = 14;
const FIELD_H: i32 = 25;
const FIELD_GAP: i32 = 10;
const BOTTOM: i32 = 10;
pub const ICON_PX: i32 = 32;
/// The preview well: 400x250, 14 px in from the panel's top-left, widening the panel to 428; the icon cells start 5 px under it.
const PREVIEW_W: i32 = 400;
const PREVIEW_H: i32 = 250;
const PREVIEW_GAP: i32 = 5;
const THUMB_MAX_ROWS: usize = 3;

/// A look's thumbnail panel geometry, at scale 1: the cell (the selection box), the row gap (columns
/// abut), the panel's edge round the cells (its top holds the title band), the title's baseline and size
/// (0: the theme's font size), the picture box (cell-relative), how far the icon's bottom-right sits
/// past the picture's, the most columns, and the shadow and corners as in [`crate::taskpreview::Grid`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    pub cell: (i32, i32),
    pub row_gap: i32,
    pub pad: Insets,
    pub title_baseline: i32,
    pub title_px: u32,
    pub picture: Rect,
    pub badge: (i32, i32),
    pub max_cols: usize,
    pub shadow: Insets,
    pub corner: &'static [i32],
}

/// How large a thumbnail layout's pictures are (`[switcher] size`): Small as the look's grid draws
/// them, Medium 1.5 times, Large twice and Huge three times as wide and tall.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Size {
    #[default]
    Small,
    Medium,
    Large,
    Huge,
}

impl Grid {
    /// The grid with a title size of its own grown with `text`, its band and baseline by as much.
    pub fn for_text(self, text: TextUnits) -> Grid {
        let title_px = text.px(self.title_px);
        let more = title_px as i32 - self.title_px as i32;
        Grid {
            title_px,
            title_baseline: self.title_baseline + more,
            pad: Insets {
                top: self.pad.top + more,
                ..self.pad
            },
            ..self
        }
    }

    /// The grid with its pictures grown for `size` and its cells with them, margins kept.
    pub fn sized(self, size: Size) -> Grid {
        let (num, den) = match size {
            Size::Small => return self,
            Size::Medium => (3, 2),
            Size::Large => (2, 1),
            Size::Huge => (3, 1),
        };
        let p = self.picture;
        let grow = |v: i32| (v * num + den / 2) / den;
        let (w, h) = (grow(p.width), grow(p.height));
        Grid {
            cell: (self.cell.0 + w - p.width, self.cell.1 + h - p.height),
            picture: Rect::new(p.x, p.y, w, h),
            ..self
        }
    }
}

/// One shown entry of a thumbnail layout, for the painters.
///
/// `picture: Some(r)`: a picture fills `r`, panel-relative (painters shift it by
/// `-layout.canvas().x/y`) and fitted by the host. It is live unless `still` is set, in which case the
/// painter blits `still` at `r`. `picture: None`: the icon (or fallback glyph) stands in, centred in the cell's box.
#[derive(Clone, Copy)]
pub struct ThumbCell<'a> {
    pub icon: Option<&'a Canvas>,
    pub picture: Option<Rect>,
    pub still: Option<&'a Canvas>,
}

/// The switcher's entries, most recent first, from the windows (most recently focused first) and the
/// open dialogs (top first). Dialogs sit above every window, so they follow the entry with the
/// keyboard: first when a dialog has it (`dialog_first`), else after the focused window. `desktop` goes last.
pub fn order<T: Clone>(
    windows: &[T],
    dialogs: &[T],
    dialog_first: bool,
    desktop: Option<T>,
) -> Vec<T> {
    let split = usize::from(!dialog_first).min(windows.len());
    let (head, tail) = windows.split_at(split);
    let mut entries = [head, dialogs, tail].concat();
    entries.extend(desktop);
    entries
}

/// The entry the panel opens on, or None when there is nothing to switch to. `len` counts the desktop
/// entry when `desktop` is on, which alone is nothing to switch to. A window or dialog holding the
/// keyboard (`held`) is entry 0, so the panel starts on entry 1.
pub fn start(len: usize, held: bool, desktop: bool) -> Option<usize> {
    let real = len - usize::from(desktop && len > 0);
    if real == 0 {
        return None;
    }
    let first = usize::from(held);
    (len > first).then_some(first)
}

/// Advance `selected` by one, wrapping; `backwards` reverses. `len` zero returns 0.
pub fn step(selected: usize, len: usize, backwards: bool) -> usize {
    if len == 0 {
        return 0;
    }
    if backwards {
        (selected + len - 1) % len
    } else {
        (selected + 1) % len
    }
}

/// How long the selection box takes to glide to the next entry, and the title to cross-fade.
pub const GLIDE_MS: u32 = 80;

/// The selection box gliding from where it was drawn to the selected cell, and the title
/// cross-fading from `was`'s (a host's key for the entry it named) to the one it names now. A step
/// while it glides starts a new glide from where the box is drawn, so held keys never queue motion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glide<T> {
    motion: RectGlide,
    was: T,
    title: Tween,
}

impl<T: Copy> Glide<T> {
    /// A step away from the cell `left` (logical, like a layout's cells), whose entry `was` the
    /// title named. `last`, a glide still under way toward `left`, is continued: the box leaves
    /// from where it is drawn, and of the two titles it cross-fades the one showing more stays at
    /// its level while the other gives way to the new one.
    pub fn start(last: Option<Glide<T>>, left: Rect, was: T, now: Instant) -> Glide<T> {
        let last = last.filter(|g| !g.settled(now));
        let from = last.map_or_else(|| anim::edges(left), |g| g.motion.edges(left, now));
        let (was, level) = match last {
            Some(g) if g.title_level(now) < 0.5 => (g.was, g.title_level(now)),
            Some(g) => (was, 1.0 - g.title_level(now)),
            None => (was, 0.0),
        };
        Glide {
            motion: RectGlide::new(from, now, GLIDE_MS, Ease::Out),
            was,
            title: Tween::new(f64::from(level), 1.0, now, GLIDE_MS, Ease::Out),
        }
    }

    /// The box's rect at `now` gliding toward `to` (logical), in device pixels at `scale`.
    pub fn rect(&self, to: Rect, scale: i32, now: Instant) -> Rect {
        self.motion.rect(to, scale, now)
    }

    /// The entry the outgoing title names.
    pub fn was(&self) -> T {
        self.was
    }

    /// How far the title has cross-faded to the new one: 0 shows `was`'s alone, 1 the new one.
    pub fn title_level(&self, now: Instant) -> f32 {
        self.title.value(now) as f32
    }

    pub fn settled(&self, now: Instant) -> bool {
        self.motion.settled(now) && self.title.settled(now)
    }
}

/// The panel's rect (in `area`'s coordinates), each shown entry's cell relative to the panel's
/// top-left, the title field (the title band of a thumbnail layout), the preview well if any, and the
/// first entry shown (paging). A thumbnail layout also has each shown cell's well round its picture
/// box, and the grid it was laid out on; an icon layout has neither. `scale` is device pixels per
/// logical pixel: 1 from a constructor, `n` from `scaled(n)`. `gliding` is where the selection box
/// is drawn mid-glide, like a cell; None (as a constructor leaves it) draws it round the selected cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwitcherLayout {
    pub rect: Rect,
    pub cells: Vec<Rect>,
    pub field: Rect,
    pub preview: Option<Rect>,
    pub first: usize,
    pub wells: Vec<Rect>,
    pub scale: i32,
    pub grid: Option<Grid>,
    pub gliding: Option<Rect>,
}

impl SwitcherLayout {
    /// Lay out `count` entries as icons with `selected` on the shown page: the row of cells is centred
    /// (left-aligned rows below), the panel grows 43 px per row and is centred in `area`. `preview` adds the well above;
    /// the title field grows with `text`.
    pub fn compute(
        count: usize,
        selected: usize,
        area: Rect,
        preview: bool,
        text: TextUnits,
    ) -> SwitcherLayout {
        let page = COLS * MAX_ROWS;
        let first = (selected / page) * page;
        let shown = count.saturating_sub(first).min(page);
        let cols = shown.min(COLS) as i32;
        let rows = shown.div_ceil(COLS).max(1) as i32;
        let (width, well, top) = if preview {
            let well = Rect::new(SIDE, SIDE, PREVIEW_W, PREVIEW_H);
            (
                PREVIEW_W + 2 * SIDE,
                Some(well),
                well.bottom() + PREVIEW_GAP,
            )
        } else {
            (WIDTH, None, TOP)
        };
        let x0 = (width - cols * CELL + 1) / 2;
        let cells = (0..shown)
            .map(|i| {
                let (c, r) = ((i % COLS) as i32, (i / COLS) as i32);
                Rect::new(x0 + c * CELL, top + r * CELL, CELL, CELL)
            })
            .collect();
        let field_y = top + rows * CELL + FIELD_GAP;
        let field = Rect::new(SIDE, field_y, width - 2 * SIDE, text.len(FIELD_H));
        let height = field.bottom() + BOTTOM;
        let x = area.x + (area.width - width) / 2;
        let y = area.y + (area.height - height) / 2;
        SwitcherLayout {
            rect: Rect::new(x, y, width, height),
            cells,
            field,
            preview: well,
            first,
            wells: Vec::new(),
            scale: 1,
            grid: None,
            gliding: None,
        }
    }

    /// Lay out `count` entries as thumbnails with `selected` on the shown page: `grid.cell` cells
    /// abutting across, `grid.row_gap` between rows, as many columns as fit `area` (1 to
    /// `grid.max_cols`) and rows (1 to 3), the panel as wide as the first row and centred, later rows
    /// left-aligned. `field` is the title band; `wells` are the picture boxes widened by the 2 px edge
    /// `taskpreview::fit` takes off.
    pub fn thumbnails(count: usize, selected: usize, area: Rect, grid: Grid) -> SwitcherLayout {
        let (cw, ch) = grid.cell;
        let p = grid.pad;
        let fit_cols =
            ((area.width - p.left - p.right) / cw).clamp(1, grid.max_cols as i32) as usize;
        let fit_rows = ((area.height - p.top - p.bottom + grid.row_gap) / (ch + grid.row_gap))
            .clamp(1, THUMB_MAX_ROWS as i32) as usize;
        let page = fit_cols * fit_rows;
        let first = (selected / page) * page;
        let shown = count.saturating_sub(first).min(page);
        let cols = shown.clamp(1, fit_cols);
        let rows = shown.div_ceil(cols).max(1) as i32;
        let width = p.left + cols as i32 * cw + p.right;
        let height = p.top + rows * ch + (rows - 1) * grid.row_gap + p.bottom;
        let cells: Vec<Rect> = (0..shown)
            .map(|i| {
                let (c, r) = ((i % cols) as i32, (i / cols) as i32);
                Rect::new(p.left + c * cw, p.top + r * (ch + grid.row_gap), cw, ch)
            })
            .collect();
        let wells = cells
            .iter()
            .map(|c| {
                let b = grid.picture;
                Rect::new(c.x + b.x - 2, c.y + b.y - 2, b.width + 4, b.height + 4)
            })
            .collect();
        let x = area.x + (area.width - width) / 2;
        let y = area.y + (area.height - height) / 2;
        SwitcherLayout {
            rect: Rect::new(x, y, width, height),
            cells,
            field: Rect::new(p.left, 0, width - p.left - p.right, p.top),
            preview: None,
            first,
            wells,
            scale: 1,
            grid: Some(grid),
            gliding: None,
        }
    }

    /// [`SwitcherLayout::thumbnails`] with the preview well under the title band, the cells a row
    /// gap below it and centred, the panel widened to the well and centred in `area`. The rows
    /// that fit are counted with the well's height taken off `area`. Whether the well shows
    /// depends on `area` and `grid` alone ([`well_fits`]), so every page and count agree.
    pub fn thumbnails_with_well(
        count: usize,
        selected: usize,
        area: Rect,
        grid: Grid,
    ) -> SwitcherLayout {
        if !well_fits(area, grid) {
            return Self::thumbnails(count, selected, area, grid);
        }
        let rest = Rect::new(
            area.x,
            area.y,
            area.width,
            area.height - PREVIEW_H - grid.row_gap,
        );
        let l = Self::thumbnails(count, selected, rest, grid);
        let p = grid.pad;
        let width = l.rect.width.max(p.left + PREVIEW_W + p.right);
        let height = l.rect.height + PREVIEW_H + grid.row_gap;
        let (dx, dy) = ((width - l.rect.width) / 2, PREVIEW_H + grid.row_gap);
        let shift = |r: &Rect| Rect::new(r.x + dx, r.y + dy, r.width, r.height);
        SwitcherLayout {
            rect: Rect::new(
                area.x + (area.width - width) / 2,
                area.y + (area.height - height) / 2,
                width,
                height,
            ),
            cells: l.cells.iter().map(shift).collect(),
            wells: l.wells.iter().map(shift).collect(),
            field: Rect::new(p.left, 0, width - p.left - p.right, p.top),
            preview: Some(Rect::new(
                (width - PREVIEW_W) / 2,
                p.top,
                PREVIEW_W,
                PREVIEW_H,
            )),
            ..l
        }
    }

    /// The same layout in device pixels for drawing at scale `n`; the grid stays at scale 1.
    pub fn scaled(&self, n: i32) -> SwitcherLayout {
        let n = n.max(1);
        SwitcherLayout {
            rect: self.rect.scaled(n),
            cells: self.cells.iter().map(|r| r.scaled(n)).collect(),
            field: self.field.scaled(n),
            preview: self.preview.map(|r| r.scaled(n)),
            first: self.first,
            wells: self.wells.iter().map(|r| r.scaled(n)).collect(),
            scale: self.scale * n,
            grid: self.grid,
            gliding: self.gliding.map(|r| r.scaled(n)),
        }
    }

    /// The panel plus its shadow, relative to the panel's top-left, in this layout's pixels. No grid, no shadow.
    pub fn canvas(&self) -> Rect {
        let s = self.scale.max(1);
        let m = self.grid.map_or(Insets::ZERO, |g| g.shadow);
        Rect::new(
            -m.left * s,
            -m.top * s,
            self.rect.width + (m.left + m.right) * s,
            self.rect.height + (m.top + m.bottom) * s,
        )
    }

    /// Where the panel's buffers take the pointer: the panel itself, relative to `canvas()`'s top-left, so the shadow takes none.
    pub fn input_area(&self) -> Rect {
        let c = self.canvas();
        Rect::new(-c.x, -c.y, self.rect.width, self.rect.height)
    }
}

/// Whether the preview well fits `area` above one row of `grid`'s cells.
pub fn well_fits(area: Rect, grid: Grid) -> bool {
    let p = grid.pad;
    let height = p.top + PREVIEW_H + grid.row_gap + grid.cell.1 + p.bottom;
    let width = (p.left + PREVIEW_W + p.right).max(p.left + grid.cell.0 + p.right);
    height <= area.height && width <= area.width
}

/// The entry under `(x, y)`, relative to the panel's top-left in the layout's pixels: a shown cell's,
/// counted from `layout.first`. Gaps, the title band and the edge hit nothing.
pub fn hit(layout: &SwitcherLayout, x: i32, y: i32) -> Option<usize> {
    layout
        .cells
        .iter()
        .position(|c| c.contains(x, y))
        .map(|k| layout.first + k)
}

/// Where an icon `icon_px` square goes over `picture` (device pixels at `scale`): bottom-right `grid.badge` past the picture's.
pub fn badge(grid: &Grid, picture: Rect, icon_px: i32, scale: i32) -> (i32, i32) {
    let s = scale.max(1);
    (
        picture.right() + grid.badge.0 * s - icon_px,
        picture.bottom() + grid.badge.1 * s - icon_px,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::switcher::CLASSIC as G;

    #[test]
    fn an_icon_grid_takes_the_well_under_its_title_band_on_1024x768() {
        let grid = crate::glass::switcher::ICON_GRID;
        let area = Rect::new(0, 0, 1024, 728);
        for n in [1, 7, 21] {
            let plain = SwitcherLayout::thumbnails(n, 0, area, grid);
            let l = SwitcherLayout::thumbnails_with_well(n, 0, area, grid);
            let well = l.preview.expect("the well fits");
            assert_eq!(
                well,
                Rect::new(8, 45, 400, 250),
                "{n}: under the title band"
            );
            assert_eq!(l.rect.width, 416, "{n}: as wide as the well and its edges");
            assert_eq!(
                l.rect.height,
                plain.rect.height + 258,
                "{n}: taller by the well and a gap"
            );
            assert!(
                l.rect.y >= area.y && l.rect.bottom() <= area.bottom(),
                "{n}: {:?} on the screen",
                l.rect
            );
            assert_eq!(
                l.cells[0].y,
                well.bottom() + 8,
                "{n}: the icons a row gap below"
            );
            let row = n.min(7) - 1;
            assert_eq!(
                l.cells[0].x,
                l.rect.width - l.cells[row].right(),
                "{n}: the row centred"
            );
            let moved = |a: Rect, b: Rect| (a.x - b.x, a.y - b.y);
            assert_eq!(
                moved(l.wells[0], plain.wells[0]),
                moved(l.cells[0], plain.cells[0]),
                "{n}: the picture boxes move with their cells"
            );
        }
        let small = Rect::new(0, 0, 600, 300);
        assert_eq!(
            SwitcherLayout::thumbnails_with_well(3, 0, small, grid),
            SwitcherLayout::thumbnails(3, 0, small, grid),
            "no room: no well"
        );
    }

    #[test]
    fn the_well_counts_against_the_rows_so_every_page_and_count_keep_it() {
        let grid = crate::glass::switcher::ICON_GRID;
        for h in [431, 460, 494] {
            let area = Rect::new(0, 0, 1366, h);
            let at = |n: usize, selected: usize| {
                SwitcherLayout::thumbnails_with_well(n, selected, area, grid)
            };
            for (n, selected) in [(21, 0), (21, 20), (14, 0), (15, 0), (15, 14), (1, 0)] {
                let l = at(n, selected);
                assert!(
                    l.preview.is_some(),
                    "{h} px, {n} entries on {selected}: a well"
                );
                assert!(
                    l.rect.bottom() <= h,
                    "{h} px, {n} on {selected}: {:?}",
                    l.rect
                );
            }
            assert_eq!(
                at(14, 0).rect,
                at(15, 0).rect,
                "{h} px: a full first page alike"
            );
            assert_eq!(
                at(21, 0).rect,
                at(21, 7).rect,
                "{h} px: pages of one count alike"
            );
        }
        assert!(
            well_fits(Rect::new(0, 0, 1366, 367), grid),
            "one row under it"
        );
        assert!(
            !well_fits(Rect::new(0, 0, 1366, 366), grid),
            "no room for a row under it"
        );
    }

    #[test]
    fn order_puts_the_desktop_last() {
        let w = ["foot", "notepad"];
        let d = ["Run"];
        assert_eq!(
            order(&w, &d, false, Some("Desktop")),
            ["foot", "Run", "notepad", "Desktop"]
        );
        assert_eq!(order(&w, &d, true, None), ["Run", "foot", "notepad"]);
    }

    #[test]
    fn start_ignores_a_lone_desktop_entry() {
        assert_eq!(start(1, false, true), None);
        // One window and the desktop: the desktop holds the keyboard, so the window is entry 0 and the panel opens on it.
        assert_eq!(start(2, false, true), Some(0));
        assert_eq!(start(2, true, true), Some(1));
        assert_eq!(start(3, true, false), Some(1));
        assert_eq!(start(1, true, false), None);
    }

    #[test]
    fn a_desktop_and_one_window_still_switch() {
        assert!(start(2, true, true).is_some());
        assert!(start(1, false, true).is_none());
    }

    #[test]
    fn three_rows_of_seven_on_a_wide_screen() {
        let l = SwitcherLayout::thumbnails(16, 1, Rect::new(0, 0, 1920, 1040), G);
        assert_eq!(l.rect, Rect::new(448, 358, 1024, 324));
        assert_eq!(l.cells[0], Rect::new(8, 45, 144, 85));
        assert_eq!(l.cells[1].x, 152);
        assert_eq!(l.cells[7], Rect::new(8, 138, 144, 85));
        assert_eq!(l.cells[14].y, 231);
        assert_eq!(l.cells[15].x, 152);
        assert_eq!(l.wells[0], Rect::new(8 + 9, 45 + 6, 126, 73));
        assert_eq!(l.field, Rect::new(8, 0, 1008, 45), "the title band");
    }

    #[test]
    fn every_well_has_the_size_of_a_lone_entry_s_well() {
        // The compositor composes the desktop still for a one-entry layout ahead of the first open.
        let area = Rect::new(0, 0, 1920, 1040);
        let lone = SwitcherLayout::thumbnails(1, 0, area, G).wells[0];
        for n in [2, 7, 16, 30] {
            let l = SwitcherLayout::thumbnails(n, n - 1, area, G);
            assert!(
                l.wells
                    .iter()
                    .all(|w| (w.width, w.height) == (lone.width, lone.height)),
                "{n} entries: every well {}x{}",
                lone.width,
                lone.height
            );
        }
    }

    #[test]
    fn one_row_is_as_wide_as_its_cells() {
        let l = SwitcherLayout::thumbnails(6, 1, Rect::new(0, 0, 1920, 1040), G);
        assert_eq!((l.rect.width, l.rect.height), (16 + 6 * 144, 45 + 85 + 8));
    }

    #[test]
    fn thumbnails_fit_a_narrow_area_and_page() {
        let l = SwitcherLayout::thumbnails(20, 16, Rect::new(0, 0, 800, 600), G);
        assert_eq!(l.first, 15);
        assert_eq!(l.cells.len(), 5);
        assert_eq!(l.rect.width, 16 + 5 * 144);
        assert!(l.rect.x >= 0 && l.rect.right() <= 800);
    }

    #[test]
    fn sized_grids_grow_the_picture_and_keep_its_margins() {
        assert_eq!(G.sized(Size::Small), G);
        let m = G.sized(Size::Medium);
        assert_eq!(m.picture, Rect::new(11, 8, 183, 104));
        assert_eq!(m.cell, (205, 120));
        let l = G.sized(Size::Large);
        assert_eq!(l.picture, Rect::new(11, 8, 244, 138));
        assert_eq!(l.cell, (266, 154));
        assert_eq!(
            (l.row_gap, l.pad, l.max_cols),
            (G.row_gap, G.pad, G.max_cols)
        );
        let p = SwitcherLayout::thumbnails(21, 1, Rect::new(0, 0, 3440, 1400), l);
        assert_eq!(p.rect.width, 16 + 7 * 266);
        assert_eq!(p.rect.height, 45 + 3 * 154 + 2 * 8 + 8);
        let h = G.sized(Size::Huge);
        assert_eq!(h.picture, Rect::new(11, 8, 366, 207));
        assert_eq!(h.cell, (388, 223));
        let p = SwitcherLayout::thumbnails(21, 1, Rect::new(0, 0, 3440, 1400), h);
        assert_eq!((p.cells.len(), p.rect.width), (21, 16 + 7 * 388));
        let p = SwitcherLayout::thumbnails(21, 1, Rect::new(0, 0, 1920, 1040), h);
        assert_eq!((p.cells.len(), p.rect.width), (12, 16 + 4 * 388));
    }

    #[test]
    fn scaled_thumbnails_double() {
        let l = SwitcherLayout::thumbnails(3, 1, Rect::new(0, 0, 1920, 1040), G);
        let s = l.scaled(2);
        assert_eq!(s.rect, l.rect.scaled(2));
        assert_eq!(s.cells[2], l.cells[2].scaled(2));
        assert_eq!(s.wells[2], l.wells[2].scaled(2));
        assert_eq!(s.scale, 2);
        assert_eq!(
            s.canvas(),
            Rect::new(0, 0, s.rect.width, s.rect.height),
            "Classic has no shadow"
        );
    }

    #[test]
    fn hit_finds_cells_not_gaps_or_the_title() {
        let l = SwitcherLayout::thumbnails(9, 1, Rect::new(0, 0, 1920, 1040), G);
        assert_eq!(hit(&l, 10, 50), Some(0));
        assert_eq!(hit(&l, 152 + 3, 50), Some(1));
        assert_eq!(hit(&l, 10, 20), None, "title band");
        assert_eq!(hit(&l, 10, 45 + 85 + 2), None, "row gap");
        assert_eq!(hit(&l, 8 + 144 + 1, 138 + 10), Some(8));
        assert_eq!(
            hit(&l, 8 + 2 * 144 + 1, 138 + 10),
            None,
            "past the last cell"
        );
    }

    #[test]
    fn the_shadow_hits_nothing() {
        let l = SwitcherLayout::thumbnails(
            3,
            0,
            Rect::new(0, 0, 1920, 1040),
            crate::glass::switcher::GRID,
        );
        assert_eq!(hit(&l, -5, 50), None);
        assert_eq!(hit(&l, 10, 50), Some(0));
        assert_eq!((l.canvas().x, l.canvas().y), (-13, -12));
        assert_eq!(
            l.input_area(),
            Rect::new(13, 12, l.rect.width, l.rect.height)
        );
        let c = SwitcherLayout::compute(3, 0, Rect::new(0, 0, 1920, 1040), false, TextUnits::ONE);
        assert_eq!(c.input_area(), Rect::new(0, 0, c.rect.width, c.rect.height));
    }

    #[test]
    fn hit_counts_from_the_shown_page() {
        let l = SwitcherLayout::thumbnails(30, 25, Rect::new(0, 0, 1920, 1040), G);
        assert_eq!(l.first, 21);
        assert_eq!(hit(&l, 10, 50), Some(21));
    }

    #[test]
    fn badge_sits_on_the_fitted_picture() {
        let pic = Rect::new(19, 53, 122, 70);
        assert_eq!(badge(&G, pic, 32, 1), (19 + 122 + 3 - 32, 53 + 70 + 3 - 32));
        assert_eq!(
            badge(&G, pic.scaled(2), 64, 2),
            ((19 + 122 + 3) * 2 - 64, (53 + 70 + 3) * 2 - 64)
        );
    }

    #[test]
    fn order_puts_the_active_entry_first_then_dialogs_then_windows() {
        let w = ["foot", "notepad", "explorer"];
        let d = ["Reprise Settings", "Run"];
        assert_eq!(
            order(&w, &d, true, None),
            ["Reprise Settings", "Run", "foot", "notepad", "explorer"]
        );
        assert_eq!(
            order(&w, &d, false, None),
            ["foot", "Reprise Settings", "Run", "notepad", "explorer"]
        );
        assert_eq!(order(&[], &d, false, None), ["Reprise Settings", "Run"]);
    }

    #[test]
    fn start_skips_the_entry_with_the_keyboard_and_not_the_desktop() {
        assert_eq!(start(3, true, false), Some(1));
        assert_eq!(start(1, true, false), None);
        assert_eq!(start(3, false, false), Some(0));
        assert_eq!(start(1, false, false), Some(0));
        assert_eq!(start(0, false, false), None);
    }

    #[test]
    fn step_wraps_forward_and_back() {
        assert_eq!(step(1, 3, false), 2);
        assert_eq!(step(2, 3, false), 0);
        assert_eq!(step(0, 3, true), 2);
    }

    #[test]
    fn step_with_empty_list_stays_zero() {
        assert_eq!(step(0, 0, false), 0);
        assert_eq!(step(0, 0, true), 0);
    }

    const A: Rect = Rect::new(0, 0, 43, 43);
    const B: Rect = Rect::new(43, 0, 43, 43);
    const C: Rect = Rect::new(86, 43, 43, 43);

    fn ms(t: Instant, n: u64) -> Instant {
        t + std::time::Duration::from_millis(n)
    }

    #[test]
    fn the_selection_box_glides_from_the_cell_it_left_to_the_selected_one() {
        let t = Instant::now();
        let g = Glide::start(None, A, 'a', t);
        assert_eq!(g.rect(B, 1, t), A, "starts on the cell it left");
        assert_eq!(
            g.rect(B, 1, ms(t, 40)),
            Rect::new(32, 0, 43, 43),
            "three quarters of the way midway, easing out"
        );
        assert_eq!(
            g.rect(B, 2, ms(t, 40)),
            Rect::new(65, 0, 86, 86),
            "at scale 2 in device pixels"
        );
        assert!(!g.settled(ms(t, 79)));
        assert_eq!(g.rect(B, 1, ms(t, 80)), B, "ends on the selected cell");
        assert!(g.settled(ms(t, 80)));
    }

    #[test]
    fn a_step_mid_glide_glides_on_from_where_the_box_is_drawn() {
        let t = Instant::now();
        let first = Glide::start(None, A, 'a', t);
        let drawn = first.rect(B, 1, ms(t, 40));
        let g = Glide::start(Some(first), B, 'b', ms(t, 40));
        assert_eq!(g.rect(C, 1, ms(t, 40)), drawn, "no jump");
        assert_eq!(
            g.rect(C, 1, ms(t, 120)),
            C,
            "a whole glide on to the new cell"
        );
        let settled = Glide::start(Some(first), B, 'b', ms(t, 200));
        assert_eq!(
            settled.rect(C, 1, ms(t, 200)),
            B,
            "a settled glide starts afresh"
        );
    }

    #[test]
    fn the_title_cross_fades_and_a_step_keeps_the_title_showing_more() {
        let t = Instant::now();
        let g = Glide::start(None, A, 'a', t);
        assert_eq!(
            (g.was(), g.title_level(t)),
            ('a', 0.0),
            "the old title alone"
        );
        assert_eq!(g.title_level(ms(t, 40)), 0.75);
        assert_eq!(g.title_level(ms(t, 80)), 1.0, "the new title alone");
        // Mostly the new title: it stays as the outgoing one, at the level it showed.
        let late = Glide::start(Some(g), B, 'b', ms(t, 40));
        assert_eq!(late.was(), 'b');
        assert!((late.title_level(ms(t, 40)) - 0.25).abs() < 1e-6);
        // Mostly the old title: it goes on fading out, and the new one takes the other's level.
        let early = Glide::start(Some(g), B, 'b', ms(t, 10));
        let shown = g.title_level(ms(t, 10));
        assert!(shown < 0.5);
        assert_eq!((early.was(), early.title_level(ms(t, 10))), ('a', shown));
    }
}
