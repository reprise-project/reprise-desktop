//! The icon view: the desktop grid of 75 px cells (grown with the text size, [`Cell::grown`]),
//! each an icon over a wrapped label, with selection, shortcut arrow, in-place rename box and
//! arrow-key rules, and the list a reader hears. Pure drawing and geometry; the host decides
//! what the icons stand for.

use std::borrow::Cow;
use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use crate::access::accesskit::{Action, NodeId, Role};
use crate::access::{self, Tree};
use crate::icon;
use crate::look::widgets::item;
use crate::pointer::Axis;
use crate::raster::{Canvas, Rect};
use crate::text::{Align, CaretBar, TextRenderer, highlight_by};
use crate::textedit::{Caret, Preedit, TextEdit, TextSpot};
use crate::theme::{Color, TextUnits, Theme};

/// Grid cell edge, the icon's inset from its cell's top edge, and icon size, in logical px.
pub const CELL: i32 = 75;
pub const ICON_TOP: i32 = 2;
pub const ICON_PX: i32 = 32;
/// An unselected wallpaper label's shadow offset, down and right, in logical px.
pub const LABEL_SHADOW: i32 = 1;

/// What a cell's label is drawn over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ground {
    /// The wallpaper: `desktop_text` over a [`LABEL_SHADOW`] shadow, so it reads on any picture.
    Wallpaper,
    /// A folder view's `window`: `window_text`, no shadow.
    Window,
}

/// A grid cell, `icon` the edge of the icon drawn in it, all in logical px.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub w: i32,
    pub h: i32,
    pub icon: i32,
    /// The least room a label line cut short leaves between its text and the next cell's; a
    /// whole line may come within [`LABEL_GAP`].
    pub cut_gap: i32,
}

const LABEL_GAP: i32 = 4;
/// [`Cell::cut_gap`] in a folder view, at every text size.
const FOLDER_CUT_GAP: i32 = 8;

impl Cell {
    pub const fn square(n: i32) -> Cell {
        Cell {
            w: n,
            h: n,
            icon: ICON_PX,
            cut_gap: LABEL_GAP,
        }
    }

    /// The desktop's cell with the label's room grown by `u`; the icon keeps its size and place.
    pub fn grown(u: TextUnits) -> Cell {
        Cell {
            w: u.len(CELL),
            h: LABEL_TOP + u.len(CELL - LABEL_TOP),
            icon: ICON_PX,
            cut_gap: LABEL_GAP,
        }
    }

    /// A folder view's Icons cell at text `u`: [`Cell::grown`] with its icon grown too
    /// ([`grid_icon_px`]), the label below it.
    pub fn folder(u: TextUnits) -> Cell {
        let icon = grid_icon_px(u);
        Cell {
            h: Cell::grown(u).h + icon - ICON_PX,
            icon,
            cut_gap: FOLDER_CUT_GAP,
            ..Cell::grown(u)
        }
    }

    /// The label's top, 4 px under the icon.
    pub fn label_top(self) -> i32 {
        ICON_TOP + self.icon + 4
    }
}

/// A folder view's Icons and Thumbnails icon at text `u`, the size a host fetches it at: grown
/// with the text as far as the cell widens ([`TextUnits::icon_within`]).
pub fn grid_icon_px(u: TextUnits) -> i32 {
    u.icon_within(ICON_PX, u.len(CELL) - CELL)
}

const LABEL_TOP: i32 = ICON_TOP + ICON_PX + 4;

pub fn rows_per_column(cell: Cell, area: Rect) -> usize {
    (area.height / cell.h).max(1) as usize
}

pub fn columns(cell: Cell, area: Rect) -> usize {
    (area.width / cell.w).max(1) as usize
}

pub fn cell_rect(cell: Cell, area: Rect, col: i32, row: i32) -> Rect {
    Rect::new(area.x + col * cell.w, area.y + row * cell.h, cell.w, cell.h)
}

pub fn cell_at(cell: Cell, area: Rect, x: i32, y: i32) -> (i32, i32) {
    let col = ((x - area.x) / cell.w).clamp(0, columns(cell, area) as i32 - 1);
    let row = ((y - area.y) / cell.h).clamp(0, rows_per_column(cell, area) as i32 - 1);
    (col, row)
}

/// Whether `r`, a rect of [`cell_rect`], is a cell of the grid: not one past its end, though it may
/// begin in the strip beside the last whole column.
pub fn in_grid(cell: Cell, area: Rect, r: Rect) -> bool {
    area.contains(r.x, r.y) && (r.x - area.x) / cell.w < columns(cell, area) as i32
}

fn has_cell(cell: Cell, area: Rect, (c, r): (i32, i32)) -> bool {
    (0..columns(cell, area) as i32).contains(&c)
        && (0..rows_per_column(cell, area) as i32).contains(&r)
}

/// The cell a desktop widget saved at `saved`, a cell of the 100% grid, takes in a grid of
/// `cell`s: the one holding the saved cell's centre, so a widget keeps its place on the screen
/// when the grid grows with the text size. Icons save their column and row instead
/// ([`convert_saved`] reads the 100% cells older builds saved for them).
pub fn from_saved(cell: Cell, (c, r): (i32, i32)) -> (i32, i32) {
    (
        (c * CELL + CELL / 2).div_euclid(cell.w),
        (r * CELL + CELL / 2).div_euclid(cell.h),
    )
}

/// The 100% cell to save for a desktop widget at `at` in a grid of `cell`s: the one holding its
/// centre, which [`from_saved`] maps back to `at`.
pub fn to_saved(cell: Cell, (c, r): (i32, i32)) -> (i32, i32) {
    (
        (c * cell.w + cell.w / 2).div_euclid(CELL),
        (r * cell.h + cell.h / 2).div_euclid(CELL),
    )
}

/// The icons `names` in a grid of `cell`s over `area`: each at its saved column and row, whatever
/// the cell size. One whose cell an earlier icon took goes to the free cell nearest it once the
/// others have theirs, so none moves for it. The rest, those saved past the grid's end or under
/// `blocked` (a widget), and those a full grid leaves over flow into the free cells down the
/// columns, then past the grid's end. So a packed column stays packed across a text size change,
/// and a saved cell the grid lacks or a widget covers comes back once it is free.
pub fn layout_free(
    cell: Cell,
    area: Rect,
    names: &[&str],
    positions: &std::collections::BTreeMap<String, (i32, i32)>,
    blocked: &std::collections::HashSet<(i32, i32)>,
) -> Vec<Rect> {
    let rows = rows_per_column(cell, area) as i32;
    let mut taken = blocked.clone();
    let mut cells = vec![None; names.len()];
    let mut doubled = Vec::new();
    for (i, n) in names.iter().enumerate() {
        match positions.get(*n) {
            Some(&at) if !has_cell(cell, area, at) || blocked.contains(&at) => {}
            Some(&at) if taken.insert(at) => cells[i] = Some(at),
            Some(&at) => doubled.push((i, at)),
            None => {}
        }
    }
    for (i, at) in doubled {
        let near = free_cell_near(cell, area, &taken, at);
        cells[i] = taken.insert(near).then_some(near);
    }
    let mut next = 0;
    for c in cells.iter_mut().filter(|c| c.is_none()) {
        let mut free = (next / rows, next % rows);
        while taken.contains(&free) {
            next += 1;
            free = (next / rows, next % rows);
        }
        taken.insert(free);
        *c = Some(free);
        next += 1;
    }
    cells
        .into_iter()
        .map(|c| {
            let (col, row) = c.unwrap_or((0, 0));
            cell_rect(cell, area, col, row)
        })
        .collect()
}

/// Turn `positions`, an older build's saved 100% cells, into the cells the icons `names` showed in
/// at a grid of `cell`s over `area` round `blocked`: each through [`from_saved`], or the free cell
/// nearest that when an earlier icon, itself moved or not, has it. A cell the grid lacks or
/// `blocked` covers, and that of an icon a full grid leaves over, stays as mapped, to come back
/// when it is free.
pub fn convert_saved(
    cell: Cell,
    area: Rect,
    names: &[&str],
    positions: &mut std::collections::BTreeMap<String, (i32, i32)>,
    blocked: &std::collections::HashSet<(i32, i32)>,
) {
    for c in positions.values_mut() {
        *c = from_saved(cell, *c);
    }
    let mut taken = blocked.clone();
    for name in names {
        if let Some(c) = positions.get_mut(*name)
            && has_cell(cell, area, *c)
            && !blocked.contains(c)
        {
            let near = free_cell_near(cell, area, &taken, *c);
            if taken.insert(near) {
                *c = near;
            }
        }
    }
}

/// Save in `positions` the cell each of `names` without one took in `cells` (laid out by
/// [`layout_free`]), so icons already shown stay put when another arrives. An icon flowed past
/// the grid's end keeps flowing. While an icon saved in a cell the 100% grid has but this one
/// lacks flows (the text size grew the cells), none is saved: a cell taken then would strand the
/// icon once the others go back to theirs. One saved past even the 100% grid (a smaller screen,
/// the taskbar on a side) holds nothing back. True when any was saved.
pub fn pin_flowed(
    cell: Cell,
    area: Rect,
    names: &[&str],
    cells: &[Rect],
    positions: &mut std::collections::BTreeMap<String, (i32, i32)>,
) -> bool {
    let flowing = (names.iter())
        .filter_map(|n| positions.get(*n))
        .any(|&at| has_cell(Cell::square(CELL), area, at) && !has_cell(cell, area, at));
    if flowing {
        return false;
    }
    let mut pinned = false;
    for (name, r) in names.iter().zip(cells) {
        if !positions.contains_key(*name) && in_grid(cell, area, *r) {
            let at = cell_at(cell, area, r.x, r.y);
            positions.insert(name.to_string(), at);
            pinned = true;
        }
    }
    pinned
}

pub fn free_cell_near(
    cell: Cell,
    area: Rect,
    taken: &std::collections::HashSet<(i32, i32)>,
    want: (i32, i32),
) -> (i32, i32) {
    let (cols, rows) = (
        columns(cell, area) as i32,
        rows_per_column(cell, area) as i32,
    );
    let total = cols * rows;
    let start = want.0.clamp(0, cols - 1) * rows + want.1.clamp(0, rows - 1);
    (0..total)
        .map(|k| {
            let i = (start + k).rem_euclid(total);
            (i / rows, i % rows)
        })
        .find(|c| !taken.contains(c))
        .unwrap_or(want)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconMove {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
}

/// The icon `dir` selects from `current` among icons laid out at `cells`: the
/// nearest (earlier on a tie) inside a 90-degree cone in that direction; nothing
/// in the cone keeps the selection. Home/End pick first/last; Page Up/Down are
/// [`move_page`] over a page as tall as every row. With nothing selected the first
/// icon (last for Up/Left/End/PageUp). None only when there are no icons.
pub fn move_selection(current: Option<usize>, cells: &[Rect], dir: IconMove) -> Option<usize> {
    let count = cells.len();
    if count == 0 {
        return None;
    }
    if let IconMove::PageUp | IconMove::PageDown = dir {
        return move_page(
            current,
            cells,
            dir == IconMove::PageDown,
            i32::MAX,
            Axis::Vertical,
        );
    }
    let Some((i, &from)) = current.and_then(|i| Some((i, cells.get(i)?))) else {
        return Some(match dir {
            IconMove::Up | IconMove::Left | IconMove::End => count - 1,
            _ => 0,
        });
    };
    let ahead = |c: &Rect| -> Option<i64> {
        let (dx, dy) = ((c.x - from.x) as i64, (c.y - from.y) as i64);
        let (forward, lateral) = match dir {
            IconMove::Right => (dx, dy),
            IconMove::Left => (-dx, dy),
            IconMove::Down => (dy, dx),
            IconMove::Up => (-dy, dx),
            IconMove::Home | IconMove::End | IconMove::PageUp | IconMove::PageDown => {
                unreachable!()
            }
        };
        (forward > 0 && lateral.abs() <= forward).then_some(dx * dx + dy * dy)
    };
    match dir {
        IconMove::Home => Some(0),
        IconMove::End => Some(count - 1),
        _ => cells
            .iter()
            .enumerate()
            .filter_map(|(j, c)| ahead(c).map(|d| (d, j)))
            .min()
            .map(|(_, j)| j)
            .or(Some(i)),
    }
}

/// The icon Page Down (`forward`) or Page Up selects from `current` among `cells` in a view
/// `page` px long on `axis`: rows run down `Vertical`, List's columns across `Horizontal`.
/// It keeps the column and moves as many rows as fit whole in `page` (at least one), stopping
/// at the column's end; a column that ends before the row it reaches takes that row's nearest
/// cell. On the last row Page Down takes its last icon, on the first row Page Up its first.
/// With nothing selected the first icon (last for Page Up). None only when there are no icons.
pub fn move_page(
    current: Option<usize>,
    cells: &[Rect],
    forward: bool,
    page: i32,
    axis: Axis,
) -> Option<usize> {
    let count = cells.len();
    if count == 0 {
        return None;
    }
    let Some(&from) = current.and_then(|i| cells.get(i)) else {
        return Some(if forward { 0 } else { count - 1 });
    };
    let span = |r: &Rect| -> (i64, i64) {
        match axis {
            Axis::Vertical => (r.y as i64, r.bottom() as i64),
            Axis::Horizontal => (r.x as i64, r.right() as i64),
        }
    };
    let across = |r: &Rect| match axis {
        Axis::Vertical => r.x,
        Axis::Horizontal => r.y,
    };
    let mut rows = std::collections::BTreeMap::<i64, i64>::new();
    for c in cells {
        let (start, end) = span(c);
        let e = rows.entry(start).or_insert(end);
        *e = (*e).max(end);
    }
    let rows: Vec<(i64, i64)> = rows.into_iter().collect();
    let k = rows.partition_point(|r| r.0 < span(&from).0);
    let row_of = |start: i64| {
        cells
            .iter()
            .enumerate()
            .filter(move |(_, c)| span(c).0 == start)
    };
    let page = page as i64;
    let far = if forward {
        let ahead = &rows[k + 1..];
        let Some(&(first, _)) = ahead.first() else {
            return row_of(rows[k].0)
                .max_by_key(|(j, c)| (across(c), *j))
                .map(|(j, _)| j);
        };
        k + ahead
            .iter()
            .take_while(|r| r.1 - first <= page)
            .count()
            .max(1)
    } else {
        let behind = &rows[..k];
        let Some(&(_, end)) = behind.last() else {
            return row_of(rows[k].0)
                .min_by_key(|(j, c)| (across(c), *j))
                .map(|(j, _)| j);
        };
        k - behind
            .iter()
            .rev()
            .take_while(|r| end - r.0 <= page)
            .count()
            .max(1)
    };
    let (lo, hi) = (rows[far.min(k)].0, rows[far.max(k)].0);
    let column = cells
        .iter()
        .enumerate()
        .filter(|(_, c)| across(c) == across(&from) && span(c).0 != rows[k].0)
        .filter(|(_, c)| (lo..=hi).contains(&span(c).0))
        .map(|(j, c)| ((span(c).0 - rows[k].0).abs(), j))
        .max();
    column.map(|(_, j)| j).or_else(|| {
        row_of(rows[far].0)
            .min_by_key(|(j, c)| ((across(c) - across(&from)).abs(), *j))
            .map(|(j, _)| j)
    })
}

/// [`move_selection`] over icons at free cells, as on the desktop: Home and End pick the first
/// and last icon down the columns, left to right, wherever they sit in `cells`.
pub fn move_free_selection(current: Option<usize>, cells: &[Rect], dir: IconMove) -> Option<usize> {
    let place = |(_, c): &(usize, &Rect)| (c.x, c.y);
    match dir {
        IconMove::Home => cells.iter().enumerate().min_by_key(place).map(|(i, _)| i),
        IconMove::End => cells.iter().enumerate().max_by_key(place).map(|(i, _)| i),
        _ => move_selection(current, cells, dir),
    }
}

/// The icons at free `cells` read down the columns, left to right: the order Home and End
/// ([`move_free_selection`]) and type-ahead go by.
pub fn free_order(cells: &[Rect]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..cells.len()).collect();
    order.sort_by_key(|&i| (cells[i].x, cells[i].y));
    order
}

pub fn shortcut_overlay(scale: i32) -> Canvas {
    let s = scale.max(1);
    let mut c = Canvas::new(11 * s as u32, 11 * s as u32);
    crate::art::icons::SHORTCUT.paint(&mut c, 0, 0, s);
    c
}

pub fn draw_shortcut_arrow(c: &mut Canvas, x: i32, bottom: i32, s: i32) {
    let ov = shortcut_overlay(s);
    c.blit_over(x, bottom - ov.height as i32, &ov);
}

pub fn with_shortcut_arrow(mut icon: Canvas) -> Canvas {
    let h = icon.height as i32;
    draw_shortcut_arrow(&mut icon, 0, h, 1);
    icon
}

pub fn layout(cell: Cell, area: Rect, count: usize) -> Vec<Rect> {
    let rows = rows_per_column(cell, area);
    (0..count)
        .map(|i| cell_rect(cell, area, (i / rows) as i32, (i % rows) as i32))
        .collect()
}

/// [`layout`] down the columns, stepping over the `blocked` cells.
pub fn layout_around(
    cell: Cell,
    area: Rect,
    count: usize,
    blocked: &std::collections::HashSet<(i32, i32)>,
) -> Vec<Rect> {
    let rows = rows_per_column(cell, area) as i32;
    (0..)
        .map(|i| (i / rows, i % rows))
        .filter(|c| !blocked.contains(c))
        .take(count)
        .map(|(col, row)| cell_rect(cell, area, col, row))
        .collect()
}

/// `name` as at most two label lines inside `max_w`, the second ellipsized, broken as
/// [`wrap_edit`] breaks; a control character shows as U+FFFD, and spaces alone are no line.
/// A first word too wide for the line breaks inside it ([`word_break`]) and goes on on the
/// second line.
pub fn wrap_label(text: &TextRenderer, name: &str, max_w: i32, size_px: u32) -> Vec<String> {
    wrap_label_within(text, name, max_w, max_w, size_px, false)
}

/// [`wrap_label`] for a file name: the last line is cut in its middle
/// ([`TextRenderer::ellipsize_name`]), so names that differ at their end stay told apart.
pub fn wrap_file_name(text: &TextRenderer, name: &str, max_w: i32, size_px: u32) -> Vec<String> {
    wrap_label_within(text, name, max_w, max_w, size_px, true)
}

/// [`wrap_label`] with a line it cuts short ellipsized inside `cut_w` instead, the last line in
/// its middle when `file`.
fn wrap_label_within(
    text: &TextRenderer,
    name: &str,
    max_w: i32,
    cut_w: i32,
    size_px: u32,
    file: bool,
) -> Vec<String> {
    if name.trim().is_empty() {
        return Vec::new();
    }
    let shown = label_text(name);
    let text = text.lang_of(&shown);
    let words: Vec<&str> = shown.split(' ').collect();
    let mut end = 1;
    while end < words.len() && text.measure(&words[..=end].join(" "), false, size_px) <= max_w {
        end += 1;
    }
    let first = words[..end].join(" ");
    let rest = (end < words.len()).then(|| &shown[first.len() + 1..]);
    let broken = (text.cuts(&first, max_w, false, size_px))
        .then(|| word_break(text, words[0], max_w, size_px))
        .flatten();
    let (first, rest) = match broken {
        Some(at) => (words[0][..at].to_string(), Some(&shown[at..])),
        None => (first, rest),
    };
    let fit = |s: &str, last: bool| {
        let w = if text.cuts(s, max_w, false, size_px) {
            cut_w
        } else {
            max_w
        };
        match file && last {
            true => String::from(text.ellipsize_name(s, w, false, size_px)),
            false => String::from(text.ellipsize(s, w, false, size_px)),
        }
    };
    let mut lines = vec![fit(&first, rest.is_none())];
    lines.extend(rest.map(|r| fit(r, true)));
    lines
}

/// Where a `word` wider than `max_w` breaks: after its last "-", "." or "_" that fits, else
/// after its last character that fits. None when not even its first character fits.
fn word_break(text: &TextRenderer, word: &str, max_w: i32, size_px: u32) -> Option<usize> {
    let ends: Vec<usize> = (word.grapheme_indices(true))
        .map(|(i, g)| i + g.len())
        .collect();
    let fits = ends.partition_point(|&e| text.measure(&word[..e], false, size_px) <= max_w);
    let ends = &ends[..fits];
    let mark = (ends.iter().rev()).find(|&&e| e > 1 && word[..e].ends_with(['-', '.', '_']));
    mark.or(ends.last()).copied()
}

/// `name` as [`wrap_label`] draws it whole: a control character shows as U+FFFD.
fn label_text(name: &str) -> String {
    (name.chars())
        .map(|c| if c.is_control() { '\u{fffd}' } else { c })
        .collect()
}

/// Whether [`wrap_label`]'s `lines` for `name` cut it short. A control character it marks or a
/// name of spaces alone is no cut. A break at a space drops the space, one inside a word nothing.
pub fn label_cut(name: &str, lines: &[String]) -> bool {
    let shown = label_text(name);
    !name.trim().is_empty() && lines.join(" ") != shown && lines.concat() != shown
}

/// Word-wrap `name` for the rename box: the byte range of each line, nothing cut
/// short, a too-wide word on its own line. Lines break at a single space, which
/// belongs to neither line. Empty text is one empty line.
pub fn wrap_edit(text: &TextRenderer, name: &str, max_w: i32, size_px: u32) -> Vec<Range<usize>> {
    let text = text.lang_of(name);
    let mut lines = Vec::new();
    let (mut start, mut end) = (0, 0);
    let word_ends = name.match_indices(' ').map(|(i, _)| i).chain([name.len()]);
    for word_end in word_ends {
        if end > start && text.measure(&name[start..word_end], false, size_px) > max_w {
            lines.push(start..end);
            start = end + 1;
        }
        end = word_end;
    }
    lines.push(start..end);
    lines
}

pub struct EditLayout {
    pub rect: Rect,
    /// How far apart the lines are: at least far enough that the font's descenders clear the
    /// next line's highlight.
    pub step: i32,
    pub lines: Vec<EditLine>,
}

pub struct EditLine {
    pub text: String,
    pub start: usize,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub run: i32,
    /// The paragraph direction of the whole name when it holds right-to-left text: every line
    /// lays out as part of it.
    pub rtl: Option<bool>,
    /// The language of the whole name's CJK, which every line draws in.
    pub(crate) lang: Option<crate::fontfallback::Lang>,
}

impl EditLine {
    /// `text` laying this line out in its name's paragraph direction and language.
    pub fn laid<'t>(&self, text: &'t TextRenderer) -> &'t TextRenderer {
        (self.rtl.map_or(text, |rtl| text.paragraph(rtl))).pinned(self.lang)
    }

    pub fn at(&self, text: &TextRenderer, font: u32, b: usize) -> i32 {
        let end = self.start + self.text.len();
        if b > end {
            self.x + self.run
        } else {
            let i = self.text.floor_char_boundary(b - self.start);
            self.x + self.laid(text).pen_at(&self.text, i, false, font)
        }
    }

    /// [`EditLine::at`] in device px on a canvas at scale `s`, where the glyph after it draws.
    pub fn device_at(&self, text: &TextRenderer, font: u32, b: usize, s: i32) -> i32 {
        let end = self.start + self.text.len();
        if b > end {
            s * (self.x + self.run)
        } else {
            let i = self.text.floor_char_boundary(b - self.start);
            self.laid(text)
                .caret_x(&self.text, i, self.x, false, font, s)
        }
    }
}

/// The letters whose ink sets how far below its baseline a rename line reaches.
const DESCENDERS: &str = "gjpqy";

/// The pen a label or rename line draws its `font` px text in is this tall at scale `s` and text
/// units `u`; the text's line is centred in it.
fn line_h(font: u32, s: i32, u: TextUnits) -> i32 {
    font as i32 + u.len(3) * s
}

/// How much narrower than its cell a rename box wraps its text.
pub(crate) const EDIT_WRAP_INSET: i32 = 8;
/// How much wider than its widest line a rename box is.
pub(crate) const EDIT_BOX_PAD: i32 = 12;

/// The rename box for `edit` in `cell` at `theme.scale`, under its icon: text wrapped and
/// centred in a white box with a 1 px border, never narrower than 30 px.
pub fn edit_layout(theme: &Theme, text: &TextRenderer, edit: &TextEdit, cell: Cell) -> EditLayout {
    let s = theme.scale.max(1);
    edit_layout_at(s, 1, theme.fonts.size_px, theme.text, text, edit, cell)
}

/// [`edit_layout`] at scale `s`, for a canvas at scale `dev`, with `font` px text at text units
/// `u`.
pub fn edit_layout_at(
    s: i32,
    dev: i32,
    font: u32,
    u: TextUnits,
    text: &TextRenderer,
    edit: &TextEdit,
    cell: Cell,
) -> EditLayout {
    let text = text.lang_of(edit.text());
    let size = cell.w * s;
    let step = (font as i32 + 2 * s).max(edit_ink_bottom(s, font, u, text, edit.text()));
    let ranges = wrap_edit(text, edit.text(), size - EDIT_WRAP_INSET * s, font);
    let widths: Vec<i32> = ranges
        .iter()
        .map(|r| text.measure(&edit.text()[r.clone()], false, font))
        .collect();
    let widest = widths.iter().copied().max().unwrap_or(0);
    let rect_x = (size + 2 * s - widest) / 2 - 2 * s;
    // The box reaches up past the first line's top until an accented capital's mark stays
    // inside the border.
    let pen = Rect::new(0, 0, 0, line_h(font, s, u));
    let dev = dev.max(1);
    let above = text.tall_ink_above(pen, edit.text(), false, font, dev);
    let rise = ((above + dev - 1) / dev - s).max(0);
    let rect = Rect::new(
        rect_x - 3 * s,
        (cell.label_top() - 1) * s - rise,
        (widest + EDIT_BOX_PAD * s).max(30 * s),
        ranges.len() as i32 * step + 4 * s + rise,
    );
    let space = text.measure(" ", false, font);
    let rtl = crate::text::has_rtl(edit.text()).then(|| crate::text::rtl_paragraph(edit.text()));
    let mut lines = Vec::new();
    for (i, r) in ranges.into_iter().enumerate() {
        let last = i + 1 == widths.len();
        let run = widths[i] + if last { 0 } else { space };
        lines.push(EditLine {
            start: r.start,
            text: edit.text()[r].to_string(),
            x: rect.x + s + (rect.width - 2 * s - run) / 2,
            y: rect.y + rise + 2 * s + i as i32 * step,
            width: widths[i],
            run,
            rtl,
            lang: text.lang_for(edit.text()),
        });
    }
    EditLayout { rect, step, lines }
}

/// How far under a rename line's top its ink can reach: below the baseline `draw_edit` puts
/// its text on, the font's descenders or `name`'s own glyphs (a fallback face's marks).
fn edit_ink_bottom(s: i32, font: u32, u: TextUnits, text: &TextRenderer, name: &str) -> i32 {
    let pen = Rect::new(0, 0, 0, line_h(font, s, u));
    let baseline = text.baseline(pen, false, font).unwrap_or(font as i32);
    let below = text.ink_below(DESCENDERS, false, font);
    baseline + below.max(text.ink_below(name, false, font))
}

impl EditLayout {
    pub fn shift(&mut self, dx: i32) {
        self.moved(dx, 0);
    }

    pub fn moved(&mut self, dx: i32, dy: i32) {
        self.rect.x += dx;
        self.rect.y += dy;
        for l in &mut self.lines {
            l.x += dx;
            l.y += dy;
        }
    }

    pub fn index_at(&self, text: &TextRenderer, font: u32, x: i32, y: i32) -> usize {
        let Some(line) = self
            .lines
            .iter()
            .find(|l| y < l.y + self.step)
            .or(self.lines.last())
        else {
            return 0;
        };
        line.start + crate::textedit::index_at(line.laid(text), &line.text, x - line.x, font)
    }
}

/// What a rename box lays out and draws for `own`: with the focus, `preedit` put in at its caret
/// ([`Preedit::compose`]); the preedit's byte range in it and whether the caret bar shows.
pub fn rename_shown<'a>(
    own: &'a TextEdit,
    preedit: Option<&Preedit>,
    caret: Caret,
) -> (Cow<'a, TextEdit>, Option<Range<usize>>, bool) {
    match preedit.filter(|_| caret.focused()) {
        Some(p) => {
            let (e, run, bar_on) = p.compose(own);
            (Cow::Owned(e), Some(run), bar_on)
        }
        None => (Cow::Borrowed(own), None, true),
    }
}

/// `place` lays the box out in `c`'s device px for `own` with the preedit in it; `home` is its
/// [`TextSpot::home`]. Without the focus it hides its selection.
pub(crate) fn draw_edit(
    c: &mut Canvas,
    theme: &Theme,
    text: &TextRenderer,
    own: &TextEdit,
    caret_state: Caret,
    home: Rect,
    place: impl Fn(&TextEdit, i32) -> EditLayout,
) {
    let s = theme.scale.max(1);
    let cs = &theme.colors;
    let font = theme.fonts.size_px;
    let line_h = line_h(font, s, theme.text);
    let unfocused;
    let own = if caret_state.focused() {
        own
    } else {
        unfocused = own.unfocused();
        &*unfocused
    };
    let (edit, run, bar_on) = rename_shown(own, c.preedit(), caret_state);
    let edit = &*edit;
    let white = cs.window;
    let black = cs.window_text;
    let lay = place(edit, c.scale());
    let r = lay.rect;
    c.fill_rect(r, white);
    c.ring_t(r, black, black, s);
    let sel = edit.selection();
    let mut caret = None;
    let dev = c.scale();
    for (i, l) in lay.lines.iter().enumerate() {
        let end = l.start + l.text.len();
        let at = |b: usize| l.at(text, font, b);
        let ly = l.y;
        let pen = Rect::new(l.x, ly, l.width, line_h);
        // The line runs across the box inside its border, so its end glyphs keep their pens
        // at scale 2; the last line runs down to the border, so a glyph hanging past the
        // descenders keeps its ink.
        let h = match i + 1 == lay.lines.len() {
            true => r.bottom() - s - ly,
            false => line_h.max(lay.step),
        };
        let line_r = Rect::new(r.x + s, ly, r.width - 2 * s, h);
        // The line above has drawn its ink already, so only the first line's ink and highlight
        // may reach up past its own rows, to the border.
        let top = if i == 0 { r.y + s } else { ly };
        let ink_r = Rect::new(line_r.x, top, line_r.width, line_r.bottom() - top);
        let (a, b) = (sel.start.max(l.start), sel.end.min(end + 1));
        let ga = a.min(end);
        let glyphs = ga - l.start..b.min(end).max(ga) - l.start;
        let room = Rect::new(r.x + s, top, r.width - 2 * s, r.bottom() - s - top);
        let lt = l.laid(text);
        let boxes = |part: Range<usize>| match part.is_empty() {
            true => Vec::new(),
            false => lt.selection_boxes(&l.text, part, false, font),
        };
        let hl = |(part, x0, x1): (Range<usize>, i32, i32), h: i32| {
            let hl = Rect::new(l.x + x0, ly, x1 - x0, h);
            let base = lt.baseline(line_r, false, font);
            lt.highlight_on(hl, &l.text, part, l.x, base, ink_r, false, font, dev)
                .clear_of_ink(room)
        };
        let line_boxes = boxes(glyphs.clone());
        if a < b {
            let mut padded = line_boxes.clone();
            if b > end {
                // The line's break: a space past the line's far edge in its paragraph direction.
                let pad = l.run - l.width;
                if l.rtl == Some(true) {
                    match padded.iter_mut().find(|b| b.1 == 0) {
                        Some(left) => left.1 -= pad,
                        None => padded.push((glyphs.clone(), -pad, 0)),
                    }
                } else {
                    match padded.iter_mut().find(|b| b.2 == l.width) {
                        Some(right) => right.2 += pad,
                        None => padded.push((glyphs.clone(), l.width, l.width + pad)),
                    }
                }
            }
            let all = c.bounds();
            for bx in padded {
                hl(bx, lay.step).fill(c, all, cs.hilight);
            }
        }
        let line_hls: Vec<_> = match a < end {
            true => line_boxes.into_iter().map(|bx| hl(bx, line_h)).collect(),
            false => Vec::new(),
        };
        let line_caret = (caret.is_none() && edit.caret() <= end).then(|| {
            let bar = Rect::new(at(edit.caret()), ly, s, lay.step);
            let x = l.device_at(text, font, edit.caret(), dev);
            let hl = highlight_by(&line_hls, bar);
            (bar, CaretBar::ground_at(c, bar, x, hl, r.inset(s)))
        });
        lt.draw_in(c, pen, ink_r, ink_r, &l.text, false, black, font);
        for hl in &line_hls {
            lt.draw_in(
                c,
                pen,
                ink_r,
                hl.rect,
                &l.text,
                false,
                cs.hilight_text,
                font,
            );
            lt.draw_overhang(c, hl, ink_r, cs.hilight_text);
        }
        if let Some(run) = &run {
            let (a, b) = (run.start.max(l.start), run.end.min(end));
            if a < b {
                let base = text
                    .baseline(pen, false, font)
                    .unwrap_or(ly + line_h - 3 * s);
                for (_, x0, x1) in boxes(a - l.start..b - l.start) {
                    c.fill_rect(Rect::new(l.x + x0, base + s, x1 - x0, s), black);
                }
            }
        }
        if line_caret.is_some() {
            caret = line_caret;
        }
    }
    let empty = Rect::new(r.x + 5 * s, r.y + 2 * s, s, lay.step);
    let (bar, placed) = caret.map_or((empty, None), |(bar, placed)| (bar, Some(placed)));
    let reach = placed.as_ref().map_or(bar, CaretBar::reach);
    if caret_state.shown() && bar_on {
        match placed {
            Some(placed) => placed.draw(c, cs.hilight_text),
            None => c.invert_rect(bar),
        }
    }
    if caret_state.focused() {
        c.report_spot(TextSpot {
            home,
            ..own.spot(r, bar)
        });
        c.report_caret(reach);
    }
}

/// One desktop cell at `theme.scale`, grown with `theme.text` ([`Cell::grown`]): the icon
/// (already sized to `ICON_PX * scale`) near the top, the name below on up to two centred lines. A selected
/// cell blends the icon with `hilight`, fills the label box in `hilight` (inside a darker
/// edge under a look with [`crate::style::Style::desktop_label_edge`]) and,
/// with `mark.ring`, draws the dotted focus ring. A look with its own desktop box
/// ([`crate::style::Part::DesktopItem`]) draws that box for the whole `mark` instead.
/// `rename` draws the in-progress edit box in place of the label, with `preedit`
/// wrapped in at the caret; without the focus it hides its selection
/// ([`TextEdit::unfocused`]). A box wider than the cell returns a wider canvas
/// with the cell centred, so the caller offsets it by half the difference; a box
/// running past the cell's foot returns a taller canvas, the cell at its top.
#[allow(clippy::too_many_arguments)]
pub fn draw_cell(
    theme: &Theme,
    text: &TextRenderer,
    name: &str,
    icon: Option<&Canvas>,
    shortcut: bool,
    mark: CellMark,
    rename: Option<(&TextEdit, Caret)>,
    preedit: Option<&Preedit>,
) -> Canvas {
    let cell = Cell::grown(theme.text);
    let s = theme.scale.max(1);
    let size = cell.w * s;
    let edit_box = rename.map(|(edit, caret)| {
        let (shown, _, _) = rename_shown(edit, preedit, caret);
        edit_layout(theme, text, &shown, cell).rect
    });
    let extra = edit_box.map_or(0, |r| (-r.x).max(r.right() - size).max(0));
    let height = edit_box.map_or(0, |r| r.bottom()).max(cell.h * s);
    let mut c = Canvas::new((size + 2 * extra) as u32, height as u32);
    c.set_preedit(preedit.cloned());
    draw_cell_at(
        &mut c,
        (extra, 0),
        cell,
        theme,
        text,
        name,
        icon,
        shortcut,
        mark,
        rename,
        Ground::Wallpaper,
    );
    c
}

/// [`draw_cell`] renaming, with the edit box moved by the least that keeps it inside `room`
/// (device px from the cell's origin, [`Rect::kept_in`]). The canvas holds the cell and the box,
/// its edges on whole logical px; returns it with its origin from the cell's, in logical px.
#[allow(clippy::too_many_arguments)]
pub fn draw_cell_in(
    theme: &Theme,
    text: &TextRenderer,
    name: &str,
    icon: Option<&Canvas>,
    shortcut: bool,
    mark: CellMark,
    rename: (&TextEdit, Caret),
    preedit: Option<&Preedit>,
    room: Option<Rect>,
) -> (Canvas, (i32, i32)) {
    let cell = Cell::grown(theme.text);
    let s = theme.scale.max(1);
    let (shown, _, _) = rename_shown(rename.0, preedit, rename.1);
    let edit_box = edit_layout(theme, text, &shown, cell).rect;
    let kept = room.map_or(edit_box, |r| edit_box.kept_in(r));
    let shift = (kept.x - edit_box.x, kept.y - edit_box.y);
    let all = Rect::new(0, 0, cell.w * s, cell.h * s).union(&kept);
    let (x0, y0) = (all.x.div_euclid(s), all.y.div_euclid(s));
    let (x1, y1) = (
        (all.right() + s - 1).div_euclid(s),
        (all.bottom() + s - 1).div_euclid(s),
    );
    let mut c = Canvas::new(((x1 - x0) * s) as u32, ((y1 - y0) * s) as u32);
    c.set_preedit(preedit.cloned());
    draw_cell_with(
        &mut c,
        (-x0 * s, -y0 * s),
        cell,
        theme,
        text,
        name,
        icon,
        shortcut,
        mark,
        Some(rename),
        Ground::Wallpaper,
        shift,
    );
    (c, (x0, y0))
}

/// [`draw_cell`] into `c` at device px `pos`, in a `cell` sized in logical px.
#[allow(clippy::too_many_arguments)]
pub fn draw_cell_at(
    c: &mut Canvas,
    pos: (i32, i32),
    cell: Cell,
    theme: &Theme,
    text: &TextRenderer,
    name: &str,
    icon: Option<&Canvas>,
    shortcut: bool,
    mark: CellMark,
    rename: Option<(&TextEdit, Caret)>,
    ground: Ground,
) {
    draw_cell_with(
        c,
        pos,
        cell,
        theme,
        text,
        name,
        icon,
        shortcut,
        mark,
        rename,
        ground,
        (0, 0),
    );
}

/// [`draw_cell_at`] with the rename box moved by `shift` device px.
#[allow(clippy::too_many_arguments)]
fn draw_cell_with(
    c: &mut Canvas,
    pos: (i32, i32),
    cell: Cell,
    theme: &Theme,
    text: &TextRenderer,
    name: &str,
    icon: Option<&Canvas>,
    shortcut: bool,
    mark: CellMark,
    rename: Option<(&TextEdit, Caret)>,
    ground: Ground,
    shift: (i32, i32),
) {
    let (x0, y0) = pos;
    let s = theme.scale.max(1);
    let cs = &theme.colors;
    let size = cell.w * s;
    let icon_px = cell.icon * s;
    let fallback;
    let built_here = icon.is_none();
    let icon = match icon {
        Some(i) => i,
        None => {
            fallback = icon::fallback(theme, icon_px);
            &fallback
        }
    };
    let boxed = rename.is_none() && {
        let l = label_layout(text, name, theme.fonts.size_px, s, cell, theme.text).rect;
        let r = Rect::new(x0, y0, size, (l.bottom() + 2 * s).min(cell.h * s));
        item::draw_desktop_item(c, &theme.paint(), r, mark.mark)
    };
    let selected = (mark.mark.selected && !boxed).then_some(mark);
    let grey = matches!(ground, Ground::Window) && mark.mark.dim;
    let (fill, ink) = crate::controls::listview::sel_colors(cs, grey);
    let grounded;
    let icon = match ground {
        Ground::Window => {
            grounded = match built_here {
                true => crate::icon::on_ground_once(icon, cs.window, cs.window_text, s),
                false => crate::icon::on_ground(icon, cs.window, cs.window_text, s),
            };
            &*grounded
        }
        Ground::Wallpaper => icon,
    };
    let tinted;
    let icon = match selected {
        Some(_) if !grey => {
            tinted = tint_selected(icon, cs.hilight);
            &tinted
        }
        _ => icon,
    };
    let ix = (size - icon.width as i32 + 1) / 2;
    c.blit_over(x0 + ix, y0 + ICON_TOP * s, icon);
    if shortcut {
        draw_shortcut_arrow(c, x0 + ix, y0 + (ICON_TOP + cell.icon) * s, s);
    }

    let font = theme.fonts.size_px;
    let line_h = line_h(font, s, theme.text);

    if let Some((own, caret_state)) = rename {
        let home = Rect::new(x0, y0, size, cell.h * s);
        draw_edit(c, theme, text, own, caret_state, home, |edit, dev| {
            let (px, u) = (theme.fonts.size_px, theme.text);
            let mut lay = edit_layout_at(s, dev, px, u, text, edit, cell);
            lay.moved(x0 + shift.0, y0 + shift.1);
            lay
        });
        return;
    }

    let text = text.lang_of(name);
    let label = label_layout(text, name, font, s, cell, theme.text);
    let l = label.rect;
    let rect = Rect::new(x0 + l.x, y0 + l.y, l.width, l.height);
    let (fg, shadow) = match (selected, ground) {
        (Some(_), Ground::Wallpaper) => {
            item::fill_desktop_label(c, &theme.paint(), rect, cs.hilight);
            (cs.hilight_text, None)
        }
        (Some(_), Ground::Window) => {
            c.fill_rect(rect, fill);
            (ink, None)
        }
        (None, Ground::Wallpaper) => (cs.desktop_text, Some(label_shadow(cs.desktop_text))),
        (None, Ground::Window) => (cs.window_text, None),
    };
    for (i, line) in label.lines.iter().enumerate() {
        let r = Rect::new(
            x0 + line.x,
            rect.y + i as i32 * label.step,
            line.width,
            line_h,
        );
        let r = text.ink_box(r, &line.text, false, font, c.scale());
        if let Some(ink) = shadow {
            let off = LABEL_SHADOW * s;
            let under = Rect::new(r.x + off, r.y + off, r.width, r.height);
            c.without_lcd(|c| {
                (text.inked()).draw(c, under, &line.text, false, ink, Align::Left, font);
            });
        }
        text.draw(c, r, &line.text, false, fg, Align::Left, font);
    }
    if let Some(CellMark {
        mark: item::Mark { ring: true, .. },
        origin: (ox, oy),
    }) = selected
    {
        let dot = fill.inverted();
        let origin = (ox - x0 / s, oy - y0 / s);
        crate::classic::widgets::draw_focus_ring_screen(c, rect, s, dot, origin);
    }
}

/// What of an icon a press or a marquee band takes it by: its icon down to its label, and its
/// label's box, in logical px, for `at`, its cell rect in a grid of `cell`, and `name` drawn with
/// `px` text at text size `u`.
pub fn hit_rects(
    text: &TextRenderer,
    name: &str,
    px: u32,
    cell: Cell,
    u: TextUnits,
    at: Rect,
) -> [Rect; 2] {
    let ix = (cell.w - cell.icon + 1) / 2;
    let icon = Rect::new(
        at.x + ix,
        at.y + ICON_TOP,
        cell.icon,
        cell.label_top() - ICON_TOP,
    );
    let l = label_layout(text, name, px, 1, cell, u).rect;
    [icon, Rect::new(at.x + l.x, at.y + l.y, l.width, l.height)]
}

/// Black under a light label, white under a dark one.
fn label_shadow(ink: Color) -> Color {
    let (black, white) = (Color::rgb(0, 0, 0), Color::rgb(0xFF, 0xFF, 0xFF));
    if ink.contrast(black) >= ink.contrast(white) {
        black
    } else {
        white
    }
}

/// A `w` px wide cell's label at scale `s` and text size `u`, in the cell's coordinates: `name` wrapped to two
/// lines; `rect` is what a selection fills.
pub struct LabelLayout {
    pub rect: Rect,
    pub step: i32,
    pub lines: Vec<LabelLine>,
}

pub struct LabelLine {
    pub text: String,
    pub x: i32,
    pub width: i32,
}

pub fn label_layout(
    text: &TextRenderer,
    name: &str,
    px: u32,
    s: i32,
    cell: Cell,
    u: TextUnits,
) -> LabelLayout {
    let text = text.lang_of(name);
    let size = cell.w * s;
    let step = px as i32 + u.len(2) * s;
    let room = |gap: i32| size - gap * s;
    let lines: Vec<LabelLine> =
        wrap_label_within(text, name, room(LABEL_GAP), room(cell.cut_gap), px, false)
            .into_iter()
            .map(|l| {
                let width = text.measure(&l, false, px);
                LabelLine {
                    x: (size + 2 * s - width) / 2,
                    width,
                    text: l,
                }
            })
            .collect();
    let x0 = lines.iter().map(|l| l.x).min().unwrap_or(size / 2);
    let x1 = lines
        .iter()
        .map(|l| l.x + l.width)
        .max()
        .unwrap_or(size / 2);
    let rect = Rect::new(
        x0 - 2 * s,
        cell.label_top() * s,
        x1 - x0 + 4 * s,
        lines.len() as i32 * step + 2 * s,
    );
    LabelLayout { rect, step, lines }
}

/// How a cell is marked ([`draw_cell`]), with `origin` its logical px the dotted focus ring
/// lines up with. Without its own desktop box a look draws only the selection and its ring.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CellMark {
    pub mark: item::Mark,
    pub origin: (i32, i32),
}

impl CellMark {
    /// A selected cell, with the dotted focus ring when `ring`.
    pub fn selected(ring: bool, origin: (i32, i32)) -> Self {
        let mark = item::Mark {
            selected: true,
            ring,
            ..Default::default()
        };
        CellMark { mark, origin }
    }

    /// The cell with `mark.dim`: a selection in a window's view without the keyboard draws its
    /// label in the face colour and its icon unblended.
    pub fn dim(mut self, dim: bool) -> Self {
        self.mark.dim = dim;
        self
    }
}

pub fn tint_selected(icon: &Canvas, hilight: Color) -> Canvas {
    let mut out = icon.clone();
    for p in &mut out.pixels {
        let a = *p >> 24;
        if a == 0 {
            continue;
        }
        let mix = |c: u32, h: u8| (c + (h as u32 * a + 127) / 255) / 2;
        let r = mix((*p >> 16) & 0xFF, hilight.r);
        let g = mix((*p >> 8) & 0xFF, hilight.g);
        let b = mix(*p & 0xFF, hilight.b);
        *p = a << 24 | r << 16 | g << 8 | b;
    }
    out
}

/// The side of the drag image's square in 100% px; it grows with the text size.
pub const DRAG_IMAGE_MAX: i32 = 256;

pub const DESKTOP_DRAG_MAX: i32 = 300;

/// The part of a desktop drag's `bounds` (every dragged cell) its image
/// shows: a [`DESKTOP_DRAG_MAX`] square centred on `pointer`, moved back
/// inside `bounds` where it would stick out, on each axis where `bounds`
/// is the longer. Icons wholly outside it are left out of the image.
pub fn desktop_drag_window(bounds: Rect, pointer: (i32, i32)) -> Rect {
    let axis = |lo: i32, len: i32, at: i32| {
        if len <= DESKTOP_DRAG_MAX {
            return (lo, len);
        }
        let start = (at - DESKTOP_DRAG_MAX / 2).clamp(lo, lo + len - DESKTOP_DRAG_MAX);
        (start, DESKTOP_DRAG_MAX)
    };
    let (x, w) = axis(bounds.x, bounds.width, pointer.0);
    let (y, h) = axis(bounds.y, bounds.height, pointer.1);
    Rect::new(x, y, w, h)
}

/// The strength of the desktop's drag image at `p`, over 256: half throughout
/// when nothing was cut off; a cut image is half at `hot` and fades linearly
/// to nothing at its edges, along an ellipse.
pub fn desktop_drag_strength(
    p: (i32, i32),
    hot: (i32, i32),
    size: (i32, i32),
    clipped: bool,
) -> u32 {
    const HALF: f32 = 128.0;
    if !clipped {
        return HALF as u32;
    }
    let reach = |d: i32, at: i32, len: i32| {
        let edge = if d < 0 { at } else { len - at };
        d as f32 / edge.max(1) as f32
    };
    let (dx, dy) = (p.0 - hot.0, p.1 - hot.1);
    let (nx, ny) = (reach(dx, hot.0, size.0), reach(dy, hot.1, size.1));
    let d = (nx * nx + ny * ny).sqrt();
    (HALF * (1.0 - d)).max(0.0).round() as u32
}

pub struct Ghost<'a> {
    pub at: (i32, i32),
    pub name: &'a str,
    pub icon: Option<&'a Canvas>,
    pub shortcut: bool,
}

/// The part of a drag of `cells` its image shows: a square [`DRAG_IMAGE_MAX`] 100% px across
/// centred on `pointer`. At 100% the square cuts through the cells at its edges; at a larger text
/// size `u` it keeps only the cells it holds whole, and cuts as at 100% when it holds none.
/// Returns the indices of the cells it shows and the rect it covers; None when no cell reaches it.
pub fn drag_cut(u: TextUnits, cells: &[Rect], pointer: (i32, i32)) -> Option<(Vec<usize>, Rect)> {
    let side = u.len(DRAG_IMAGE_MAX);
    let half = side / 2;
    let window = Rect::new(pointer.0 - half, pointer.1 - half, side, side);
    let whole: Vec<usize> = (0..cells.len())
        .filter(|&i| window.intersect(&cells[i]) == cells[i])
        .collect();
    let (shown, r) = if u.is_one() || whole.is_empty() {
        let bounds = cells.iter().copied().reduce(|a, b| a.union(&b))?;
        let r = bounds.intersect(&window);
        let shown = (0..cells.len())
            .filter(|&i| !cells[i].intersect(&r).is_empty())
            .collect();
        (shown, r)
    } else {
        let r = whole.iter().map(|&i| cells[i]).reduce(|a, b| a.union(&b))?;
        (whole, r)
    };
    (!r.is_empty()).then_some((shown, r))
}

/// The image a drag of several icons carries: every icon drawn unselected in
/// a `cell` with its label for `ground`, faded 1:2, cut as [`drag_cut`] cuts.
/// Returns the image and the pointer's place in it; None when no cell reaches it.
pub fn drag_image(
    theme: &Theme,
    text: &TextRenderer,
    ghosts: &[Ghost],
    cell: Cell,
    pointer: (i32, i32),
    ground: Ground,
) -> Option<(Canvas, (i32, i32))> {
    let s = theme.scale.max(1);
    let cells: Vec<Rect> = (ghosts.iter())
        .map(|g| Rect::new(g.at.0, g.at.1, cell.w, cell.h))
        .collect();
    let (shown, r) = drag_cut(theme.text, &cells, pointer)?;
    let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
    for g in shown.into_iter().map(|i| &ghosts[i]) {
        let pos = ((g.at.0 - r.x) * s, (g.at.1 - r.y) * s);
        draw_cell_at(
            &mut c,
            pos,
            cell,
            theme,
            text,
            g.name,
            g.icon,
            g.shortcut,
            CellMark::default(),
            None,
            ground,
        );
    }
    c.fade(1, 2);
    Some((c, (pointer.0 - r.x, pointer.1 - r.y)))
}

/// An icon as a reader hears it: `key` tells it apart across updates, `label` is what its
/// `cell` shows, `kind` what it is ("File Folder", "Text Document").
pub struct AccessIcon<'a, K> {
    pub key: K,
    pub label: &'a str,
    pub kind: &'a str,
    pub cell: Rect,
}

/// The icon view's `access` part: a multi-select list named `name` over `area`, an option per
/// icon named by its label, described by its kind and marked when `selection` holds it, in the
/// order the arrows walk the grid: down each column, the columns left to right, and placed in the
/// list by that order. An option offers Focus and Click, which the host carries out as a click and
/// a double click, and ShowContextMenu. A rename in progress (`rename`: the icon's index, its
/// edit, and its box in `area`'s px, as drawn) is a text input under its option, read with `px`
/// text. Returns the node with the focus: the rename field, else the focused icon, else the list.
#[allow(clippy::too_many_arguments)]
pub fn access(
    tree: &mut Tree,
    parent: NodeId,
    area: Rect,
    name: &str,
    icons: &[AccessIcon<impl std::hash::Hash>],
    selection: &crate::selection::Selection,
    rename: Option<(usize, &TextEdit, Rect)>,
    text: &TextRenderer,
    px: u32,
) -> NodeId {
    let mut n = access::titled(Role::ListBox, area, name);
    n.set_multiselectable();
    n.set_size_of_set(icons.len());
    access::focusable(&mut n, true);
    let list = tree.push(parent, "icons", n);
    let (mut focus, mut field) = (list, None);
    let mut order: Vec<usize> = (0..icons.len()).collect();
    order.sort_by_key(|&i| (icons[i].cell.x, icons[i].cell.y));
    for (place, i) in order.into_iter().enumerate() {
        let icon = &icons[i];
        let mut o = access::titled(Role::ListBoxOption, icon.cell, icon.label);
        if !icon.kind.is_empty() {
            o.set_description(icon.kind);
        }
        o.set_position_in_set(place);
        o.set_selected(selection.is(i));
        o.add_action(Action::ShowContextMenu);
        let id = tree.push(list, &icon.key, o);
        if selection.focus == Some(i) {
            focus = id;
        }
        if let Some((_, edit, r)) = rename.filter(|(k, _, _)| *k == i) {
            field = Some(crate::classic::widgets::access_edit(
                edit, 0, false, r, true, text, px, tree, id, "rename",
            ));
        }
    }
    field.unwrap_or(focus)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::textedit::EditKey;
    use crate::theme::FontConfig;
    use std::collections::HashSet;

    #[test]
    fn free_layout_honours_positions_and_fills_the_rest_column_major() {
        use std::collections::BTreeMap;
        let area = Rect::new(0, 0, 400, 240); // 5 columns, 3 rows
        let square = Cell::square(CELL);
        let mut pos = BTreeMap::new();
        pos.insert("b".to_string(), (2, 1));
        pos.insert("c".to_string(), (2, 1)); // taken by b: the next free cell down
        pos.insert("d".to_string(), (9, 0)); // off the grid: flows
        let cells = layout_free(
            square,
            area,
            &["a", "b", "c", "d", "e"],
            &pos,
            &HashSet::new(),
        );
        assert_eq!(cells[1], cell_rect(square, area, 2, 1));
        assert_eq!(cells[2], cell_rect(square, area, 2, 2));
        assert_eq!(cells[0], cell_rect(square, area, 0, 0));
        assert_eq!(cells[3], cell_rect(square, area, 0, 1));
        assert_eq!(cells[4], cell_rect(square, area, 0, 2));
        assert_eq!(
            layout_free(square, area, &["a", "b"], &BTreeMap::new(), &HashSet::new()),
            layout(square, area, 2)
        );
        pos.clear();
        pos.insert("a".to_string(), (0, 1));
        let cells = layout_free(square, area, &["a", "b", "c"], &pos, &HashSet::new());
        assert_eq!(cells[1], cell_rect(Cell::square(CELL), area, 0, 0));
        assert_eq!(cells[2], cell_rect(Cell::square(CELL), area, 0, 2));
    }

    #[test]
    fn a_band_takes_an_icon_by_its_icon_and_label_not_its_cell() {
        let t = text();
        let u = TextUnits::default();
        let grid = Cell::grown(u);
        let at = Rect::new(0, 150, grid.w, grid.h);
        let [icon, label] = hit_rects(&t, "Recycle Bin", 11, grid, u, at);
        assert_eq!(
            icon,
            Rect::new(22, 152, ICON_PX, grid.label_top() - ICON_TOP)
        );
        assert_eq!(label.y, at.y + grid.label_top());
        assert!(label.right() <= at.right() && label.bottom() < at.bottom());
        let hits = |band: Rect| [icon, label].iter().any(|r| !r.intersect(&band).is_empty());
        let below = Rect::new(5, label.bottom(), 95, at.bottom() + 100 - label.bottom());
        assert!(
            !below.intersect(&at).is_empty(),
            "the band crosses the cell"
        );
        assert!(!hits(below), "but neither the icon nor the label");
        assert!(
            hits(Rect::new(5, label.bottom() - 1, 95, 100)),
            "a band on the label"
        );
        assert!(hits(Rect::new(30, 100, 4, 53)), "a band on the icon");
        assert!(
            !hits(Rect::new(0, 150, 10, 30)),
            "a band in the cell's corner"
        );
    }

    #[test]
    fn a_flowed_icon_keeps_its_cell_when_a_file_sorting_before_it_arrives() {
        use std::collections::BTreeMap;
        let area = Rect::new(0, 0, 4 * CELL, 3 * CELL);
        let grid = Cell::square(CELL);
        let mut positions = BTreeMap::from([("Recycle Bin".to_string(), (0, 0))]);
        let blocked = HashSet::new();
        let names = ["Recycle Bin", "later.txt", "todo.txt"];
        let cells = layout_free(grid, area, &names, &positions, &blocked);
        assert!(pin_flowed(grid, area, &names, &cells, &mut positions));
        assert!(!pin_flowed(grid, area, &names, &cells, &mut positions));
        assert_eq!(positions.get("todo.txt"), Some(&(0, 2)));

        let names = ["Recycle Bin", "fresh.txt", "later.txt", "todo.txt"];
        let after = layout_free(grid, area, &names, &positions, &blocked);
        assert_eq!(&after[0], &cells[0]);
        assert_eq!(&after[2..], &cells[1..], "later and todo stay put");
        assert_eq!(
            after[1],
            cell_rect(grid, area, 1, 0),
            "fresh takes the next free cell"
        );

        let full: Vec<String> = (0..14).map(|i| format!("f{i:02}")).collect();
        let names: Vec<&str> = full.iter().map(String::as_str).collect();
        let mut positions = BTreeMap::new();
        let cells = layout_free(grid, area, &names, &positions, &blocked);
        assert!(pin_flowed(grid, area, &names, &cells, &mut positions));
        assert_eq!(
            positions.len(),
            12,
            "the 12 cells of the grid, not the two past its end"
        );
        let again = layout_free(grid, area, &names, &positions, &blocked);
        let held: HashSet<(i32, i32)> = again[..12].iter().map(|r| (r.x, r.y)).collect();
        assert_eq!(held.len(), 12, "no two icons share a cell");
        assert!(again[12..].iter().all(|r| !area.contains(r.x, r.y)));
    }

    /// A 4x3 grid whose twelve cells all have an icon saved in them, and "b" saved over "a".
    #[test]
    fn two_icons_saved_in_one_cell_of_a_full_grid_leave_the_others_in_theirs() {
        use std::collections::BTreeMap;
        let area = Rect::new(0, 0, 4 * CELL, 3 * CELL);
        let grid = Cell::square(CELL);
        let at = |c, r| cell_rect(grid, area, c, r);
        let mut names: Vec<String> = vec!["a".into(), "b".into()];
        names.extend((1..12).map(|i| format!("f{i:02}")));
        let saved: BTreeMap<String, (i32, i32)> = (names.iter().enumerate())
            .map(|(i, n)| (n.clone(), i.saturating_sub(1) as i32))
            .map(|(n, at)| (n, (at / 3, at % 3)))
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let none = HashSet::new();
        let cells = layout_free(grid, area, &names, &saved, &none);
        let home: Vec<Rect> = (0..12).map(|i| at(i / 3, i % 3)).collect();
        assert_eq!((cells[0], &cells[2..]), (home[0], &home[1..]));
        assert!(!in_grid(grid, area, cells[1]), "b stands past the end");

        let gone = |i: usize, blocked: &HashSet<(i32, i32)>| {
            let mut left = names.clone();
            let mut saved = saved.clone();
            saved.remove(left.remove(i + 1));
            let mut cells = layout_free(grid, area, &left, &saved, blocked);
            let b = cells.remove(1);
            let mut others = home.clone();
            others.remove(i);
            assert_eq!(cells, others, "the others stay with f{i:02} gone");
            b
        };
        for i in [1, 5, 11] {
            assert_eq!(gone(i, &none), home[i], "b takes the cell left free");
        }
        let b = gone(11, &HashSet::from([(3, 2)]));
        assert!(!in_grid(grid, area, b), "a widget has the last cell");
    }

    /// The older build showed each icon after the doubled one a cell further on.
    #[test]
    fn a_full_grid_converts_to_the_cells_its_icons_showed_in_and_the_last_keeps_its_own() {
        use std::collections::BTreeMap;
        let area = Rect::new(0, 0, 4 * CELL, 3 * CELL);
        let names: Vec<String> = (0..13).map(|i| format!("f{i:02}")).collect();
        let at = |i: i32| (i / 3, i % 3);
        let mut saved: BTreeMap<String, (i32, i32)> = (names.iter().zip(0..))
            .map(|(n, i)| (n.clone(), at((i - 1).max(0))))
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        convert_saved(
            Cell::square(CELL),
            area,
            &names,
            &mut saved,
            &HashSet::new(),
        );
        let cells: Vec<(i32, i32)> = names.iter().map(|n| saved[*n]).collect();
        let showed: Vec<(i32, i32)> = (0..12).chain([11]).map(at).collect();
        assert_eq!(cells, showed);
    }

    #[test]
    fn a_file_arriving_while_the_icons_flow_keeps_flowing_and_joins_them_after() {
        use std::collections::BTreeMap;
        let small = Cell::square(CELL);
        let big = Cell::grown(TextUnits::new(22, 11));
        let area = Rect::new(0, 0, 1920, 1040);
        let none = HashSet::new();
        let rows = rows_per_column(small, area) as i32;
        let mut names: Vec<String> = (0..rows + 3).map(|i| format!("i{i:02}")).collect();
        let mut pos: BTreeMap<String, (i32, i32)> = (names.iter().enumerate())
            .map(|(i, n)| (n.clone(), (i as i32 / rows, i as i32 % rows)))
            .collect();
        names.push("new".into());
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let flowed = layout_free(big, area, &names, &pos, &none);
        assert!(!pin_flowed(big, area, &names, &flowed, &mut pos));
        assert!(!pos.contains_key("new"), "it flows with the others");

        let back = layout_free(small, area, &names, &pos, &none);
        assert!(pin_flowed(small, area, &names, &back, &mut pos));
        assert_eq!(pos.get("new"), Some(&(1, 3)), "next to the others at 100%");
    }

    #[test]
    fn an_icon_saved_past_a_smaller_screen_still_lets_a_new_file_keep_its_cell() {
        use std::collections::BTreeMap;
        let grid = Cell::square(CELL);
        let area = Rect::new(0, 0, 4 * CELL, 3 * CELL);
        let none = HashSet::new();
        let mut pos =
            BTreeMap::from([("far".to_string(), (13, 0)), ("below".to_string(), (0, -1))]);
        let names = ["below", "far", "new.pdf"];
        let cells = layout_free(grid, area, &names, &pos, &none);
        assert!(pin_flowed(grid, area, &names, &cells, &mut pos));
        assert!(pos.contains_key("new.pdf"));
        assert_eq!(pos.get("far"), Some(&(13, 0)), "kept for the bigger screen");
    }

    #[test]
    fn icons_flow_round_blocked_cells_and_one_saved_in_them_flows_too() {
        use std::collections::BTreeMap;
        let area = Rect::new(0, 0, 400, 240); // 5 columns, 3 rows
        let square = Cell::square(CELL);
        let blocked = HashSet::from([(0, 1), (0, 2), (1, 0)]);
        let at = |c, r| cell_rect(square, area, c, r);
        assert_eq!(
            layout_around(square, area, 3, &blocked),
            vec![at(0, 0), at(1, 1), at(1, 2)]
        );
        assert_eq!(
            layout_around(square, area, 2, &HashSet::new()),
            layout(square, area, 2)
        );
        let pos = BTreeMap::from([("a".to_string(), (0, 2))]);
        let cells = layout_free(square, area, &["a", "b"], &pos, &blocked);
        assert_eq!(
            cells,
            vec![at(0, 0), at(1, 1)],
            "a leaves the blocked cell for the first free one; b flows past both"
        );
    }

    #[test]
    fn the_desktop_drag_window_is_a_square_round_the_pointer_inside_the_cells() {
        let big = Rect::new(0, 0, 760, 1013);
        assert_eq!(
            desktop_drag_window(big, (341, 497)),
            Rect::new(191, 347, 300, 300)
        );
        assert_eq!(
            desktop_drag_window(big, (38, 17)),
            Rect::new(0, 0, 300, 300)
        );
        assert_eq!(
            desktop_drag_window(big, (569, 897)),
            Rect::new(419, 713, 300, 300)
        );
        assert_eq!(
            desktop_drag_window(Rect::new(0, 0, 150, 900), (37, 800)),
            Rect::new(0, 600, 150, 300)
        );
        let small = Rect::new(0, 450, 75, 150);
        assert_eq!(desktop_drag_window(small, (37, 467)), small);
    }

    #[test]
    fn a_cut_desktop_drag_image_fades_from_the_pointer_to_its_edges() {
        let (hot, size) = ((150, 150), (300, 300));
        assert_eq!(desktop_drag_strength(hot, hot, size, true), 128);
        assert_eq!(desktop_drag_strength((225, 150), hot, size, true), 64);
        assert_eq!(desktop_drag_strength((150, 75), hot, size, true), 64);
        assert_eq!(desktop_drag_strength((0, 150), hot, size, true), 0);
        assert_eq!(desktop_drag_strength((299, 299), hot, size, true), 0);
        assert_eq!(
            desktop_drag_strength((38 + 131, 17), (38, 17), size, true),
            64
        );
        assert_eq!(desktop_drag_strength((0, 0), hot, size, false), 128);
    }

    #[test]
    fn cell_at_clamps_into_the_grid_and_free_cell_near_skips_taken_ones() {
        let area = Rect::new(0, 100, 400, 300);
        assert_eq!(cell_at(Cell::square(CELL), area, 10, 110), (0, 0));
        assert_eq!(
            cell_at(Cell::square(CELL), area, CELL * 2 + 1, 100 + CELL + 1),
            (2, 1)
        );
        assert_eq!(cell_at(Cell::square(CELL), area, 9999, -50), (4, 0));
        let taken = std::collections::HashSet::from([(1, 0), (1, 1)]);
        assert_eq!(
            free_cell_near(Cell::square(CELL), area, &taken, (0, 0)),
            (0, 0)
        );
        assert_eq!(
            free_cell_near(Cell::square(CELL), area, &taken, (1, 0)),
            (1, 2)
        );
        assert_eq!(
            free_cell_near(Cell::square(CELL), area, &taken, (4, 2)),
            (4, 2)
        );
        assert_eq!(
            free_cell_near(Cell::square(CELL), area, &taken, (-1, 1)),
            (0, 1),
            "a cell off the grid starts from the nearest one on it"
        );
        assert_eq!(
            free_cell_near(Cell::square(CELL), area, &taken, (9, 1)),
            (4, 1)
        );
    }

    #[test]
    fn arrow_navigation_walks_the_column_major_grid() {
        use IconMove::*;
        let cells = layout(Cell::square(CELL), Rect::new(0, 0, 400, 2 * CELL), 5);
        let mv = |cur, dir| move_selection(cur, &cells, dir);
        assert_eq!(mv(None, Down), Some(0));
        assert_eq!(mv(None, Up), Some(4));
        assert_eq!(mv(Some(0), Down), Some(1));
        assert_eq!(mv(Some(1), Down), Some(1));
        assert_eq!(mv(Some(1), Up), Some(0));
        assert_eq!(mv(Some(0), Right), Some(2));
        assert_eq!(mv(Some(2), Left), Some(0));
        assert_eq!(mv(Some(3), Right), Some(4));
        assert_eq!(mv(Some(4), Right), Some(4));
        assert_eq!(mv(Some(2), Home), Some(0));
        assert_eq!(mv(Some(0), End), Some(4));
        assert_eq!(move_selection(None, &[], Down), None);
    }

    #[test]
    fn page_moves_keep_the_column_and_end_on_the_first_and_last_icons() {
        // Four 50x40 cells a row, 38 icons: the last row holds 36 and 37. A 130 px page shows
        // three whole rows.
        let cells: Vec<Rect> = (0..38)
            .map(|i| Rect::new((i % 4) * 50, (i / 4) * 40, 50, 40))
            .collect();
        let pg = |cur, forward| move_page(cur, &cells, forward, 130, Axis::Vertical);
        assert_eq!(pg(Some(1), true), Some(13), "three rows down, same column");
        assert_eq!(pg(Some(13), false), Some(1), "three rows up");
        assert_eq!(
            pg(Some(29), true),
            Some(37),
            "the column's end within the page"
        );
        assert_eq!(pg(Some(35), true), Some(37), "the last row's nearest cell");
        assert_eq!(pg(Some(36), true), Some(37), "the last row's last icon");
        assert_eq!(pg(Some(37), true), Some(37));
        assert_eq!(pg(Some(37), false), Some(25));
        assert_eq!(pg(Some(6), false), Some(2), "up to the first row");
        assert_eq!(pg(Some(2), false), Some(0), "the first row's first icon");
        assert_eq!(pg(None, true), Some(0));
        assert_eq!(pg(None, false), Some(37));
        assert_eq!(move_page(Some(0), &[], true, 130, Axis::Vertical), None);
        assert_eq!(
            move_page(Some(1), &cells, true, 10, Axis::Vertical),
            Some(5),
            "a page shorter than a row still moves one"
        );
        assert_eq!(
            move_selection(Some(1), &cells, IconMove::PageDown),
            Some(37),
            "a view that never scrolls is one page"
        );
        assert_eq!(move_selection(Some(37), &cells, IconMove::PageUp), Some(1));
    }

    #[test]
    fn horizontal_page_moves_step_whole_columns_and_keep_the_row() {
        // List's columns: five 20 px rows each, 60, 60 and 80 px wide.
        let xs = [(0, 60), (60, 60), (120, 80)];
        let cells: Vec<Rect> = (0..15)
            .map(|i| {
                let (x, w) = xs[i / 5];
                Rect::new(x, (i as i32 % 5) * 20, w, 20)
            })
            .collect();
        let pg = |cur, forward, page| move_page(Some(cur), &cells, forward, page, Axis::Horizontal);
        assert_eq!(pg(2, true, 150), Some(12), "60 + 80 px fit in 150");
        assert_eq!(
            pg(2, true, 130),
            Some(7),
            "the 80 px column does not fit after 60"
        );
        assert_eq!(pg(12, false, 130), Some(2), "both 60 px columns fit");
        assert_eq!(pg(12, true, 130), Some(14), "the last column's last icon");
    }

    #[test]
    fn arrow_navigation_from_a_focus_past_the_end_starts_over() {
        use IconMove::*;
        let cells = layout(Cell::square(CELL), Rect::new(0, 0, 400, 2 * CELL), 3);
        assert_eq!(move_selection(Some(7), &cells, Down), Some(0));
        assert_eq!(move_selection(Some(7), &cells, Up), Some(2));
    }

    #[test]
    fn arrow_navigation_follows_free_positions() {
        use IconMove::*;
        let area = Rect::new(0, 0, 800, 600);
        let at = |c, r| cell_rect(Cell::square(CELL), area, c, r);
        let cells = [at(0, 0), at(4, 0), at(0, 2), at(3, 3), at(0, 4), at(0, 5)];
        let mv = |cur, dir| move_selection(Some(cur), &cells, dir);
        assert_eq!(mv(0, Right), Some(1));
        assert_eq!(mv(0, Down), Some(2));
        assert_eq!(mv(2, Down), Some(4));
        assert_eq!(mv(3, Up), Some(1));
        assert_eq!(mv(3, Left), Some(2));
        assert_eq!(mv(1, Right), Some(1));
        assert_eq!(mv(3, Down), Some(3));
        assert_eq!(mv(5, Right), Some(3));
        assert_eq!(mv(3, Home), Some(0));
        assert_eq!(mv(3, End), Some(5));
    }

    #[test]
    fn free_home_and_end_go_by_column_then_row() {
        use IconMove::*;
        let area = Rect::new(0, 0, 800, 600);
        let at = |c, r| cell_rect(Cell::square(CELL), area, c, r);
        let cells = [at(0, 1), at(0, 0), at(5, 0), at(0, 2), at(3, 4)];
        let mv = |cur, dir| move_free_selection(cur, &cells, dir);
        assert_eq!(
            mv(Some(3), End),
            Some(2),
            "the icon in the rightmost column"
        );
        assert_eq!(mv(Some(3), Home), Some(1), "the top of the first column");
        assert_eq!(mv(None, End), Some(2));
        assert_eq!(mv(Some(1), Down), Some(0));
        assert_eq!(move_free_selection(None, &[], End), None);
    }

    #[test]
    fn layout_is_column_major_from_top_left() {
        let area = Rect::new(0, 0, 300, 200);
        assert!(layout(Cell::square(CELL), area, 0).is_empty());
        let one = layout(Cell::square(CELL), area, 1);
        assert_eq!(one, vec![Rect::new(0, 0, CELL, CELL)]);
        let nine = layout(Cell::square(CELL), area, 9);
        assert_eq!(nine.len(), 9);
        assert_eq!(nine[1], Rect::new(0, CELL, CELL, CELL));
        assert_eq!(nine[2], Rect::new(CELL, 0, CELL, CELL));
        assert_eq!(nine[8], Rect::new(4 * CELL, 0, CELL, CELL));
        let off = layout(Cell::square(CELL), Rect::new(100, 50, 300, 20), 2);
        assert_eq!(off[0], Rect::new(100, 50, CELL, CELL));
        assert_eq!(off[1], Rect::new(100 + CELL, 50, CELL, CELL));
    }

    fn text() -> TextRenderer {
        TextRenderer::load(&FontConfig::default())
    }

    fn label_pixels(c: &Canvas, s: i32) -> Vec<(i32, i32, u32)> {
        let y0 = (ICON_TOP + ICON_PX + 4) * s;
        (y0..CELL * s)
            .flat_map(|y| (0..CELL * s).map(move |x| (x, y)))
            .map(|(x, y)| (x, y, c.get(x, y)))
            .filter(|&(_, _, p)| p != 0)
            .collect()
    }

    #[test]
    fn wrap_label_splits_into_two_lines_and_truncates() {
        let t = text();
        let size = 11;
        let max_w = t.measure("Photos Etc", false, size) + 2;
        assert_eq!(wrap_label(&t, "Photos", max_w, size), vec!["Photos"]);
        assert_eq!(
            wrap_label(&t, "Photos Etc More", max_w, size),
            vec!["Photos Etc", "More"]
        );
        let lines = wrap_label(&t, "Photos Etc More Words That Never End", max_w, size);
        assert_eq!(lines.len(), 2);
        assert!(lines[1].ends_with("..."), "second line was {:?}", lines[1]);
        assert!(t.measure(&lines[1], false, size) <= max_w);
        assert!(wrap_label(&t, "   ", max_w, size).is_empty());
    }

    #[test]
    fn a_spaceless_name_too_wide_for_a_line_breaks_after_its_hyphen() {
        let t = text();
        let size = 11;
        let max_w = t.measure("budget-20", false, size);
        let lines = wrap_label(&t, "budget-2026.txt", max_w, size);
        assert_eq!(lines, ["budget-", "2026.txt"]);
        assert!(!label_cut("budget-2026.txt", &lines));
        let lines = wrap_label(&t, "reprise-portals.conf.orig", max_w, size);
        assert_eq!(lines[0], "reprise-", "the last mark that fits");
    }

    #[test]
    fn a_name_with_no_break_mark_breaks_at_its_last_character_that_fits() {
        let t = text();
        let size = 11;
        let max_w = t.measure("Photos Etc", false, size) + 2;
        let name = "Supercalifragilisticexpialidocious";
        let lines = wrap_label(&t, name, max_w, size);
        assert_eq!(lines.len(), 2);
        let n = lines[0].len();
        assert!(
            n > 0 && name.starts_with(&lines[0]),
            "line 1 was {:?}",
            lines[0]
        );
        assert!(t.measure(&lines[0], false, size) <= max_w);
        assert!(t.measure(&name[..=n], false, size) > max_w);
        assert_eq!(lines[1], t.ellipsize(&name[n..], max_w, false, size).text);
    }

    #[test]
    fn a_file_name_past_two_lines_keeps_its_end_after_the_dots() {
        let t = text();
        let size = 11;
        let shots = [
            "Screenshot 2026-12-20 03-04-05.png",
            "Screenshot 2026-12-20 03-04-17.png",
        ];
        let max_w = t.measure("Screenshot 2026", false, size);
        let [a, b] = shots.map(|n| wrap_file_name(&t, n, max_w, size));
        assert_ne!(a, b, "the seconds tell the names apart");
        let (head, tail) = a[1].split_once("...").expect("the second line is cut");
        assert!(shots[0].contains(head) && tail.ends_with("05.png"), "{a:?}");
        assert!(t.measure(&a[1], false, size) <= max_w);
        assert!(label_cut(shots[0], &a));
        let max_w = t.measure("budget-20", false, size);
        let lines = wrap_file_name(&t, "imemods-menuentry-and-many-more-words.py", max_w, size);
        assert!(
            lines[1].ends_with("s.py"),
            "no dot runs into the dots: {lines:?}"
        );
    }

    #[test]
    fn a_name_past_two_lines_ends_its_second_in_dots() {
        let t = text();
        let size = 11;
        let max_w = t.measure("budget-20", false, size);
        let name = "imemods-menuentry-and-many-more-words.py";
        let lines = wrap_label(&t, name, max_w, size);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], "imemods-");
        assert!(lines[1].ends_with("..."), "second line was {:?}", lines[1]);
        assert!(t.measure(&lines[1], false, size) <= max_w);
        assert!(label_cut(name, &lines));
    }

    #[test]
    fn a_spaceless_name_that_fits_stays_on_one_line() {
        let t = text();
        let size = 11;
        let max_w = t.measure("budget-2026.txt", false, size);
        assert_eq!(
            wrap_label(&t, "budget-2026.txt", max_w, size),
            ["budget-2026.txt"]
        );
    }

    #[test]
    fn a_cell_narrower_than_a_character_keeps_the_later_words_on_line_two() {
        let t = text();
        let lines = wrap_label(&t, "Wide name", 1, 11);
        assert_eq!(lines.len(), 2, "lines were {lines:?}");
    }

    #[test]
    fn wrap_label_keeps_runs_of_spaces_and_marks_control_characters() {
        let t = text();
        let size = 11;
        let wide = 400;
        assert_eq!(wrap_label(&t, "a  b.txt", wide, size), ["a  b.txt"]);
        assert_eq!(wrap_label(&t, " a.txt", wide, size), [" a.txt"]);
        assert_eq!(wrap_label(&t, "a\tb.txt", wide, size), ["a\u{fffd}b.txt"]);
        let max_w = t.measure("Photos Etc", false, size) + 2;
        assert_eq!(
            wrap_label(&t, "Photos Etc  More", max_w, size),
            ["Photos Etc", " More"],
            "the break takes one space"
        );
    }

    #[test]
    fn draw_cell_unselected_uses_desktop_text_over_black_and_fallback_icon() {
        let theme = Theme::default();
        let t = text();
        let c = draw_cell(
            &theme,
            &t,
            "Notes",
            None,
            false,
            CellMark::default(),
            None,
            None,
        );
        assert_eq!(c.width, CELL as u32);
        assert_eq!(c.height, CELL as u32);
        let ix = (CELL - ICON_PX + 1) / 2;
        assert_eq!(c.get(ix, ICON_TOP), theme.colors.button_dk_shadow.argb());
        let label: Vec<u32> = label_pixels(&c, 1).iter().map(|&(_, _, p)| p).collect();
        let (ink, black) = (theme.colors.desktop_text.argb(), 0xFF00_0000);
        assert!(label.contains(&ink) && label.contains(&black));
        assert!(label.iter().all(|&p| p == ink || p == black));
        assert_eq!(c.get(0, 0), 0);
        assert_eq!(c.get(CELL - 1, CELL - 1), 0);
    }

    /// "Recycle Bin" unselected over a light picture at scale `s`, in look `i`, on `ground`
    /// with white text.
    fn on_cream(i: crate::interface::Interface, s: i32, ground: Ground) -> (Canvas, Theme) {
        let mut theme = crate::interfaces::theme_for(i).scaled(s);
        theme.colors.desktop_text = Color::rgb(0xFF, 0xFF, 0xFF);
        theme.colors.window_text = theme.colors.desktop_text;
        let mut c = Canvas::new((CELL * s) as u32, (CELL * s) as u32);
        c.fill_rect(c.bounds(), CREAM);
        let (t, cell) = (text(), Cell::square(CELL));
        let name = "Recycle Bin";
        draw_cell_at(
            &mut c,
            (0, 0),
            cell,
            &theme,
            &t,
            name,
            None,
            false,
            CellMark::default(),
            None,
            ground,
        );
        (c, theme)
    }

    const CREAM: Color = Color::rgb(0xEB, 0xE5, 0xD9);
    const LOOKS: [crate::interface::Interface; 3] = [
        crate::interface::Interface::Classic,
        crate::interface::Interface::Blue,
        crate::interface::Interface::Glass,
    ];

    use crate::pins::fnv;

    fn dark(p: u32) -> bool {
        let [b, g, r, _] = p.to_le_bytes();
        r.max(g).max(b) < 0x40
    }

    #[test]
    fn a_wallpaper_label_lays_a_dark_shadow_down_and_right_of_its_glyphs() {
        crate::pins::fonts();
        let mut got = Vec::new();
        for i in LOOKS {
            for s in [1, 2] {
                let (c, theme) = on_cream(i, s, Ground::Wallpaper);
                got.push((format!("{i:?} @{s}"), fnv(&c)));
                let ink = theme.colors.desktop_text.argb();
                let glyphs: Vec<(i32, i32)> = label_pixels(&c, s)
                    .into_iter()
                    .filter(|&(_, _, p)| p == ink)
                    .map(|(x, y, _)| (x, y))
                    .collect();
                assert!(!glyphs.is_empty(), "{i:?} @{s}: white glyphs");
                let off = LABEL_SHADOW * s;
                let under = |&(x, y): &(i32, i32)| c.get(x + off, y + off);
                assert!(
                    glyphs.iter().map(under).all(|p| p != CREAM.argb()),
                    "{i:?} @{s}: no glyph pixel has the picture down and right of it"
                );
                let shaded = glyphs.iter().map(under).filter(|&p| dark(p)).count();
                assert!(
                    shaded * 2 > glyphs.len(),
                    "{i:?} @{s}: most glyph pixels have dark down and right, {shaded} of {}",
                    glyphs.len()
                );
            }
        }
        crate::pins::check("controls/desktop_label", &got);
    }

    #[test]
    fn a_wallpaper_label_shadow_draws_grey_on_a_canvas_with_a_subpixel_order() {
        use crate::text::lcd_tests::{assert_shadow_grey, noto, target};
        let t = noto(true);
        let mut theme = crate::interfaces::theme_for(crate::interface::Interface::Classic);
        theme.colors.desktop_text = Color::rgb(0xFF, 0xFF, 0xFF);
        assert_shadow_grey(|lcd, ground, text| {
            let mut c = Canvas::with_target(CELL as u32, CELL as u32, target(lcd));
            c.pixels.fill(ground);
            let name = if text { "Recycle Bin" } else { "" };
            draw_cell_at(
                &mut c,
                (0, 0),
                Cell::square(CELL),
                &theme,
                &t,
                name,
                None,
                false,
                CellMark::default(),
                None,
                Ground::Wallpaper,
            );
            c.pixels
        });
    }

    #[test]
    fn a_selected_blue_desktop_label_keeps_a_darker_edge_on_a_wallpaper_of_its_own_blue() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let t = text();
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue] {
            for s in [1, 2] {
                let theme = crate::interfaces::theme_for(i).scaled(s);
                let hil = theme.colors.hilight;
                let mut c = Canvas::new((CELL * s) as u32, (CELL * s) as u32);
                c.fill_rect(c.bounds(), hil);
                let sel = CellMark::selected(false, (0, 0));
                draw_cell_at(
                    &mut c,
                    (0, 0),
                    Cell::square(CELL),
                    &theme,
                    &t,
                    "Recycle Bin",
                    None,
                    false,
                    sel,
                    None,
                    Ground::Wallpaper,
                );
                got.push((format!("{i:?} @{s}"), fnv(&c)));
                let font = theme.fonts.size_px;
                let r =
                    label_layout(&t, "Recycle Bin", font, s, Cell::square(CELL), theme.text).rect;
                let edge = match i {
                    Interface::Blue => {
                        hil.toward(Color::rgb(0, 0, 0), crate::blue::DESKTOP_LABEL_EDGE)
                    }
                    _ => hil,
                };
                for (x, y) in [
                    (r.x, r.y + r.height / 2),
                    (r.right() - 1, r.y + r.height / 2),
                    (r.x + 2 * s, r.y),
                    (r.x + 2 * s, r.bottom() - 1),
                ] {
                    assert_eq!(c.get(x, y), edge.argb(), "{i:?} @{s}: edge at {x},{y}");
                }
                for (x, y) in [(r.x + s, r.y + s), (r.right() - 1 - s, r.bottom() - 1 - s)] {
                    assert_eq!(c.get(x, y), hil.argb(), "{i:?} @{s}: fill at {x},{y}");
                }
                assert_eq!(c.get(r.x - 1, r.y + s), hil.argb(), "{i:?} @{s}: wallpaper");
            }
        }
        crate::pins::check("controls/desktop_label_selected", &got);
    }

    #[test]
    fn a_folder_view_label_has_no_shadow() {
        for i in LOOKS {
            for s in [1, 2] {
                let (c, _) = on_cream(i, s, Ground::Window);
                let label = label_pixels(&c, s);
                assert!(label.iter().any(|&(_, _, p)| p == 0xFFFF_FFFF));
                assert!(
                    !label.iter().any(|&(_, _, p)| dark(p)),
                    "{i:?} @{s}: nothing dark under the label"
                );
            }
        }
    }

    #[test]
    fn a_dark_wallpaper_label_takes_a_white_shadow() {
        assert_eq!(
            label_shadow(Color::rgb(0, 0, 0)),
            Color::rgb(0xFF, 0xFF, 0xFF)
        );
        assert_eq!(
            label_shadow(Color::rgb(0xFF, 0xFF, 0xFF)),
            Color::rgb(0, 0, 0)
        );
    }

    #[test]
    fn draw_cell_shortcut_puts_the_arrow_box_at_the_icons_bottom_left() {
        let theme = Theme::default();
        let t = text();
        let c = draw_cell(
            &theme,
            &t,
            "Vim",
            None,
            true,
            CellMark::default(),
            None,
            None,
        );
        let ix = (CELL - ICON_PX + 1) / 2;
        let top = ICON_TOP + ICON_PX - 11;
        let grey = Color::rgb(128, 128, 128).argb();
        let black = Color::rgb(0, 0, 0).argb();
        let white = Color::rgb(255, 255, 255).argb();
        assert_eq!(c.get(ix, top), grey);
        assert_eq!(c.get(ix, top + 5), grey);
        assert_eq!(c.get(ix + 10, top), black);
        assert_eq!(c.get(ix + 5, top + 10), black);
        assert_eq!(c.get(ix + 1, top + 1), white);
        assert_eq!(c.get(ix + 4, top + 2), black);
        assert_eq!(c.get(ix + 4, top + 8), black);
        assert_eq!(c.get(ix + 3, top + 8), white);
        let plain = draw_cell(
            &theme,
            &t,
            "Vim",
            None,
            false,
            CellMark::default(),
            None,
            None,
        );
        assert_ne!(plain.get(ix + 1, top + 1), white);
    }

    #[test]
    fn with_shortcut_arrow_boxes_the_icons_bottom_left() {
        let mut icon = Canvas::new(32, 32);
        icon.fill_rect(Rect::new(0, 0, 32, 32), Color::rgb(255, 0, 0));
        let c = with_shortcut_arrow(icon);
        assert_eq!((c.width, c.height), (32, 32));
        let grey = Color::rgb(128, 128, 128).argb();
        let black = Color::rgb(0, 0, 0).argb();
        let red = Color::rgb(255, 0, 0).argb();
        assert_eq!(c.get(0, 21), grey, "the box's top-left corner");
        assert_eq!(c.get(10, 21), black, "its top-right corner");
        assert_eq!(c.get(0, 31), black, "its bottom row");
        assert_eq!(c.get(4, 23), black, "the arrow head");
        assert_eq!(c.get(0, 20), red, "the icon above the box");
        assert_eq!(c.get(11, 31), red, "the icon right of the box");
    }

    #[test]
    fn draw_cell_selected_highlights_label_with_rect_and_ring() {
        crate::pins::fonts();
        let theme = Theme::default();
        let t = text();
        let cs = &theme.colors;
        let font = theme.fonts.size_px;
        let ring = CellMark::selected(true, (0, 75));
        let c = draw_cell(&theme, &t, "Notes", None, false, ring, None, None);
        let w = t.measure("Notes", false, font);
        let y0 = ICON_TOP + ICON_PX + 4;
        let x0 = (CELL + 2 - w) / 2 - 2;
        let x1 = x0 + w + 4;
        let hil = cs.hilight.argb();
        let dot = cs.hilight.inverted().argb();
        assert_eq!(c.get(x0 + 1, y0 + 2), hil);
        assert_eq!(c.get(x0 - 1, y0 + 2), 0);
        assert_eq!(c.get(x1 - 1, y0 + 2), hil);
        assert_eq!(c.get(x1, y0 + 2), 0);
        assert_eq!(c.get(x0 + 1, y0 + 14), hil);
        assert_eq!(c.get(x0 + 1, y0 + 15), 0);
        for x in x0..x1 {
            let want = if (x + 75 + y0) % 2 != 0 { dot } else { hil };
            assert_eq!(c.get(x, y0), want, "top row x {x}");
            let want = if (x + 75 + y0 + 14) % 2 != 0 {
                dot
            } else {
                hil
            };
            assert_eq!(c.get(x, y0 + 14), want, "bottom row x {x}");
        }
        for y in y0 + 1..y0 + 14 {
            let want = if (x0 + 75 + y) % 2 != 0 { dot } else { hil };
            assert_eq!(c.get(x0, y), want, "left column y {y}");
        }
        assert_eq!(c.get(x0 - 1, y0 - 1), 0);
        assert_eq!(c.get(x0, y0 - 1), 0);
        assert!(
            label_pixels(&c, 1)
                .iter()
                .all(|&(_, _, p)| p == hil || p == dot || p == cs.hilight_text.argb())
        );
        let no_ring = CellMark::selected(false, (0, 75));
        let c = draw_cell(&theme, &t, "Notes", None, false, no_ring, None, None);
        assert!((x0..x1).all(|x| c.get(x, y0) == hil));
    }

    #[test]
    fn draw_cell_two_line_label_is_one_rect_on_a_13_px_pitch() {
        let theme = Theme::default();
        let t = text();
        let cs = &theme.colors;
        let font = theme.fonts.size_px;
        let name = "My Network Places";
        let lines = wrap_label(&t, name, CELL - 4, font);
        assert_eq!(lines.len(), 2);
        let sel = CellMark::selected(false, (0, 0));
        let c = draw_cell(&theme, &t, name, None, false, sel, None, None);
        let y0 = ICON_TOP + ICON_PX + 4;
        let hil = cs.hilight.argb();
        let wide = lines
            .iter()
            .map(|l| t.measure(l, false, font))
            .max()
            .unwrap();
        let x0 = (CELL + 2 - wide) / 2 - 2;
        assert_eq!(c.get(x0, y0), hil);
        assert_eq!(c.get(x0, y0 + 27), hil);
        assert_eq!(c.get(x0, y0 + 28), 0);
        assert_eq!(c.get(x0 + wide + 3, y0 + 20), hil);
        assert_eq!(c.get(x0 + wide + 4, y0 + 20), 0);
        assert_eq!(
            label_layout(&t, name, font, 1, Cell::square(CELL), TextUnits::ONE).rect,
            Rect::new(x0, y0, wide + 4, 28)
        );
        let ink = cs.hilight_text.argb();
        let rows: Vec<i32> = (y0..y0 + 28)
            .filter(|&y| (0..CELL).any(|x| c.get(x, y) == ink))
            .collect();
        let r0 = rows[0];
        assert!(r0 >= y0 + 2 && r0 <= y0 + 4, "first ink row {r0} from {y0}");
        assert!(rows.contains(&(r0 + 13)));
        assert!(!rows.contains(&(r0 + 12)));
    }

    #[test]
    fn selected_icon_is_blended_half_with_the_highlight() {
        let theme = Theme::default();
        let t = text();
        let mut icon = Canvas::new(ICON_PX as u32, ICON_PX as u32);
        icon.fill_rect(Rect::new(0, 0, 8, 8), Color::rgb(200, 100, 0));
        let sel = CellMark::selected(false, (0, 0));
        let c = draw_cell(&theme, &t, "Notes", Some(&icon), false, sel, None, None);
        let ix = (CELL - ICON_PX + 1) / 2;
        let h = theme.colors.hilight;
        let want = Color::rgb(
            ((200 + h.r as u32) / 2) as u8,
            ((100 + h.g as u32) / 2) as u8,
            (h.b as u32 / 2) as u8,
        );
        assert_eq!(c.get(ix, ICON_TOP), want.argb());
        assert_eq!(c.get(ix + 20, ICON_TOP + 20), 0);
        let mut soft = Canvas::new(ICON_PX as u32, ICON_PX as u32);
        soft.pixels.fill(0x8080_8080);
        let tinted = tint_selected(&soft, h);
        assert_eq!(tinted.pixels[0] >> 24, 0x80);
    }

    #[test]
    fn draw_cell_at_matches_draw_cell_blitted() {
        let theme = Theme::default();
        let t = text();
        let ring = CellMark::selected(true, (7, 12));
        let long = TextEdit::new("Supercalifragilisticexpialidocious", false);
        let cases = [
            (ring, None),
            (CellMark::default(), Some((&long, Caret::Shown))),
        ];
        for (sel, rename) in cases {
            let cell = draw_cell(
                &theme,
                &t,
                "My Network Places",
                None,
                true,
                sel,
                rename,
                None,
            );
            let pad = (cell.width as i32 - CELL) / 2;
            let mut want = Canvas::new(300, 120);
            want.blit_over(41 - pad, 30, &cell);
            let mut got = Canvas::new(300, 120);
            draw_cell_at(
                &mut got,
                (41, 30),
                Cell::square(CELL),
                &theme,
                &t,
                "My Network Places",
                None,
                true,
                sel,
                rename,
                Ground::Wallpaper,
            );
            assert!(got.pixels == want.pixels, "rename {}", rename.is_some());
        }
    }

    #[test]
    fn a_rename_box_of_three_lines_or_more_keeps_its_bottom_border_at_scale_1_and_2() {
        crate::pins::fonts();
        let t = text();
        let name = "New Compressed (zipped) Folder";
        let edit = TextEdit::new(name, true);
        for s in [1, 2] {
            let theme = Theme::default().scaled(s);
            let lay = edit_layout(&theme, &t, &edit, Cell::grown(theme.text));
            assert!(lay.lines.len() >= 3, "scale {s}: three lines or more");
            let c = draw_cell(
                &theme,
                &t,
                name,
                None,
                false,
                CellMark::default(),
                Some((&edit, Caret::Hidden)),
                None,
            );
            let extra = (c.width as i32 - CELL * s) / 2;
            let (x, y) = (
                extra + lay.rect.x + lay.rect.width / 2,
                lay.rect.bottom() - 1,
            );
            assert_eq!(
                c.get(x, y),
                0xFF000000,
                "scale {s}: border under the last line"
            );
        }
    }

    /// At 150% text, scale 1 and 2, a selected rename line's descenders draw whole: the next
    /// line's highlight leaves the last row they ink when drawn alone.
    #[test]
    fn a_grown_rename_lines_descenders_clear_the_next_lines_highlight() {
        crate::pins::fonts();
        let t = text();
        let name = "gyp gyp gyp gyp gyp gyp gyp gyp";
        for s in [1, 2] {
            let theme = Theme::default().with_text_size(150).scaled(s);
            let cell = Cell::grown(theme.text);
            let draw = |edit: &TextEdit| {
                let lay = edit_layout(&theme, &t, edit, cell);
                let r = lay.rect;
                let extra = (-r.x).max(r.right() - cell.w * s).max(0);
                let rename = Some((edit, Caret::Hidden));
                let c = draw_cell(
                    &theme,
                    &t,
                    name,
                    None,
                    false,
                    CellMark::default(),
                    rename,
                    None,
                );
                (lay, extra, c)
            };
            let all = TextEdit::new(name, true);
            let (lay, extra, c) = draw(&all);
            assert!(lay.lines.len() >= 2, "scale {s}: two lines or more");
            let first = &lay.lines[0];
            let (alone, ax, c1) = draw(&TextEdit::new(first.text.clone(), false));
            assert_eq!(alone.lines.len(), 1, "scale {s}: the first line alone");
            let window = theme.colors.window.argb();
            let inside = alone.rect.inset(s);
            let inked = |y: i32| (inside.x..inside.right()).any(|x| c1.get(x + ax, y) != window);
            let last = (first.y..inside.bottom())
                .rev()
                .find(|&y| inked(y))
                .unwrap();
            let lit = theme.colors.hilight.argb();
            let x = first.x + extra..first.x + extra + first.width;
            assert!(
                x.clone().any(|x| c.get(x, last) != lit),
                "scale {s}: the first line keeps its descenders' last row {last}"
            );
        }
    }

    #[test]
    fn draw_cell_rename_draws_the_edit_box() {
        let theme = Theme::default();
        let t = text();
        let font = theme.fonts.size_px;
        let name = "New Text Document";
        let edit = TextEdit::new(name, true);
        let c = draw_cell(
            &theme,
            &t,
            name,
            None,
            false,
            CellMark::default(),
            Some((&edit, Caret::Shown)),
            None,
        );
        let lines = wrap_edit(&t, name, CELL - 8, font);
        assert_eq!(lines, [0..8, 9..17]);
        let widest = t.measure("Document", false, font);
        let rect_x = (CELL + 2 - widest) / 2 - 2;
        let (bx, by, bw, bh) = (rect_x - 3, ICON_TOP + ICON_PX + 3, widest + 12, 2 * 13 + 4);
        let black = 0xFF000000;
        assert_eq!(c.get(bx, by), black);
        assert_eq!(c.get(bx + bw - 1, by + bh - 1), black);
        assert_eq!(c.get(bx + bw, by), 0);
        assert_eq!(c.get(bx + 1, by + 1), 0xFFFFFFFF);
        let hl = theme.colors.hilight.argb();
        let run1 = t.measure("New Text", false, font) + t.measure(" ", false, font);
        let x1 = bx + 1 + (bw - 2 - run1) / 2;
        assert_eq!(c.get(x1, by + 1), 0xFFFFFFFF);
        // The N inks its pen's column, so the highlight holds a pixel left of it.
        assert_eq!(c.get(x1 - 2, by + 2), 0xFFFFFFFF);
        assert_eq!(c.get(x1 - 1, by + 2), hl);
        assert_eq!(c.get(x1, by + 2), hl);
        assert_eq!(c.get(x1 + run1 - 1, by + 2), hl);
        assert_eq!(c.get(x1 + run1, by + 2), 0xFFFFFFFF);
        assert_eq!(c.get(x1, by + 14), hl);
        assert_eq!(c.get(x1 + 1, by + 15), hl, "the second line's run");
        assert_eq!(c.get(x1, by + 28), 0xFFFFFFFF);
        assert!((0..CELL).any(|x| c.get(x, by + 8) == theme.colors.hilight_text.argb()));
        let x2 = bx + 1 + (bw - 2 - widest) / 2;
        assert_eq!(c.get(x2 + widest, by + 15), black);
        assert_eq!(c.get(x2 + widest, by + 27), black);
        let c = draw_cell(
            &theme,
            &t,
            name,
            None,
            false,
            CellMark::default(),
            Some((&TextEdit::new("Re", false), Caret::Shown)),
            None,
        );
        assert!((0..CELL).all(|x| (by..by + 20).all(|y| c.get(x, y) != hl)));
        assert!((0..CELL).any(|x| c.get(x, by + 8) == black));
        let (bx, bw) = (0..CELL)
            .filter(|&x| c.get(x, by) == black)
            .fold((CELL, 0), |(x0, w), x| (x0.min(x), w + 1));
        assert_eq!(bw, 30);
        assert_eq!(c.get(bx, by + 16), black);
        assert_eq!(c.get(bx, by + 17), 0);
    }

    #[test]
    fn draw_cell_rename_shows_a_partial_selection_and_the_caret_on_its_line() {
        let theme = Theme::default();
        let t = text();
        let font = theme.fonts.size_px;
        let name = "New Text Document";
        let hl = theme.colors.hilight.argb();
        let black = 0xFF000000;
        let by = ICON_TOP + ICON_PX + 3;
        let mut edit = TextEdit::new(name, false);
        for _ in 0..4 {
            edit.key(EditKey::Left {
                select: true,
                word: false,
            });
        }
        let c = draw_cell(
            &theme,
            &t,
            name,
            None,
            false,
            CellMark::default(),
            Some((&edit, Caret::Shown)),
            None,
        );
        assert!((0..CELL).all(|x| c.get(x, by + 2) != hl));
        let widest = t.measure("Document", false, font);
        let bw = widest + 12;
        let bx = (CELL + 2 - widest) / 2 - 2 - 3;
        let x2 = bx + 1 + (bw - 2 - widest) / 2;
        let docu = t.measure("Docu", false, font);
        assert_eq!(
            c.get(x2 + docu - 1, by + 15),
            black,
            "the caret stands before the selection"
        );
        assert_eq!(c.get(x2 + docu - 1, by + 27), black);
        assert_eq!(c.get(x2 + docu, by + 15), hl);
        assert_eq!(c.get(x2 + docu + 1, by + 15), hl);
        assert_eq!(c.get(x2 + widest - 1, by + 15), hl);
        let mut edit = TextEdit::new(name, false);
        edit.key(EditKey::Home { select: false });
        let c = draw_cell(
            &theme,
            &t,
            name,
            None,
            false,
            CellMark::default(),
            Some((&edit, Caret::Shown)),
            None,
        );
        let run1 = t.measure("New Text", false, font) + t.measure(" ", false, font);
        let x1 = bx + 1 + (bw - 2 - run1) / 2;
        // The N inks its pen's column; the caret stands left of it.
        assert_eq!(c.get(x1 - 1, by + 2), black);
        assert_eq!(c.get(x1 - 1, by + 14), black);
        assert!((0..CELL).all(|x| c.get(x, by + 15) != hl));
    }

    /// At scale 2 a rename line's first glyph draws where its pen puts it: the box's padding is
    /// room for its ink.
    #[test]
    fn a_rename_lines_first_glyph_at_scale_2_draws_where_its_pen_puts_it() {
        crate::pins::fonts();
        let mut moved = Vec::new();
        for (family, antialias) in ["Tahoma", "DejaVu Sans"]
            .into_iter()
            .flat_map(|f| [(f, false), (f, true)])
        {
            for px in [11, 13] {
                let fonts = FontConfig {
                    family: vec![family.into()],
                    antialias,
                    size_px: px,
                    ..FontConfig::default()
                };
                let t = TextRenderer::load(&fonts);
                let theme = Theme {
                    fonts,
                    ..Theme::default()
                };
                let cell = Cell::grown(theme.text);
                let white = theme.colors.window;
                for ch in ('!'..='~').filter(char::is_ascii_graphic) {
                    let edit = TextEdit::new(ch.to_string(), false);
                    let mut got = Canvas::with_scale(120, 120, 2);
                    let rename = Some((&edit, Caret::Hidden));
                    let (name, ground) = ("", Ground::Window);
                    draw_cell_at(
                        &mut got,
                        (20, 0),
                        cell,
                        &theme,
                        &t,
                        name,
                        None,
                        false,
                        CellMark::default(),
                        rename,
                        ground,
                    );
                    let mut lay = edit_layout(&theme, &t, &edit, cell);
                    lay.shift(20);
                    let (l, r) = (&lay.lines[0], lay.rect.inset(1));
                    let line_h = px as i32 + theme.text.len(3);
                    let baseline = t
                        .baseline(Rect::new(l.x, l.y, 1, line_h), false, px)
                        .unwrap();
                    let mut want = Canvas::with_scale(120, 120, 2);
                    want.fill_rect(r, white);
                    let ink = theme.colors.window_text;
                    let all = want.bounds();
                    t.draw_run(&mut want, l.x, baseline, all, &l.text, false, ink, px);
                    let r = r.scaled(2);
                    let inside =
                        (r.y..r.bottom()).flat_map(|y| (r.x..r.right()).map(move |x| (x, y)));
                    if inside.into_iter().any(|(x, y)| {
                        got.pixels[(y * 240 + x) as usize] != want.pixels[(y * 240 + x) as usize]
                    }) {
                        moved.push(format!("{family} aa {antialias} {px} px: {ch:?}"));
                    }
                }
            }
        }
        assert!(moved.is_empty(), "{}", moved.join("\n"));
    }

    /// The A's foot inks the pen's column: the caret stands in the free column left of it.
    #[test]
    fn the_rename_caret_stands_off_a_stem_on_its_pen() {
        crate::pins::fonts();
        let theme = Theme::default();
        let t = text();
        let mut edit = TextEdit::new("AVA", false);
        edit.key(EditKey::Home { select: false });
        let draw = |caret| {
            let rename = Some((&edit, caret));
            draw_cell(
                &theme,
                &t,
                "AVA",
                None,
                false,
                CellMark::default(),
                rename,
                None,
            )
        };
        let (off, on) = (draw(Caret::Hidden), draw(Caret::Shown));
        let lay = edit_layout(&theme, &t, &edit, Cell::grown(theme.text));
        let pen = &lay.lines[0];
        assert_eq!(
            crate::paint::inverted_bar(&off, &on, theme.colors.window.argb()),
            (Rect::new(pen.x - 1, pen.y, 1, lay.step), false),
            "the bar is the column left of the pen, off the A's foot"
        );
    }

    #[test]
    fn edit_layout_maps_cell_points_to_offsets() {
        let theme = Theme::default();
        let t = text();
        let font = theme.fonts.size_px;
        let edit = TextEdit::new("New Text Document", false);
        let lay = edit_layout(&theme, &t, &edit, Cell::square(CELL));
        assert_eq!(lay.lines.len(), 2);
        let (l1, l2) = (&lay.lines[0], &lay.lines[1]);
        assert_eq!((l1.start, l2.start), (0, 9));
        assert_eq!(lay.index_at(&t, font, -100, l1.y + 3), 0);
        assert_eq!(lay.index_at(&t, font, 500, l1.y + 3), 8);
        assert_eq!(lay.index_at(&t, font, -100, l2.y + 3), 9);
        assert_eq!(lay.index_at(&t, font, 500, l2.y + 3), 17);
        assert_eq!(lay.index_at(&t, font, -100, -50), 0);
        assert_eq!(lay.index_at(&t, font, 500, 500), 17);
        let w = t.measure("New", false, font);
        assert_eq!(lay.index_at(&t, font, l1.x + w, l1.y), 3);
    }

    /// Byte 0 and the end of each grapheme cluster of `s`: every place a caret stands.
    fn caret_stops(s: &str) -> Vec<usize> {
        use unicode_segmentation::UnicodeSegmentation;
        let ends = s.grapheme_indices(true).map(|(i, g)| i + g.len());
        std::iter::once(0).chain(ends).collect()
    }

    #[test]
    fn a_mixed_rename_line_places_its_carets_and_clicks_in_drawn_order() {
        let theme = Theme::default();
        let t = text();
        let font = theme.fonts.size_px;
        let name = "ab سلام";
        let edit = TextEdit::new(name, false);
        let lay = edit_layout(&theme, &t, &edit, Cell::square(CELL));
        assert_eq!(lay.lines.len(), 1);
        let l = &lay.lines[0];
        for at in caret_stops(name) {
            let x = l.at(&t, font, at);
            assert_eq!(x, l.x + t.pen_at(name, at, false, font), "byte {at}");
            assert_eq!(l.device_at(&t, font, at, 1), x, "byte {at}'s glyph");
            let hit = lay.index_at(&t, font, x, l.y + 3);
            assert_eq!(l.at(&t, font, hit), x, "a click at byte {at}'s caret");
        }
    }

    #[test]
    fn a_right_to_left_names_lines_lay_out_in_its_direction() {
        let theme = Theme::default();
        let t = text();
        let font = theme.fonts.size_px;
        let (first, second) = ("سلامسلام", "abc سلام");
        let name = format!("{first} {second}");
        let edit = TextEdit::new(&name, false);
        let wrap = t
            .measure(first, false, font)
            .max(t.measure(second, false, font));
        let lay = edit_layout(&theme, &t, &edit, Cell::square(wrap + EDIT_WRAP_INSET));
        assert_eq!(lay.lines.len(), 2);
        assert!(lay.lines.iter().all(|l| l.rtl == Some(true)));
        let l = &lay.lines[1];
        assert_eq!(l.text, second);
        assert_eq!(
            l.at(&t, font, l.start),
            l.x + l.width - t.measure("abc", false, font),
            "the Latin word draws at the line's right"
        );
    }

    #[test]
    fn a_rename_selection_across_a_change_of_direction_lights_a_box_per_direction() {
        let theme = Theme::default();
        let t = text();
        let font = theme.fonts.size_px;
        let name = "ab سلام";
        let hl = theme.colors.hilight.argb();
        let mut edit = TextEdit::new(name, false);
        edit.set_selection(1, 7);
        let c = draw_cell(
            &theme,
            &t,
            name,
            None,
            false,
            CellMark::default(),
            Some((&edit, Caret::Hidden)),
            None,
        );
        let lay = edit_layout(&theme, &t, &edit, Cell::grown(theme.text));
        let l = &lay.lines[0];
        let boxes = t.selection_boxes(name, 1..7, false, font);
        assert_eq!(boxes.len(), 2);
        let rows = l.y..l.y + lay.step;
        let lit = |x: i32| rows.clone().any(|y| c.get(x, y) == hl);
        for (part, x0, x1) in &boxes {
            assert!((l.x + x0..l.x + x1).all(lit), "{part:?} is lit");
        }
        let gap = l.x + (boxes[0].2 + boxes[1].1) / 2;
        assert!(!lit(gap), "ا and م between the boxes stay unlit");
    }

    #[test]
    fn a_rename_lines_break_lights_past_its_far_edge_when_its_last_letter_draws_mid_line() {
        let theme = Theme::default();
        let t = text();
        let font = theme.fonts.size_px;
        let name = "ab سلام Document";
        let hl = theme.colors.hilight.argb();
        let mut edit = TextEdit::new(name, false);
        // From م, drawn right after "ab ", across the break into the next line.
        edit.set_selection(9, 13);
        let c = draw_cell(
            &theme,
            &t,
            name,
            None,
            false,
            CellMark::default(),
            Some((&edit, Caret::Hidden)),
            None,
        );
        let lay = edit_layout(&theme, &t, &edit, Cell::grown(theme.text));
        let l = &lay.lines[0];
        assert_eq!(l.text, "ab سلام");
        let rows = l.y..l.y + lay.step;
        let lit = |x: i32| rows.clone().any(|y| c.get(x, y) == hl);
        let space = l.x + t.measure("ab", false, font) + t.measure(" ", false, font) / 2;
        assert!(!lit(space), "the space before the Arabic word stays unlit");
        assert!(
            lit(l.x + (l.width + l.run) / 2),
            "the break lights right of the line"
        );
    }

    #[test]
    fn edit_lines_are_the_real_text_at_their_start_through_any_spaces() {
        let theme = Theme::default();
        let t = text();
        for name in [
            " é",
            " é.txt",
            "  lead",
            "trail  ",
            "a  b",
            "New  Text   Document ",
            " é é  é ",
            "Ünïcödé wörds  wrap ácross   lines ",
            "",
        ] {
            let edit = TextEdit::new(name, false);
            let lay = edit_layout(&theme, &t, &edit, Cell::square(CELL));
            let mut next = 0;
            for l in &lay.lines {
                assert_eq!(
                    l.start, next,
                    "{name:?}: each line starts past its predecessor's space"
                );
                assert_eq!(
                    name.get(l.start..l.start + l.text.len()),
                    Some(l.text.as_str()),
                    "{name:?}: the line is the text at its start"
                );
                next = l.start + l.text.len() + 1;
            }
            assert_eq!(next, name.len() + 1, "{name:?}: the lines cover the text");
            for (i, _) in name.char_indices().chain([(name.len(), ' ')]) {
                let mut edit = TextEdit::new(name, false);
                edit.place(i, false);
                draw_cell(
                    &theme,
                    &t,
                    name,
                    None,
                    false,
                    CellMark::default(),
                    Some((&edit, Caret::Shown)),
                    None,
                );
            }
        }
    }

    #[test]
    fn draw_cell_rename_widens_the_canvas_for_a_long_word_and_hides_a_blinked_caret() {
        let theme = Theme::default();
        let t = text();
        let long = "Reasdfghijklmnop";
        let edit = TextEdit::new(long, false);
        let lay = edit_layout(&theme, &t, &edit, Cell::square(CELL));
        assert!(lay.rect.right() > CELL, "the box overflows the cell");
        let c = draw_cell(
            &theme,
            &t,
            long,
            None,
            false,
            CellMark::default(),
            Some((&edit, Caret::Shown)),
            None,
        );
        let extra = (-lay.rect.x).max(lay.rect.right() - CELL);
        assert_eq!(c.width as i32, CELL + 2 * extra);
        let by = ICON_TOP + ICON_PX + 3;
        assert_eq!(c.get(lay.rect.x + extra, by), 0xFF000000);
        assert_eq!(c.get(lay.rect.right() - 1 + extra, by), 0xFF000000);
        let on = draw_cell(
            &theme,
            &t,
            "Re",
            None,
            false,
            CellMark::default(),
            Some((&TextEdit::new("Re", false), Caret::Shown)),
            None,
        );
        let off = draw_cell(
            &theme,
            &t,
            "Re",
            None,
            false,
            CellMark::default(),
            Some((&TextEdit::new("Re", false), Caret::Hidden)),
            None,
        );
        let blacks = |c: &Canvas| {
            (0..CELL)
                .filter(|&x| c.get(x, by + 8) == 0xFF000000)
                .count()
        };
        assert_eq!(blacks(&on), blacks(&off) + 1);
    }

    #[test]
    fn draw_cell_in_keeps_the_rename_box_in_its_room_and_the_icon_on_its_cell() {
        crate::pins::fonts();
        let t = text();
        let name = "Reasdfghijklmnopqrst";
        let edit = TextEdit::new(name, false);
        let mut got = Vec::new();
        for s in [1, 2] {
            let theme = Theme::default().scaled(s);
            let cell = Cell::grown(theme.text);
            let size = cell.w * s;
            let free = edit_layout(&theme, &t, &edit, cell).rect;
            assert!(
                free.x < 0 && free.right() > size,
                "@{s}: the box overflows both sides"
            );
            let centred = draw_cell(
                &theme,
                &t,
                name,
                None,
                false,
                CellMark::default(),
                Some((&edit, Caret::Shown)),
                None,
            );
            let extra = -free.x.min(size - free.right());
            let rooms = [
                ("left", Rect::new(0, 0, 400 * s, 300 * s)),
                ("right", Rect::new(size - 400 * s, 0, 400 * s, 300 * s)),
            ];
            for (edge, room) in rooms {
                let (c, (x0, y0)) = draw_cell_in(
                    &theme,
                    &t,
                    name,
                    None,
                    false,
                    CellMark::default(),
                    (&edit, Caret::Shown),
                    None,
                    Some(room),
                );
                let kept = free.kept_in(room);
                let ox = -x0 * s;
                assert_eq!(y0, 0, "@{s} {edge}: the canvas starts at the cell's top");
                assert!(ox + kept.x >= 0, "@{s} {edge}: the canvas holds the box");
                assert_eq!(
                    c.width as i32,
                    ox + (kept.right().max(size) + s - 1) / s * s,
                    "@{s} {edge}: the canvas ends on the logical px past the box or the cell"
                );
                let by = kept.y + kept.height / 2;
                assert_eq!(
                    c.get(ox + kept.x, by),
                    0xFF000000,
                    "@{s} {edge}: left border"
                );
                assert_eq!(
                    c.get(ox + kept.right() - 1, by),
                    0xFF000000,
                    "@{s} {edge}: right border"
                );
                for y in 0..kept.y {
                    for x in 0..size {
                        assert_eq!(
                            c.get(ox + x, y),
                            centred.get(extra + x, y),
                            "@{s} {edge}: the icon stays on its cell at {x},{y}"
                        );
                    }
                }
                got.push((format!("{edge} @{s}"), fnv(&c)));
            }
        }
        crate::pins::check("controls/desktop_rename_kept", &got);
    }

    #[test]
    fn draw_cell_in_keeps_a_rename_box_widened_by_a_composition_in_its_room() {
        crate::pins::fonts();
        let t = text();
        let edit = TextEdit::new("Notes", false);
        let preedit = Preedit::new("Supercalifragilistic".into(), 20, 20).unwrap();
        let (composed, _, _) = preedit.compose(&edit);
        let mut got = Vec::new();
        for s in [1, 2] {
            let theme = Theme::default().scaled(s);
            let cell = Cell::grown(theme.text);
            let size = cell.w * s;
            let plain = edit_layout(&theme, &t, &edit, cell).rect;
            assert!(
                plain.x >= 0 && plain.right() <= size,
                "@{s}: the committed text fits its cell"
            );
            let lay = edit_layout(&theme, &t, &composed, cell);
            let free = lay.rect;
            assert!(
                free.x < 0 && free.right() > size,
                "@{s}: the composed box overflows both sides"
            );
            let rooms = [
                ("first column", Rect::new(0, 0, 400 * s, 300 * s)),
                (
                    "last column",
                    Rect::new(size - 400 * s, 0, 400 * s, 300 * s),
                ),
            ];
            for (edge, room) in rooms {
                let (c, (x0, _)) = draw_cell_in(
                    &theme,
                    &t,
                    "Notes",
                    None,
                    false,
                    CellMark::default(),
                    (&edit, Caret::Shown),
                    Some(&preedit),
                    Some(room),
                );
                let kept = free.kept_in(room);
                let ox = -x0 * s;
                assert!(
                    ox + kept.x >= 0 && ox + kept.right() <= c.width as i32,
                    "@{s} {edge}: the canvas holds the box"
                );
                let by = kept.y + kept.height / 2;
                for x in [kept.x, kept.right() - 1] {
                    assert_eq!(
                        c.get(ox + x, by),
                        0xFF000000,
                        "@{s} {edge}: the box's border at {x}"
                    );
                }
                let (dx, dy) = (ox + kept.x - free.x, kept.y - free.y);
                let line = &lay.lines[0];
                let end = dx + line.x + line.width;
                let ink = (end - 3 * s..end).any(|x| {
                    (line.y..line.y + lay.step)
                        .any(|y| ![0, 0xFFFFFFFF].contains(&c.get(x, y + dy)))
                });
                assert!(ink, "@{s} {edge}: the composition's last glyph is drawn");
                got.push((format!("{edge} @{s}"), fnv(&c)));
            }
        }
        crate::pins::check("controls/desktop_rename_composing", &got);
    }

    #[test]
    fn wrap_edit_never_cuts_and_grows_past_two_lines() {
        let t = text();
        let font = Theme::default().fonts.size_px;
        let wrap = |name| -> Vec<&str> {
            wrap_edit(&t, name, 67, font)
                .into_iter()
                .map(|r| &name[r])
                .collect()
        };
        assert_eq!(wrap(""), [""]);
        assert_eq!(wrap("Reports"), ["Reports"]);
        let name = "Photos Etc More Words That Never End";
        let lines = wrap(name);
        assert!(lines.len() > 2);
        assert_eq!(lines.join(" "), name);
        let long = "Supercalifragilisticexpialidocious";
        assert_eq!(wrap(long), [long]);
    }

    #[test]
    fn draw_cell_scales_with_theme() {
        let theme = Theme::default().scaled(2);
        let t = text();
        let mut icon = Canvas::new(64, 64);
        icon.fill_rect(Rect::new(0, 0, 64, 64), crate::theme::Color::rgb(1, 2, 3));
        let c = draw_cell(
            &theme,
            &t,
            "Notes",
            Some(&icon),
            false,
            CellMark::default(),
            None,
            None,
        );
        assert_eq!(c.width, 150);
        assert_eq!(c.get(CELL, ICON_TOP * 2 + 1), 0xFF010203);
        assert!(!label_pixels(&c, 2).is_empty());
    }

    #[test]
    fn draw_cell_keeps_translucent_icon_pixels_translucent() {
        let theme = Theme::default();
        let t = text();
        let mut icon = Canvas::new(ICON_PX as u32, ICON_PX as u32);
        icon.pixels.fill(0x8080_8080);
        let c = draw_cell(
            &theme,
            &t,
            "Notes",
            Some(&icon),
            false,
            CellMark::default(),
            None,
            None,
        );
        let ix = (CELL - ICON_PX + 1) / 2;
        assert_eq!(c.get(ix, ICON_TOP), 0x8080_8080);
    }

    #[test]
    fn layout_flows_a_non_square_cell() {
        let cell = Cell {
            w: 150,
            h: 17,
            ..Cell::square(0)
        };
        let area = Rect::new(0, 0, 450, 51); // 3 rows per column, 3 columns
        assert_eq!(rows_per_column(cell, area), 3);
        assert_eq!(columns(cell, area), 3);
        let four = layout(cell, area, 4);
        assert_eq!(four[0], Rect::new(0, 0, 150, 17));
        assert_eq!(four[1], Rect::new(0, 17, 150, 17));
        assert_eq!(four[2], Rect::new(0, 34, 150, 17));
        assert_eq!(four[3], Rect::new(150, 0, 150, 17));
    }

    #[test]
    fn square_cell_matches_the_desktop_grid() {
        let cell = Cell::square(CELL);
        let area = Rect::new(0, 0, 300, 200);
        assert_eq!(rows_per_column(cell, area), 2);
        assert_eq!(columns(cell, area), 4);
        assert_eq!(cell_at(cell, area, 80, 80), (1, 1));
    }

    /// At 200% the grid's cells are 150x112. A widget's saved 100% cell maps to the grown cell
    /// holding its centre and back; at 100% the mapping changes nothing.
    #[test]
    fn a_widgets_saved_cell_maps_to_the_grown_cell_holding_its_centre() {
        let big = Cell::grown(TextUnits::new(22, 11));
        assert_eq!(
            big,
            Cell {
                w: 150,
                h: 112,
                ..Cell::square(0)
            }
        );
        assert_eq!(Cell::grown(TextUnits::default()), Cell::square(CELL));
        for c in 0..12 {
            for r in 0..9 {
                assert_eq!(from_saved(big, to_saved(big, (c, r))), (c, r), "({c}, {r})");
                let square = Cell::square(CELL);
                assert_eq!(from_saved(square, (c, r)), (c, r));
                assert_eq!(to_saved(square, (c, r)), (c, r));
            }
        }
        assert_eq!(from_saved(big, (3, 5)), (1, 3));
    }

    #[test]
    fn saved_icons_keep_their_column_and_row_when_the_text_size_changes() {
        use std::collections::BTreeMap;
        let big = Cell::grown(TextUnits::new(22, 11));
        let small = Cell::square(CELL);
        let area = Rect::new(0, 0, 1920, 1040);
        let none = HashSet::new();
        let names: Vec<String> = (0..11).map(|i| format!("i{i}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut pos = BTreeMap::new();
        let flowed = layout_free(big, area, &names, &pos, &none);
        assert!(pin_flowed(big, area, &names, &flowed, &mut pos));
        let at = |g: Cell, cells: &[Rect]| -> Vec<(i32, i32)> {
            cells.iter().map(|r| cell_at(g, area, r.x, r.y)).collect()
        };
        let packed: Vec<(i32, i32)> = (0..9).map(|r| (0, r)).chain([(1, 0), (1, 1)]).collect();
        assert_eq!(at(big, &flowed), packed, "nine rows of 112 px");
        assert_eq!(
            at(small, &layout_free(small, area, &names, &pos, &none)),
            packed,
            "at 100% the columns stay packed"
        );

        let mut far = names.clone();
        far.push("far");
        pos.insert("far".into(), (20, 3));
        assert_eq!(
            at(small, &layout_free(small, area, &far, &pos, &none))[11],
            (20, 3)
        );
        assert_eq!(
            at(big, &layout_free(big, area, &far, &pos, &none))[11],
            (1, 2),
            "a cell past the twelve columns flows into the first free one"
        );
        assert_eq!(
            pos["far"],
            (20, 3),
            "and comes back when the grid has it again"
        );
    }

    /// At 150% text the cells are 116x95. Six icons an older build saved down the 100% column map
    /// to rows 0, 1, 1, 2, 3, 4 and showed packed in rows 0 to 5; one past the 16 columns and
    /// one under a widget keep their mapped cells.
    #[test]
    fn old_100_percent_cells_convert_to_the_cells_their_icons_showed_in() {
        use std::collections::BTreeMap;
        let mid = Cell::grown(TextUnits::new(17, 11));
        assert_eq!((mid.w, mid.h), (116, 95));
        let area = Rect::new(0, 0, 1920, 1040);
        let names = ["a", "b", "c", "d", "e", "f", "far", "under", "x"];
        let mut pos: BTreeMap<String, (i32, i32)> = (0..6)
            .map(|r| (names[r].to_string(), (0, r as i32)))
            .collect();
        pos.insert("far".into(), (30, 2));
        pos.insert("under".into(), (8, 6));
        pos.insert("x".into(), (3, 0));
        let blocked = HashSet::from([(5, 5)]);
        convert_saved(mid, area, &names, &mut pos, &blocked);
        let column: Vec<(i32, i32)> = (0..6).map(|r| (0, r)).collect();
        assert_eq!(
            names[..6].iter().map(|n| pos[*n]).collect::<Vec<_>>(),
            column
        );
        assert_eq!(pos["x"], (2, 0));
        assert_eq!(
            pos["far"],
            (19, 1),
            "past the grid's end it comes back with a larger grid"
        );
        assert_eq!(
            pos["under"],
            (5, 5),
            "under a widget it comes back when the widget goes"
        );
        let laid = layout_free(mid, area, &names, &pos, &blocked);
        let at = |i: usize| cell_at(mid, area, laid[i].x, laid[i].y);
        assert_eq!((0..6).map(at).collect::<Vec<_>>(), column);
        assert_eq!((at(6), at(7)), ((0, 6), (0, 7)), "both flow meanwhile");
    }

    /// A cell drawn at 200% text is the grown 150x112 with its label set at the grown font: the
    /// icon keeps its 32 px at the top, the name's ink stands under it, taller than at 100%.
    #[test]
    fn a_cell_grows_with_the_text_and_its_label_with_it() {
        let t = TextRenderer::load(&FontConfig::default());
        let ink_rows = |c: &Canvas| {
            (0..c.height as i32)
                .filter(|&y| (0..c.width as i32).any(|x| c.get(x, y) >> 24 > 0x80))
                .collect::<Vec<_>>()
        };
        let small = draw_cell(
            &Theme::default(),
            &t,
            "Notes",
            None,
            false,
            CellMark::default(),
            None,
            None,
        );
        let theme = Theme::default().with_form_text(200);
        let c = draw_cell(
            &theme,
            &t,
            "Notes",
            None,
            false,
            CellMark::default(),
            None,
            None,
        );
        assert_eq!((c.width, c.height), (150, 112));
        let label = |c: &Canvas| {
            let rows = ink_rows(c);
            let below: Vec<i32> = rows.into_iter().filter(|&y| y >= LABEL_TOP).collect();
            below.last().unwrap_or(&0) - below.first().unwrap_or(&0)
        };
        assert!(
            label(&c) > label(&small) * 3 / 2,
            "the label stands {} rows at 200%, {} at 100%",
            label(&c),
            label(&small)
        );
    }

    /// A folder view's Icons cell grows its icon with the text, 64 px at 200%, the label and the
    /// rename box moving down by the icon's growth; at 100% it is the desktop's cell but for the
    /// wider gap of a cut label.
    #[test]
    fn a_folder_cell_grows_its_icon_and_moves_its_label_under_it() {
        assert_eq!(
            Cell::folder(TextUnits::ONE),
            Cell {
                cut_gap: FOLDER_CUT_GAP,
                ..Cell::square(CELL)
            }
        );
        let u = TextUnits::new(22, 11);
        assert_eq!(grid_icon_px(u), 64);
        let (desk, folder) = (Cell::grown(u), Cell::folder(u));
        assert_eq!(
            folder,
            Cell {
                h: desk.h + 32,
                icon: 64,
                cut_gap: FOLDER_CUT_GAP,
                ..desk
            }
        );
        let t = text();
        let theme = Theme::default().with_text_size(200);
        let font = theme.fonts.size_px;
        let label = label_layout(&t, "Notes", font, 1, folder, u).rect;
        let desk_label = label_layout(&t, "Notes", font, 1, desk, u).rect;
        assert_eq!(label.y, desk_label.y + 32);
        let edit = TextEdit::new("Notes", false);
        let (moved, kept) = (
            edit_layout(&theme, &t, &edit, folder),
            edit_layout(&theme, &t, &edit, desk),
        );
        assert_eq!(moved.rect.y, kept.rect.y + 32);
        let mut icon = Canvas::new(64, 64);
        icon.fill_rect(icon.bounds(), Color::rgb(0, 0, 255));
        let mut c = Canvas::new(folder.w as u32, folder.h as u32);
        draw_cell_at(
            &mut c,
            (0, 0),
            folder,
            &theme,
            &t,
            "Notes",
            Some(&icon),
            false,
            CellMark::default(),
            None,
            Ground::Window,
        );
        let blue = Color::rgb(0, 0, 255).argb();
        let rows: Vec<i32> = (0..folder.h)
            .filter(|&y| (0..folder.w).any(|x| c.get(x, y) == blue))
            .collect();
        assert_eq!((rows[0], rows.len()), (ICON_TOP, 64), "the icon's rows");
        let ink = theme.colors.window_text.argb();
        let first_ink = (0..folder.h).find(|&y| (0..folder.w).any(|x| c.get(x, y) == ink));
        assert!(
            first_ink.is_some_and(|y| y >= label.y),
            "the label inks under the icon"
        );
    }

    /// A label's lines keep their ink in every interface at every text size, at scale 2 drawn by
    /// the theme and by the canvas: brackets and `|` hang past the font's descent.
    #[test]
    fn labels_keep_their_ink_at_every_text_size_and_scale() {
        use crate::{interface::Interface, interfaces::theme_for};
        crate::pins::fonts();
        let mut cut = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [100, 125, 150, 175, 200] {
                let base = theme_for(i).with_text_size(pct);
                let t = TextRenderer::load(&base.fonts);
                for name in ["Quarterly [final]|y.txt", "Pictures (jpg)|"] {
                    for picked in [false, true] {
                        let sel = match picked {
                            true => CellMark::selected(true, (0, 0)),
                            false => CellMark::default(),
                        };
                        for (s, by_canvas) in [(1, false), (2, false), (2, true)] {
                            let ((), cuts) = crate::pins::clipped_ink(|| {
                                if by_canvas {
                                    let cell = Cell::grown(base.text);
                                    let mut c = Canvas::with_scale(cell.w as u32, cell.h as u32, s);
                                    draw_cell_at(
                                        &mut c,
                                        (0, 0),
                                        cell,
                                        &base,
                                        &t,
                                        name,
                                        None,
                                        false,
                                        sel,
                                        None,
                                        Ground::Wallpaper,
                                    );
                                } else {
                                    let theme = base.scaled(s);
                                    let t = TextRenderer::load(&theme.fonts);
                                    draw_cell(&theme, &t, name, None, false, sel, None, None);
                                }
                            });
                            cut.extend(
                                cuts.into_iter()
                                    .filter(|c| c.rows > 0)
                                    .map(|c| (i, pct, s, by_canvas, picked, c.text, c.rows)),
                            );
                        }
                    }
                }
            }
        }
        assert_eq!(
            cut,
            Vec::new(),
            "(interface, text size, scale, by the canvas, selected, line, ink rows cut)"
        );
    }

    fn ghost_cell(theme: &Theme, t: &TextRenderer, name: &str) -> Canvas {
        let mut c = draw_cell(theme, t, name, None, false, CellMark::default(), None, None);
        c.fade(1, 2);
        c
    }

    const DESKTOP: Cell = Cell::square(CELL);

    fn holds(img: &Canvas, cell: &Canvas, at: (i32, i32)) -> bool {
        (0..cell.height as i32)
            .all(|y| (0..cell.width as i32).all(|x| img.get(at.0 + x, at.1 + y) == cell.get(x, y)))
    }

    #[test]
    fn a_drag_image_stacks_two_icons_as_they_sit() {
        let (theme, t) = (Theme::default(), text());
        let ghosts = [
            Ghost {
                at: (100, 40),
                name: "a.txt",
                icon: None,
                shortcut: false,
            },
            Ghost {
                at: (175, 40),
                name: "Box",
                icon: None,
                shortcut: false,
            },
        ];
        let (img, grab) = drag_image(&theme, &t, &ghosts, DESKTOP, (150, 50), Ground::Wallpaper)
            .expect("an image");
        assert_eq!((img.width, img.height), (150, 75));
        assert_eq!(grab, (50, 10));
        assert!(holds(&img, &ghost_cell(&theme, &t, "a.txt"), (0, 0)));
        assert!(holds(&img, &ghost_cell(&theme, &t, "Box"), (75, 0)));
    }

    #[test]
    fn a_drag_image_of_three_keeps_the_gaps_between_them() {
        let (theme, t) = (Theme::default(), text());
        let ghosts: Vec<Ghost> = ["one", "two", "three"]
            .iter()
            .enumerate()
            .map(|(i, name)| Ghost {
                at: (8, 8 + 80 * i as i32),
                name,
                icon: None,
                shortcut: false,
            })
            .collect();
        let (img, grab) = drag_image(&theme, &t, &ghosts, DESKTOP, (40, 120), Ground::Wallpaper)
            .expect("an image");
        assert_eq!((img.width, img.height), (75, 235));
        assert_eq!(grab, (32, 112));
        for (i, name) in ["one", "two", "three"].iter().enumerate() {
            assert!(holds(
                &img,
                &ghost_cell(&theme, &t, name),
                (0, 80 * i as i32)
            ));
        }
        assert!((0..75).all(|x| img.get(x, 77) == 0));
    }

    /// At a larger text size each ghost is the grown cell, its label wrapped in the grown width.
    #[test]
    fn a_grown_drag_image_draws_each_ghost_in_the_grown_cell() {
        const EXPECTED: [(u32, (i32, i32)); 2] = [(150, (116, 95)), (200, (150, 112))];
        let name = "Holiday photos from the hills";
        for (pct, size) in EXPECTED {
            let theme = Theme::default().with_text_size(pct);
            let t = TextRenderer::load(&theme.fonts);
            let cell = Cell::grown(theme.text);
            assert_eq!((cell.w, cell.h), size, "{pct}%");
            let ghosts = [
                Ghost {
                    at: (0, 0),
                    name,
                    icon: None,
                    shortcut: false,
                },
                Ghost {
                    at: (0, cell.h),
                    name: "Box",
                    icon: None,
                    shortcut: true,
                },
            ];
            let pointer = (cell.w / 2, cell.h);
            let (img, grab) = drag_image(&theme, &t, &ghosts, cell, pointer, Ground::Wallpaper)
                .expect("an image");
            assert_eq!((img.width as i32, img.height as i32), (cell.w, 2 * cell.h));
            assert_eq!(grab, pointer);
            for (k, g) in ghosts.iter().enumerate() {
                let mut one = Canvas::new(cell.w as u32, cell.h as u32);
                draw_cell_at(
                    &mut one,
                    (0, 0),
                    cell,
                    &theme,
                    &t,
                    g.name,
                    None,
                    g.shortcut,
                    CellMark::default(),
                    None,
                    Ground::Wallpaper,
                );
                one.fade(1, 2);
                assert!(holds(&img, &one, (0, k as i32 * cell.h)), "{pct}%: {k}");
            }
            let label = label_layout(&t, name, theme.fonts.size_px, 1, cell, theme.text);
            assert!(
                label.lines.iter().all(|l| l.width <= cell.w - 4),
                "{pct}%: wrapped in the grown width"
            );
            assert!(
                label.rect.width > CELL,
                "{pct}%: wider than a desktop cell's label"
            );
        }
    }

    /// A 6x6 grid of grown cells dragged from the middle of cell (2, 2).
    #[test]
    fn the_drag_image_square_grows_with_the_text_size_and_keeps_whole_cells() {
        type Px = (i32, i32);
        const EXPECTED: [(u32, Px, Px); 3] = [
            (100, (256, 256), (128, 128)),
            (150, (348, 285), (174, 142)),
            (200, (450, 336), (225, 168)),
        ];
        let name = "Holiday photos from the hills";
        for (pct, size, grab_at) in EXPECTED {
            let theme = Theme::default().with_text_size(pct);
            let t = TextRenderer::load(&theme.fonts);
            let cell = Cell::grown(theme.text);
            let ghosts: Vec<Ghost> = (0..36)
                .map(|i| Ghost {
                    at: (i % 6 * cell.w, i / 6 * cell.h),
                    name,
                    icon: None,
                    shortcut: false,
                })
                .collect();
            let pointer = (cell.w * 5 / 2, cell.h * 5 / 2);
            let (img, grab) = drag_image(&theme, &t, &ghosts, cell, pointer, Ground::Wallpaper)
                .expect("an image");
            assert_eq!((img.width as i32, img.height as i32), size, "{pct}%");
            assert_eq!(grab, grab_at, "{pct}%");
            if pct == 100 {
                continue;
            }
            let mut one = Canvas::new(cell.w as u32, cell.h as u32);
            draw_cell_at(
                &mut one,
                (0, 0),
                cell,
                &theme,
                &t,
                name,
                None,
                false,
                CellMark::default(),
                None,
                Ground::Wallpaper,
            );
            one.fade(1, 2);
            let origin = (pointer.0 - grab.0, pointer.1 - grab.1);
            assert_eq!(origin, (cell.w, cell.h), "{pct}%: starts at cell (1, 1)");
            for (col, row) in (0..3).flat_map(|c| (0..3).map(move |r| (c, r))) {
                assert!(
                    holds(&img, &one, (col * cell.w, row * cell.h)),
                    "{pct}%: cell ({col}, {row}) whole"
                );
            }
        }
    }

    #[test]
    fn a_grown_drag_image_with_no_whole_cell_keeps_the_cut() {
        let theme = Theme::default().with_text_size(200);
        let t = TextRenderer::load(&theme.fonts);
        let cell = Cell::grown(theme.text);
        let ghosts = [Ghost {
            at: (0, 0),
            name: "a.txt",
            icon: None,
            shortcut: false,
        }];
        let (img, grab) = drag_image(
            &theme,
            &t,
            &ghosts,
            cell,
            (cell.w + 200, 10),
            Ground::Wallpaper,
        )
        .expect("an image");
        assert_eq!((img.width as i32, img.height as i32), (cell.w - 94, cell.h));
        assert_eq!(grab, (256, 10));
    }

    #[test]
    fn a_drag_image_is_cut_to_256_px_around_the_pointer() {
        let (theme, t) = (Theme::default(), text());
        let ghosts: Vec<Ghost> = (0..8)
            .map(|i| Ghost {
                at: (75 * i, 0),
                name: "x",
                icon: None,
                shortcut: false,
            })
            .collect();
        let (img, grab) = drag_image(&theme, &t, &ghosts, DESKTOP, (40, 40), Ground::Wallpaper)
            .expect("an image");
        assert_eq!((img.width, img.height), (168, 75));
        assert_eq!(grab, (40, 40));
        let (img, grab) = drag_image(&theme, &t, &ghosts, DESKTOP, (300, 40), Ground::Wallpaper)
            .expect("an image");
        assert_eq!((img.width, img.height), (256, 75));
        assert_eq!(grab, (128, 40));
        assert!(
            drag_image(
                &theme,
                &t,
                &ghosts[..1],
                DESKTOP,
                (1000, 1000),
                Ground::Wallpaper
            )
            .is_none()
        );
        assert!(drag_image(&theme, &t, &[], DESKTOP, (0, 0), Ground::Wallpaper).is_none());
    }

    #[test]
    fn a_rename_selection_at_scale_2_lights_its_glyph_whole_and_leaves_its_neighbour() {
        crate::pins::fonts();
        let theme = Theme::default();
        let (cell, font) = (Cell::grown(theme.text), theme.fonts.size_px);
        let line_h = font as i32 + theme.text.len(3);
        let mut faults = Vec::new();
        for family in ["Tahoma", "DejaVu Sans"] {
            let text = TextRenderer::load(&FontConfig {
                family: vec![family.into()],
                antialias: false,
                ..FontConfig::default()
            });
            let draw = |s: i32, t: &str, sel: std::ops::Range<usize>| {
                let mut edit = TextEdit::new(t, false);
                edit.set_selection(sel.start, sel.end);
                let mut c = Canvas::with_scale(cell.w as u32, cell.h as u32, s);
                let rename = Some((&edit, Caret::Hidden));
                let g = Ground::Wallpaper;
                draw_cell_at(
                    &mut c,
                    (0, 0),
                    cell,
                    &theme,
                    &text,
                    t,
                    None,
                    false,
                    CellMark::default(),
                    rename,
                    g,
                );
                c.pixels
            };
            let geom = |t: &str| {
                let lay = edit_layout(&theme, &text, &TextEdit::new(t, false), cell);
                let l = &lay.lines[0];
                let line = Rect::new(lay.rect.x + 1, l.y, lay.rect.width - 2, line_h);
                (l.x, line, l.y..l.y + line_h)
            };
            let found = crate::paint::selection_faults(
                &text,
                font,
                (cell.w, cell.h),
                crate::paint::ascii_pairs(),
                geom,
                draw,
                theme.colors.hilight_text,
            );
            faults.extend(found.into_iter().map(|f| format!("{family}: {f}")));
        }
        assert!(
            faults.is_empty(),
            "{} faults\n{}",
            faults.len(),
            faults.join("\n")
        );
    }

    /// A rename box's selection keeps every selected glyph's edge on the highlight, left, right,
    /// above and below, with "8605" and "gjpqy" at its lines' starts and ends, Tahoma and DejaVu
    /// Sans at 11 and 13 px, scale 1 and 2.
    #[test]
    fn a_rename_selection_keeps_its_glyphs_edges_on_the_highlight() {
        crate::pins::fonts();
        let mut faults = Vec::new();
        for family in ["Tahoma", "DejaVu Sans"] {
            let text = TextRenderer::load(&FontConfig {
                family: vec![family.into()],
                antialias: false,
                ..FontConfig::default()
            });
            for px in [11, 13] {
                let mut theme = Theme::default();
                theme.fonts.size_px = px;
                let cell = Cell::grown(theme.text);
                let (w, h) = (cell.w, cell.h);
                let line_h = px as i32 + theme.text.len(3);
                for s in [1, 2] {
                    let draw = |t: &str, sel: std::ops::Range<usize>| {
                        let mut edit = TextEdit::new(t, false);
                        edit.set_selection(sel.start, sel.end);
                        let mut c = Canvas::with_scale(w as u32, h as u32, s);
                        let rename = Some((&edit, Caret::Hidden));
                        let g = Ground::Wallpaper;
                        draw_cell_at(
                            &mut c,
                            (0, 0),
                            cell,
                            &theme,
                            &text,
                            t,
                            None,
                            false,
                            CellMark::default(),
                            rename,
                            g,
                        );
                        c.pixels
                    };
                    for t in ["8605", "gjpqy", "8605 gjpqy", "gjpqy 8605"] {
                        let lay = edit_layout(&theme, &text, &TextEdit::new(t, false), cell);
                        let r = lay.rect;
                        let room = Rect::new(r.x + 1, r.y + 1, r.width - 2, r.height - 2);
                        let plain = draw(t, 0..0);
                        let words = std::iter::once(0..t.len()).chain(
                            (t.find(' ').into_iter()).flat_map(|sp| [0..sp, sp + 1..t.len()]),
                        );
                        for sel in words {
                            let selected = draw(t, sel.clone());
                            let rows: Vec<crate::paint::SelectedRow> = (lay.lines.iter())
                                .map(|l| {
                                    let a = sel.start.clamp(l.start, l.start + l.text.len());
                                    let b = sel.end.clamp(a, l.start + l.text.len());
                                    let line = Rect::new(r.x + 1, l.y, r.width - 2, line_h);
                                    (l.text.as_str(), a - l.start..b - l.start, l.x, line)
                                })
                                .collect();
                            let lost = crate::paint::lost_selected_ink(
                                &text,
                                px,
                                (w, h),
                                &rows,
                                room,
                                s,
                                (&plain, &selected),
                                theme.colors.hilight_text,
                            );
                            if !lost.is_empty() {
                                faults.push(format!(
                                    "{family} {px} px @{s} {t:?} {sel:?}: {} px, first {:?}",
                                    lost.len(),
                                    lost[0]
                                ));
                            }
                        }
                    }
                }
            }
        }
        assert!(
            faults.is_empty(),
            "{} faults\n{}",
            faults.len(),
            faults.join("\n")
        );
    }

    /// Without the focus the rename box draws as its caret alone: the selection hides until the
    /// focus comes back.
    #[test]
    fn an_unfocused_rename_box_hides_its_selection() {
        crate::pins::fonts();
        let theme = Theme::default();
        let t = text();
        let mut edit = TextEdit::new("Notes", false);
        edit.set_selection(0, 5);
        let draw = |edit: &TextEdit, caret| {
            let rename = Some((edit, caret));
            draw_cell(
                &theme,
                &t,
                "Notes",
                None,
                false,
                CellMark::default(),
                rename,
                None,
            )
        };
        let away = draw(&edit, Caret::Unfocused);
        assert!(
            away.pixels != draw(&edit, Caret::Hidden).pixels,
            "focused, the selection shows"
        );
        let mut collapsed = edit.clone();
        collapsed.set_selection(edit.caret(), edit.caret());
        assert!(
            away.pixels == draw(&collapsed, Caret::Unfocused).pixels,
            "unfocused, it is hidden"
        );
    }

    #[test]
    fn access_lists_each_icon_down_the_columns_with_its_kind_selection_and_focus() {
        use crate::access::ROOT;
        let mut tree = Tree::new(access::node(Role::Pane, Rect::new(0, 0, 800, 600)));
        let names = ["Recycle Bin", "diary", "todo"];
        let kinds = ["System Folder", "Text Document", ""];
        let at = [(0, 0), (CELL, 0), (0, CELL)];
        let icons: Vec<AccessIcon<&&str>> = (names.iter().enumerate())
            .map(|(i, n)| AccessIcon {
                key: n,
                label: n,
                kind: kinds[i],
                cell: Rect::new(at[i].0, at[i].1, CELL, CELL),
            })
            .collect();
        let selection = crate::selection::Selection {
            set: [1, 2].into(),
            focus: Some(2),
            anchor: Some(1),
            placed: false,
        };
        let t = text();
        let area = Rect::new(0, 0, 800, 570);
        let focus = access(
            &mut tree, ROOT, area, "Desktop", &icons, &selection, None, &t, 11,
        );
        let list = tree.find(Role::ListBox, "Desktop").expect("the list");
        assert!(tree.get(list).is_some_and(|n| n.is_multiselectable()));
        let options: Vec<_> = (tree.get(list).expect("list").children().iter())
            .map(|&id| tree.get(id).expect("an option"))
            .collect();
        let read: Vec<_> = (options.iter())
            .map(|n| (n.label().unwrap_or(""), n.description(), n.is_selected()))
            .collect();
        assert_eq!(
            read,
            [
                ("Recycle Bin", Some("System Folder"), Some(false)),
                ("todo", None, Some(true)),
                ("diary", Some("Text Document"), Some(true)),
            ]
        );
        for n in &options {
            for a in [Action::Focus, Action::Click, Action::ShowContextMenu] {
                assert!(n.supports_action(a), "{:?} offers {a:?}", n.label());
            }
        }
        assert_eq!(Some(focus), tree.find(Role::ListBoxOption, "todo"));
        let heard: Vec<_> = (tree.get(list).expect("list").children().iter())
            .map(|&id| crate::access::heard_place(&tree, id))
            .collect();
        assert_eq!(
            heard,
            [(Some(1), Some(3)), (Some(2), Some(3)), (Some(3), Some(3))],
            "each icon is heard as its place down the columns of 3"
        );

        let mut tree = Tree::new(access::node(Role::Pane, Rect::new(0, 0, 800, 600)));
        let edit = TextEdit::new("diary.txt", false);
        let r = Rect::new(CELL - 3, 40, 90, 17);
        let focus = access(
            &mut tree,
            ROOT,
            area,
            "Desktop",
            &icons,
            &selection,
            Some((1, &edit, r)),
            &t,
            11,
        );
        let field = tree.get(focus).expect("the rename field");
        assert_eq!(field.role(), Role::TextInput);
        assert_eq!(
            field.bounds(),
            Some(access::bounds(r)),
            "the field covers the box it is given"
        );
    }
}
