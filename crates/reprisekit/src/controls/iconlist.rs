//! The icon list of a Change Icon box: 32 px icons in 36x44 cells, four to a
//! column, columns scrolling sideways under a horizontal bar. In a [`Flow::Grid`]
//! the cells run row by row instead and wrap, with no bar. The host owns what the
//! icons stand for and resolves their pictures.

use crate::access::{self, Tree, accesskit};
use crate::classic::widgets::{BarHit, ScrollHit, ScrollParts, bar_hit, scrollbar_parts};
use crate::controls::metrics::ControlMetrics;
use crate::controls::scrollbar::ThumbDrag;
use crate::look::Paint;
use crate::look::widgets::{draw_field_frame, draw_hscrollbar};
use crate::pointer::{Axis, Lit};
use crate::raster::{Canvas, Rect};
use crate::theme::TextUnits;
use accesskit::{NodeId, Role};

pub const CELL_W: i32 = 36;
pub const CELL_H: i32 = 44;
pub const ROWS: usize = 4;
const ICON_DX: i32 = 2;
const ICON_DY: i32 = 6;
const BAR_GAP: i32 = 2;
/// The space round a [`Flow::Grid`] cell's icon.
pub const GRID_PAD: i32 = 4;
/// The list's frame, on each side.
const FRAME: i32 = 2;

/// How the cells run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Flow {
    /// [`ROWS`] cells to a column, the columns scrolling sideways under a bar.
    #[default]
    Columns,
    /// Square cells holding an `icon` px icon and [`GRID_PAD`] round it, row by row across the
    /// list and wrapping, with no bar: the host makes the list tall enough for every row.
    Grid { icon: i32 },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct IconList {
    pub names: Vec<String>,
    pub icons: Vec<Option<Canvas>>,
    pub selected: Option<usize>,
    pub left: usize,
    pub flow: Flow,
    /// The cell the arrow keys stand on in a list whose arrows leave the pick alone, for Space
    /// or a press to pick; None in a list whose arrows move the pick.
    pub keyed: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub frame: Rect,
    pub cells: Rect,
    pub bar: Rect,
    pub cols: usize,
    /// A cell's size and its icon's offset in it.
    pub cell: (i32, i32),
    pub icon: (i32, i32),
}

/// A [`Flow::Columns`] list's layout in `r`.
pub fn layout(r: Rect, cm: &ControlMetrics) -> Layout {
    layout_grown(Flow::Columns, r, cm, TextUnits::ONE)
}

/// [`layout`] for `flow` with the cells and the icons' offsets grown by `u`, for a list whose
/// host hands it icons grown by `u`.
pub fn layout_grown(flow: Flow, r: Rect, cm: &ControlMetrics, u: TextUnits) -> Layout {
    let inner = r.inset(FRAME);
    if let Flow::Grid { icon } = flow {
        let side = u.len(icon + 2 * GRID_PAD);
        return Layout {
            frame: r,
            cells: inner,
            bar: Rect::default(),
            cols: (inner.width / side).max(1) as usize,
            cell: (side, side),
            icon: (u.len(GRID_PAD), u.len(GRID_PAD)),
        };
    }
    let cell = (u.len(CELL_W), u.len(CELL_H));
    let bar_y = inner.y + ROWS as i32 * cell.1 + BAR_GAP;
    let bar = Rect::new(inner.x, bar_y, inner.width, cm.scroll);
    let cells = Rect::new(inner.x, inner.y, inner.width, bar_y - inner.y);
    Layout {
        frame: r,
        cells,
        bar,
        cols: (inner.width / cell.0).max(1) as usize,
        cell,
        icon: (u.len(ICON_DX), u.len(ICON_DY)),
    }
}

/// The height a list `h` px tall at 100% takes with its cells grown by `u` and its bar
/// `bar_growth` px thicker: its frame keeps its size.
pub fn grown_height(h: i32, u: TextUnits, bar_growth: i32) -> i32 {
    let rows = ROWS as i32 * CELL_H;
    h - rows + u.len(rows) + bar_growth
}

/// The width or height a [`Flow::Grid`] list `len` px across at 100% takes with its cells grown
/// by `u`: every whole cell grows as [`layout_grown`] grows it, so the cells that fit at 100%
/// still fit, and the frame keeps its size.
pub fn grid_grown(len: i32, icon: i32, u: TextUnits) -> i32 {
    let side = icon + 2 * GRID_PAD;
    let inner = len - 2 * FRAME;
    let n = inner / side;
    n * u.len(side) + u.len(inner - n * side) + 2 * FRAME
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Cell(usize),
    Bar(BarHit),
}

impl IconList {
    pub fn new(
        names: Vec<String>,
        icons: Vec<Option<Canvas>>,
        selected: Option<usize>,
    ) -> IconList {
        IconList {
            names,
            icons,
            selected,
            left: 0,
            flow: Flow::Columns,
            keyed: None,
        }
    }

    pub fn columns(&self) -> usize {
        self.names.len().div_ceil(ROWS)
    }

    pub fn picked(&self) -> Option<&str> {
        self.selected
            .and_then(|i| self.names.get(i))
            .map(String::as_str)
    }

    pub fn pick(&mut self, name: &str) -> bool {
        match self.names.iter().position(|n| n == name) {
            Some(i) => {
                self.selected = Some(i);
                true
            }
            None => false,
        }
    }

    /// Takes the icons in `gone` off the list, the picked one kept and still picked. A pick in
    /// view stays in view; a view scrolled away from the pick stays where it is.
    pub fn drop_names(&mut self, gone: &[String], lay: &Layout) {
        let shown = self.selected.is_some_and(|i| self.in_view(i, lay));
        let picked = self.picked().map(str::to_string);
        let keep = |n: &String| !gone.contains(n) || picked.as_ref() == Some(n);
        let (names, icons) = (self.names.drain(..).zip(self.icons.drain(..)))
            .filter(|(n, _)| keep(n))
            .unzip();
        (self.names, self.icons) = (names, icons);
        self.selected = picked.and_then(|p| self.names.iter().position(|n| *n == p));
        self.left = self.left.min(self.columns().saturating_sub(lay.cols));
        if shown {
            self.follow(lay);
        }
    }

    fn in_view(&self, k: usize, lay: &Layout) -> bool {
        self.flow != Flow::Columns || (self.left..self.left + lay.cols).contains(&(k / ROWS))
    }

    /// Scrolls the keyed cell, else the pick, into view.
    pub fn follow(&mut self, lay: &Layout) {
        if let Some(i) = self.keyed.or(self.selected) {
            self.reveal(i, lay);
        }
    }

    /// Scrolls cell `k` into view, the pick left alone. True when the view moved.
    pub fn reveal(&mut self, k: usize, lay: &Layout) -> bool {
        if self.flow != Flow::Columns || k >= self.names.len() {
            return false;
        }
        let col = k / ROWS;
        let to = if col < self.left {
            col
        } else if col >= self.left + lay.cols {
            col + 1 - lay.cols
        } else {
            self.left
        };
        let moved = to != self.left;
        self.left = to;
        moved
    }

    /// Moves the pick, or the [`IconList::keyed`] cell, a cell along `key`; a key off the list's
    /// edge keeps it.
    pub fn step(&mut self, key: Step, lay: &Layout) -> bool {
        let n = self.names.len();
        if n == 0 {
            return false;
        }
        let cur = self.keyed.or(self.selected).unwrap_or(0);
        let (down, across) = match self.flow {
            Flow::Columns => (1, ROWS),
            Flow::Grid { .. } => (lay.cols, 1),
        };
        let back = |by: usize| cur.checked_sub(by).unwrap_or(cur);
        let on = |by: usize| if cur + by < n { cur + by } else { cur };
        let to = match key {
            Step::Up => back(down),
            Step::Down => on(down),
            Step::Left => back(across),
            Step::Right => on(across),
            Step::Home => 0,
            Step::End => n - 1,
        };
        let at = match self.keyed {
            Some(_) => &mut self.keyed,
            None => &mut self.selected,
        };
        let moved = *at != Some(to);
        *at = Some(to);
        moved
    }

    /// Picks the [`IconList::keyed`] cell. True when the pick moved.
    pub fn pick_keyed(&mut self) -> bool {
        let moved = self.keyed.is_some() && self.selected != self.keyed;
        if moved {
            self.selected = self.keyed;
        }
        moved
    }

    pub fn scroll(&mut self, by: i64, lay: &Layout) -> bool {
        let to = self.scrolled(by, lay);
        let moved = to != self.left;
        self.left = to;
        moved
    }

    fn scrolled(&self, by: i64, lay: &Layout) -> usize {
        if self.flow != Flow::Columns {
            return self.left;
        }
        let max = self.columns().saturating_sub(lay.cols);
        (self.left as i64 + by).clamp(0, max as i64) as usize
    }

    pub fn can_scroll(&self, right: bool, lay: &Layout) -> bool {
        self.scrolled(if right { 1 } else { -1 }, lay) != self.left
    }

    /// Cell `k`'s rect where it shows, `None` when it is scrolled out of the cells.
    pub fn cell_rect(&self, lay: &Layout, k: usize) -> Option<Rect> {
        let r = self.cell_at(lay, k);
        (r.x >= lay.cells.x && r.x < lay.cells.right() && r.y < lay.cells.bottom()).then_some(r)
    }

    /// Cell `k`'s rect, left or right of the cells when it is scrolled out.
    fn cell_at(&self, lay: &Layout, k: usize) -> Rect {
        let (col, row) = match self.flow {
            Flow::Columns => ((k / ROWS) as i32 - self.left as i32, k % ROWS),
            Flow::Grid { .. } => ((k % lay.cols) as i32, k / lay.cols),
        };
        let (w, h) = lay.cell;
        Rect::new(lay.cells.x + col * w, lay.cells.y + row as i32 * h, w, h)
    }

    fn parts(&self, lay: &Layout, cm: &ControlMetrics) -> ScrollParts {
        let total = self.columns();
        scrollbar_parts(lay.bar, 1, self.left, lay.cols, total, true, cm.thumb_min)
    }

    pub fn hit(&self, lay: &Layout, cm: &ControlMetrics, x: i32, y: i32) -> Option<Hit> {
        if lay.bar.contains(x, y) {
            return match bar_hit(&self.parts(lay, cm), x, y, true) {
                BarHit::Track => None,
                b => Some(Hit::Bar(b)),
            };
        }
        if !lay.cells.contains(x, y) {
            return None;
        }
        let col = ((x - lay.cells.x) / lay.cell.0) as usize;
        let row = ((y - lay.cells.y) / lay.cell.1) as usize;
        let k = match self.flow {
            Flow::Columns if row < ROWS => (col + self.left) * ROWS + row,
            Flow::Grid { .. } if col < lay.cols => row * lay.cols + col,
            _ => return None,
        };
        (k < self.names.len()).then_some(Hit::Cell(k))
    }

    /// A press on `hit`: a cell is picked, an arrow or the track scrolls, and a press on the
    /// thumb grabs it in `thumb`. True when the pick or the view moved.
    pub fn press(&mut self, hit: Hit, lay: &Layout, thumb: &mut ThumbDrag) -> bool {
        match hit {
            Hit::Cell(k) => {
                let moved = self.selected != Some(k) || self.keyed.is_some_and(|c| c != k);
                self.selected = Some(k);
                if self.keyed.is_some() {
                    self.keyed = Some(k);
                }
                moved
            }
            Hit::Bar(b) => {
                let by = thumb.press(Axis::Horizontal, b).by(1, lay.cols as i64);
                self.scroll(by, lay)
            }
        }
    }

    /// The pointer at `x` with the thumb held in `thumb`: the columns follow it. True when the
    /// view moved.
    pub fn drag_bar(
        &mut self,
        lay: &Layout,
        cm: &ControlMetrics,
        thumb: &ThumbDrag,
        x: i32,
    ) -> bool {
        let parts = self.parts(lay, cm);
        let Some(to) = thumb.pos(Axis::Horizontal, &parts, (x, 0), lay.cols, self.columns()) else {
            return false;
        };
        let moved = to != self.left;
        self.left = to;
        moved
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
}

/// Draws `list` with its bar's part `lit` under the pointer.
pub fn draw(
    c: &mut Canvas,
    p: &Paint,
    list: &IconList,
    lay: &Layout,
    cue: bool,
    lit: Lit<ScrollHit>,
) {
    let Paint { cs, s, .. } = *p;
    c.fill_rect(lay.frame.scaled(s), cs.window);
    draw_field_frame(c, p, lay.frame.scaled(s), cs.window);
    debug_assert!(
        list.flow == Flow::Columns
            || list.names.len().div_ceil(lay.cols) as i32 * lay.cell.1 <= lay.cells.height,
        "a grid list holds every row"
    );
    let clip = lay.cells.scaled(s);
    let ringed = list.keyed.or(list.selected);
    let (first, last) = match list.flow {
        Flow::Columns => (list.left * ROWS, (list.left + lay.cols + 1) * ROWS),
        Flow::Grid { .. } => (0, list.names.len()),
    };
    for k in first..last.min(list.names.len()) {
        let Some(r) = list.cell_rect(lay, k) else {
            continue;
        };
        let r = r.scaled(s);
        let picked = list.selected == Some(k);
        if picked {
            c.fill_rect(r.intersect(&clip), cs.hilight);
        }
        if let Some(Some(icon)) = list.icons.get(k) {
            let icon = &*crate::icon::on_ground(icon, cs.window, cs.window_text, s);
            c.blit_over_clipped(r.x + lay.icon.0 * s, r.y + lay.icon.1 * s, icon, clip);
        }
        if cue && ringed == Some(k) {
            let ink = if picked {
                cs.hilight_text
            } else {
                cs.window_text
            };
            crate::classic::widgets::draw_focus_ring(c, r.intersect(&clip), s, ink);
        }
    }
    if list.flow != Flow::Columns {
        return;
    }
    draw_hscrollbar(
        c,
        p,
        lay.bar.scaled(s),
        list.left,
        lay.cols,
        list.columns(),
        lit,
    );
}

/// The list's node and the one that takes the focus: the [`IconList::keyed`] cell's, else the
/// list's.
pub fn access(
    list: &IconList,
    lay: &Layout,
    tree: &mut Tree,
    parent: NodeId,
    key: impl std::hash::Hash + Copy,
) -> (NodeId, NodeId) {
    let mut n = access::node(Role::ListBox, lay.frame);
    access::focusable(&mut n, true);
    if list.flow != Flow::Columns {
        n.set_size_of_set(list.names.len());
    }
    let id = tree.push(parent, (key, "list"), n);
    let mut focus = id;
    for (k, name) in list.names.iter().enumerate() {
        let file = name
            .starts_with('/')
            .then(|| tr!("iconlist-picture-from-a-file"));
        let name = file.as_ref().unwrap_or(name);
        let mut o = access::titled(Role::ListBoxOption, list.cell_at(lay, k), name);
        o.set_selected(list.selected == Some(k));
        if list.flow != Flow::Columns {
            o.set_position_in_set(k);
        }
        let cell = tree.push(id, (key, k), o);
        if list.keyed == Some(k) {
            focus = cell;
        }
    }
    (id, focus)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(n: usize) -> IconList {
        IconList::new(
            (0..n).map(|i| format!("i{i}")).collect(),
            vec![None; n],
            Some(0),
        )
    }

    #[test]
    fn the_cells_run_down_the_columns() {
        let cm = ControlMetrics::CLASSIC;
        let lay = layout(Rect::new(11, 77, 267, 198), &cm);
        assert_eq!(lay.cells, Rect::new(13, 79, 263, 178));
        assert_eq!(lay.bar, Rect::new(13, 257, 263, 16));
        assert_eq!(lay.cols, 7);
        let l = list(40);
        assert_eq!(l.cell_rect(&lay, 0), Some(Rect::new(13, 79, 36, 44)));
        assert_eq!(l.cell_rect(&lay, 1), Some(Rect::new(13, 123, 36, 44)));
        assert_eq!(l.cell_rect(&lay, 4), Some(Rect::new(49, 79, 36, 44)));
        assert_eq!(l.hit(&lay, &cm, 50, 124), Some(Hit::Cell(5)));
        assert_eq!(l.columns(), 10);
    }

    #[test]
    fn the_keys_move_the_pick_and_the_view_follows() {
        let lay = layout(Rect::new(0, 0, 267, 198), &ControlMetrics::CLASSIC);
        let mut l = list(40);
        assert!(l.step(Step::Down, &lay));
        assert_eq!(l.selected, Some(1));
        assert!(l.step(Step::Right, &lay));
        assert_eq!(l.selected, Some(5));
        assert!(l.step(Step::End, &lay));
        l.follow(&lay);
        assert_eq!((l.selected, l.left), (Some(39), 3));
        assert!(l.press(Hit::Bar(BarHit::Back), &lay, &mut ThumbDrag::default()));
        assert_eq!(l.left, 2);
        assert!(l.pick("i7"));
        assert_eq!(l.picked(), Some("i7"));
    }

    #[test]
    fn a_grid_wraps_its_cells_row_by_row_with_no_bar() {
        let cm = ControlMetrics::CLASSIC;
        let flow = Flow::Grid { icon: 48 };
        let lay = layout_grown(flow, Rect::new(10, 20, 228, 116), &cm, TextUnits::ONE);
        assert_eq!((lay.cols, lay.cell, lay.icon), (4, (56, 56), (4, 4)));
        assert_eq!(lay.bar, Rect::default(), "no bar");
        let mut l = IconList { flow, ..list(8) };
        assert_eq!(l.cell_rect(&lay, 0), Some(Rect::new(12, 22, 56, 56)));
        assert_eq!(l.cell_rect(&lay, 5), Some(Rect::new(68, 78, 56, 56)));
        assert_eq!(l.hit(&lay, &cm, 70, 80), Some(Hit::Cell(5)));
        assert_eq!(l.hit(&lay, &cm, 236, 30), None, "past the last column");
        assert!(l.step(Step::Down, &lay));
        assert_eq!(l.selected, Some(4));
        assert!(!l.step(Step::Down, &lay), "the last row keeps the pick");
        assert!(l.step(Step::Right, &lay));
        assert_eq!(l.selected, Some(5));
        assert!(!l.scroll(1, &lay));
        assert_eq!(grid_grown(228, 48, TextUnits::new(22, 11)), 452);

        let mut tree = Tree::window("", (300, 200));
        access(&l, &lay, &mut tree, access::ROOT, "grid");
        let sixth = tree.find(Role::ListBoxOption, "i5").unwrap();
        assert_eq!(crate::access::heard_place(&tree, sixth), (Some(6), Some(8)));
    }

    /// A grid of five pictures, the second picked and cued, in Classic and Blue at scale 1
    /// and 2: the frame, the pick's fill and ring, and no bar; keyed on the fourth, the ring
    /// moves there in window text.
    #[test]
    fn a_grid_draws_its_pictures_and_pick() {
        use crate::interface::Interface;
        use crate::theme::Color;
        let flow = Flow::Grid { icon: 16 };
        let r = Rect::new(0, 0, 3 * 24 + 4, 2 * 24 + 4);
        let mut got = Vec::new();
        for look in [Interface::Classic, Interface::Blue] {
            let theme = crate::interfaces::theme_for(look);
            for s in [1, 2] {
                let icons = (0..5u8)
                    .map(|i| {
                        let mut c = Canvas::new(16 * s as u32, 16 * s as u32);
                        c.fill_rect(c.bounds(), Color::rgb(40 * i, 120, 200 - 30 * i));
                        Some(c)
                    })
                    .collect();
                let l = IconList {
                    flow,
                    ..IconList::new((0..5).map(|i| format!("i{i}")).collect(), icons, Some(1))
                };
                let lay = layout_grown(flow, r, &theme.controls(), TextUnits::ONE);
                let keyed = IconList {
                    keyed: Some(3),
                    ..l.clone()
                };
                for (case, l) in [("", &l), (" keyed", &keyed)] {
                    let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
                    draw(&mut c, &Paint { s, ..theme.paint() }, l, &lay, true, None);
                    got.push((format!("{look:?} {s}{case}"), crate::pins::fnv(&c)));
                }
            }
        }
        crate::pins::check("iconlist_grid", &got);
    }

    #[test]
    fn a_keyed_list_moves_its_keys_alone_and_picks_on_space_or_a_press() {
        let flow = Flow::Grid { icon: 48 };
        let r = Rect::new(0, 0, 228, 116);
        let lay = layout_grown(flow, r, &ControlMetrics::CLASSIC, TextUnits::ONE);
        let mut l = IconList {
            flow,
            keyed: Some(0),
            selected: None,
            ..list(8)
        };
        assert!(l.step(Step::Right, &lay));
        assert!(l.step(Step::Down, &lay));
        assert_eq!((l.keyed, l.selected), (Some(5), None));
        assert!(l.pick_keyed());
        assert_eq!(l.selected, Some(5));
        assert!(!l.pick_keyed(), "picked already");
        assert!(l.press(Hit::Cell(2), &lay, &mut ThumbDrag::default()));
        assert_eq!((l.keyed, l.selected), (Some(2), Some(2)));
    }

    #[test]
    fn dropped_names_leave_the_list_and_the_pick_stays() {
        let lay = layout(Rect::new(0, 0, 267, 198), &ControlMetrics::CLASSIC);
        let mut l = list(40);
        l.left = 9;
        assert!(l.pick("i7"));
        let gone: Vec<String> = (0..32).map(|i| format!("i{i}")).collect();
        l.drop_names(&gone, &lay);
        let names: Vec<&str> = l.names.iter().map(String::as_str).collect();
        assert_eq!(
            names,
            ["i7", "i32", "i33", "i34", "i35", "i36", "i37", "i38", "i39"]
        );
        assert_eq!(l.icons.len(), 9);
        assert_eq!(l.picked(), Some("i7"));
        assert_eq!(l.left, 0, "the view stays on the list");
    }

    #[test]
    fn dropped_names_leave_the_view_full_and_on_the_pick() {
        let lay = layout(Rect::new(0, 0, 267, 198), &ControlMetrics::CLASSIC);
        let mut l = list(80);
        l.left = 13;
        assert!(l.pick("i79"));
        let gone: Vec<String> = (0..31).map(|i| format!("i{i}")).collect();
        l.drop_names(&gone, &lay);
        assert_eq!(l.columns(), 13);
        assert_eq!(l.left, 6, "the last 7 columns fill the view");
        assert!(
            l.cell_rect(&lay, l.selected.unwrap()).is_some(),
            "the pick is in view"
        );
    }

    #[test]
    fn a_view_scrolled_off_the_pick_stays_put_as_names_land_or_drop() {
        let lay = layout(Rect::new(0, 0, 267, 198), &ControlMetrics::CLASSIC);
        let mut l = list(80);
        l.left = 5;
        l.drop_names(&[], &lay);
        assert_eq!(l.left, 5, "a landing that drops nothing keeps the view");
        let gone: Vec<String> = (70..80).map(|i| format!("i{i}")).collect();
        l.drop_names(&gone, &lay);
        assert_eq!(l.left, 5, "names dropped past the view keep it");
        assert_eq!(l.picked(), Some("i0"));
    }
}
