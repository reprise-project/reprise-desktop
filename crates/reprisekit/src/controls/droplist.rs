//! The list a single-line field drops under itself while it takes the keyboard: rows of text, one
//! lit by Up, Down or the pointer, scrolled by the wheel, drawn in the look's drop list frame.
//! [`crate::controls::pathcomplete`] lists a path's matches in one, and
//! [`crate::controls::searchterms`] a search box's terms.

use crate::access::{self, Tree, accesskit};
use crate::controls::combo::{self, ListItem};
use crate::controls::hosted::{Anchor, Hosted, Spot};
use crate::look::Paint;
use crate::metrics::ControlMetrics;
use crate::raster::{Canvas, Rect};
use crate::text::TextRenderer;
use accesskit::{Node, NodeId, Role};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropList {
    rows: Vec<String>,
    /// The highlighted row; none until Up, Down or the pointer lights one.
    hot: Option<usize>,
    /// The pointer lit [`DropList::hot`]: it goes out when the pointer leaves the rows, and a press
    /// takes it but Enter does not, for the list can open under a pointer that rests there.
    pointer: bool,
    /// The first row in view as the wheel left it; Up and Down bring the highlight back in view.
    first: usize,
    /// Up or Down moved the highlight since the wheel last turned.
    follow: bool,
    /// The list's corner where a host showing it on a popup put it.
    pub list_at: Option<(i32, i32)>,
    /// A host shows the list on a popup: the owner's draw leaves it out.
    pub hosted: bool,
    /// The least width the list takes, logical px ([`rows_need`]); a list wider than its field
    /// ends at the field's right edge.
    pub min_width: i32,
}

impl Default for DropList {
    fn default() -> DropList {
        DropList {
            rows: Vec::new(),
            hot: None,
            pointer: false,
            first: 0,
            follow: true,
            list_at: None,
            hosted: false,
            min_width: 0,
        }
    }
}

impl DropList {
    pub fn is_open(&self) -> bool {
        !self.rows.is_empty()
    }

    pub fn rows(&self) -> &[String] {
        &self.rows
    }

    /// The highlighted row.
    pub fn hot(&self) -> Option<usize> {
        self.hot
    }

    /// Whether Up or Down lit the highlighted row, as opposed to the pointer.
    pub fn key_lit(&self) -> bool {
        self.hot.is_some() && !self.pointer
    }

    /// Closes the list: no rows, nothing lit, and a list opened again hangs under its field.
    pub fn clear(&mut self) {
        let (hosted, min_width) = (self.hosted, self.min_width);
        *self = DropList {
            hosted,
            min_width,
            ..DropList::default()
        };
    }

    /// New rows, nothing lit; a popup's place stays while rows show.
    pub fn set_rows(&mut self, rows: Vec<String>) {
        let at = self.list_at;
        self.clear();
        self.rows = rows;
        if self.is_open() {
            self.list_at = at;
        }
    }

    /// Down lights the next row (the first when none is), Up the one before (none past the
    /// first), each keeping it in view. False while closed.
    pub fn step(&mut self, down: bool) -> bool {
        if !self.is_open() {
            return false;
        }
        self.follow = true;
        self.pointer = false;
        self.hot = match down {
            true => Some(self.hot.map_or(0, |i| (i + 1).min(self.rows.len() - 1))),
            false => self.hot.and_then(|i| i.checked_sub(1)),
        };
        true
    }

    /// The pointer over row `Some(i)` lights it, or leaves it lit as it was; off the rows (`None`) a
    /// highlight the pointer put there goes out, one Up or Down put there stays. Returns whether the
    /// highlight moved.
    pub fn hover(&mut self, row: Option<usize>) -> bool {
        match row {
            Some(i) if i < self.rows.len() && self.hot != Some(i) => {
                self.hot = Some(i);
                self.pointer = true;
                true
            }
            Some(_) => false,
            None if std::mem::take(&mut self.pointer) => self.hot.take().is_some(),
            None => false,
        }
    }

    /// The first row in view when `rows` show: where the wheel left it, moved as little as
    /// keeping a highlight Up or Down moved in view needs.
    pub fn top(&self, rows: usize) -> usize {
        let rows = rows.max(1);
        let top = self.first.min(self.rows.len().saturating_sub(rows));
        match self.hot.filter(|_| self.follow) {
            Some(h) if h < top => h,
            Some(h) if h >= top + rows => h + 1 - rows,
            _ => top,
        }
    }

    /// The wheel turned `lines` rows (down is positive) while `rows` show: true when the list
    /// scrolls (it has more rows than show), so the host keeps the wheel from what lies under it.
    pub fn wheel(&mut self, rows: usize, lines: i32) -> bool {
        if !self.is_open() || rows >= self.rows.len() {
            return false;
        }
        let top = self.top(rows) as i64 + i64::from(lines);
        self.first = top.clamp(0, (self.rows.len() - rows) as i64) as usize;
        self.follow = false;
        true
    }
}

/// The list's place: `rows` in view of `row_h`, inside a 1 px frame, with a scrollbar when more
/// rows than show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub list: Rect,
    pub rows: usize,
    pub row_h: i32,
    pub scrollbar: Option<Rect>,
}

/// The width the rows take for the widest one's text at `px` ([`combo::items_need`]).
pub fn rows_need(dl: &DropList, row_h: i32, text: &TextRenderer, px: u32) -> i32 {
    let items: Vec<ListItem> = dl.rows.iter().map(ListItem::new).collect();
    combo::items_need(&items, row_h, text, px, 1)
}

/// The list under `field`, as wide as it or [`DropList::min_width`]. Given `room` (an owner drawing the list itself), it
/// stays inside: over the field when more room is there, as many rows as fit.
pub fn layout(dl: &DropList, field: Rect, room: Option<Rect>, cm: &ControlMetrics) -> Layout {
    let row_h = cm.combo_row;
    let n = dl.rows.len();
    let fit = |h: i32| ((h - 2) / row_h).max(0) as usize;
    let (y, rows) = match (dl.list_at, room) {
        (Some((_, y)), _) => (y, n),
        (None, None) => (field.bottom(), n),
        (None, Some(room)) => {
            let below = fit(room.bottom() - field.bottom());
            let above = fit(field.y - room.y);
            if below >= n || below >= above {
                (field.bottom(), n.min(below))
            } else {
                let rows = n.min(above);
                (field.y - rows as i32 * row_h - 2, rows)
            }
        }
    };
    let width = field.width.max(dl.min_width);
    let x = dl.list_at.map_or(field.right() - width, |(x, _)| x);
    let list = Rect::new(x, y, width, rows as i32 * row_h + 2);
    let scrollbar = (rows < n).then(|| {
        Rect::new(
            list.right() - 1 - cm.scroll,
            list.y + 1,
            cm.scroll,
            list.height - 2,
        )
    });
    Layout {
        list,
        rows,
        row_h,
        scrollbar,
    }
}

/// The list's place under `field` ([`layout`]) while it shows.
pub fn open_layout(
    dl: &DropList,
    field: Rect,
    room: Option<Rect>,
    cm: &ControlMetrics,
) -> Option<Layout> {
    dl.is_open().then(|| layout(dl, field, room, cm))
}

/// The open list at (`x`, `y`): `Some` on the list, holding its row ([`hit`]) or `None` on its
/// frame and scrollbar; `None` off the list.
pub fn list_hit(dl: &DropList, lay: &Layout, x: i32, y: i32) -> Option<Option<usize>> {
    (dl.is_open() && lay.list.contains(x, y)).then(|| hit(dl, lay, x, y))
}

/// The row at (`x`, `y`), when it is on one; a point on the frame or scrollbar is on none.
pub fn hit(dl: &DropList, lay: &Layout, x: i32, y: i32) -> Option<usize> {
    if !dl.is_open()
        || !lay.list.inset(1).contains(x, y)
        || lay.scrollbar.is_some_and(|s| s.contains(x, y))
    {
        return None;
    }
    let row = dl.top(lay.rows) + ((y - lay.list.y - 1) / lay.row_h) as usize;
    (row < dl.rows.len()).then_some(row)
}

/// The list in the look's drop list frame, the highlighted row lit; nothing while closed.
pub fn draw(dl: &DropList, c: &mut Canvas, text: &TextRenderer, p: &Paint, lay: &Layout, px: u32) {
    if !dl.is_open() || lay.rows == 0 {
        return;
    }
    let items: Vec<ListItem> = dl.rows.iter().map(ListItem::new).collect();
    combo::draw_list_rows(
        c,
        text,
        p,
        &items,
        dl.hot,
        dl.top(lay.rows),
        lay.rows,
        lay.list,
        lay.scrollbar,
        None,
        px,
        lay.row_h,
    );
}

/// The list as its owner draws it ([`draw`]): left out while a host shows it on a popup.
pub fn draw_owned(
    dl: &DropList,
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    lay: &Layout,
    px: u32,
) {
    if !dl.hosted {
        draw(dl, c, text, p, lay, px);
    }
}

/// A list box of the rows under `parent` while open, the highlighted one selected.
pub fn access(dl: &DropList, lay: &Layout, tree: &mut Tree, parent: NodeId) {
    if !dl.is_open() {
        return;
    }
    let rows = lay.list.inset(1);
    let mut l = access::node(Role::ListBox, rows);
    l.set_size_of_set(dl.rows.len());
    let list = tree.push(parent, "completions", l);
    for (i, label) in dl.rows.iter().enumerate() {
        let mut o = Node::new(Role::ListBoxOption);
        o.set_label(label.as_str());
        o.set_position_in_set(i);
        let y = rows.y + (i as i32 - dl.top(lay.rows) as i32) * lay.row_h;
        o.set_bounds(access::row_bounds(
            rows,
            Rect::new(rows.x, y, rows.width, lay.row_h),
        ));
        o.set_selected(dl.hot == Some(i));
        tree.push(list, i, o);
    }
}

/// A model that drops a [`DropList`], which a host shows on a popup through [`Popped`].
pub trait Drops {
    fn list(&self) -> &DropList;
    fn list_mut(&mut self) -> &mut DropList;
    /// The compositor dismissed the popup.
    fn close(&mut self);
}

/// The list for a host that shows it on a popup: `field` and `cm` as the owner lays the field
/// out, `px` its text px.
pub struct Popped<'a, T: Drops> {
    pub owner: &'a mut T,
    pub field: Rect,
    pub cm: ControlMetrics,
    pub px: u32,
}

/// Dismissing it closes the list ([`Drops::close`]).
impl<T: Drops> Hosted for Popped<'_, T> {
    fn spots(&self) -> Vec<Spot> {
        if !self.owner.list().is_open() {
            return Vec::new();
        }
        let list = layout(self.owner.list(), self.field, None, &self.cm).list;
        let (f, x) = (self.field, list.x.min(self.field.x));
        vec![Spot {
            rect: list,
            anchor: Anchor::Below(Rect::new(x, f.y, f.right() - x, f.height)),
        }]
    }

    fn place(&mut self, level: usize, origin: (i32, i32)) {
        if level == 0 {
            self.owner.list_mut().list_at = Some(origin);
        }
    }

    fn shadow(&self, theme: &crate::theme::Theme) -> i32 {
        combo::list_shadow(theme)
    }

    fn draw_level(
        &self,
        level: usize,
        c: &mut Canvas,
        by: (i32, i32),
        theme: &crate::theme::Theme,
        text: &TextRenderer,
    ) {
        if level != 0 {
            return;
        }
        let dl = self.owner.list();
        let mut lay = layout(dl, self.field, None, &self.cm);
        lay.list = Rect::new(
            lay.list.x + by.0,
            lay.list.y + by.1,
            lay.list.width,
            lay.list.height,
        );
        let p = Paint {
            s: 1,
            ..theme.paint()
        };
        draw(dl, c, text, &p, &lay, self.px);
    }

    fn host(&mut self) {
        self.owner.list_mut().hosted = true;
    }

    fn dismiss(&mut self) {
        self.owner.close();
    }

    fn under_typing(&self) -> bool {
        true
    }
}
