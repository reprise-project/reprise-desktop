use super::{Entry, ICON_PX, Layout, ShellView, list_icon, size_text};
use crate::controls::listview::{self, ListView};
use crate::controls::metrics::ControlMetrics;
use crate::look::Paint;
use crate::raster::{Canvas, Rect};
use crate::selection::Selection;
use crate::text::TextRenderer;
use crate::theme::TextUnits;
use std::borrow::Cow;

/// At the built-in widths.
pub fn columns(fields: &[Field]) -> Vec<listview::Column> {
    fields.iter().map(|f| f.column()).collect()
}

/// Dragged `dx` px at text size `u` from `from` 100% px: the longest 100% width that grows to at
/// most the dragged edge. True when it changed.
pub fn resize_column(sv: &mut ShellView, col: usize, from: i32, dx: i32, u: TextUnits) -> bool {
    let Some(c) = sv.columns.get_mut(col) else {
        return false;
    };
    let width = u.within(u.len(from) + dx).max(listview::MIN_COL_W);
    std::mem::replace(&mut c.width, width) != width
}

/// Fits column `col` to its title and every cell, as a double-click on its divider does. True when
/// the width changed.
pub fn fit_column(
    sv: &mut ShellView,
    col: usize,
    text: &TextRenderer,
    p: &Paint,
    px: u32,
    u: TextUnits,
) -> bool {
    let rows = DetailsRows(&sv.entries, &sv.fields);
    let sorted = sv.sort.is_some_and(|(i, _)| i == col);
    let Some(c) = sv.columns.get_mut(col) else {
        return false;
    };
    let width = listview::fit_width(&rows, col, c, sorted, text, p, px, u);
    std::mem::replace(&mut c.width, width) != width
}

/// Widens Name from `base` toward its widest cell as far as Details in `frame` leaves room.
pub fn fit_name(
    sv: &mut ShellView,
    base: i32,
    frame: Rect,
    cm: &ControlMetrics,
    text: &TextRenderer,
    px: u32,
) {
    let u = cm.text;
    let others: i32 = sv.columns.iter().skip(1).map(|c| u.len(c.width)).sum();
    let room = u.within(frame.inset(2).width - cm.scroll - others);
    let need = listview::cells_width(&DetailsRows(&sv.entries, &sv.fields), 0, text, px, u);
    if let Some(name) = sv.columns.first_mut() {
        name.width = base.max(need.min(room));
    }
}

reprisexdg::names! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Field {
        Name = "name",
        Folder = "folder",
        Size = "size",
        Kind = "type",
        Modified = "modified",
        Deleted = "deleted",
        Total = "total",
        Free = "free",
        Track = "track",
        Title = "title",
        Artist = "artist",
        Album = "album",
        Length = "length",
        Taken = "taken",
        Dimensions = "dimensions",
    }
}

impl Field {
    pub fn column(self) -> listview::Column {
        let (title, width) = match self {
            Field::Name => (tr!("details-name"), 178),
            Field::Folder => (tr!("details-in-folder"), 180),
            Field::Size => (tr!("details-size"), 94),
            Field::Kind => (tr!("details-type"), 118),
            Field::Modified => (tr!("details-date-modified"), 120),
            Field::Deleted => (tr!("details-date-deleted"), 120),
            Field::Total => (tr!("details-total-size"), 94),
            Field::Free => (tr!("details-free-space"), 94),
            Field::Track => (tr!("details-track"), 60),
            Field::Title => (tr!("details-title"), 160),
            Field::Artist => (tr!("details-artist"), 140),
            Field::Album => (tr!("details-album"), 140),
            Field::Length => (tr!("details-length"), 70),
            Field::Taken => (tr!("details-date-taken"), 120),
            Field::Dimensions => (tr!("details-dimensions"), 90),
        };
        let right =
            matches!(self, Field::Size | Field::Total | Field::Free | Field::Track | Field::Length);
        listview::Column { right, ..listview::Column::new(&title, width) }
    }

    /// `--sort=<key>`, `:desc` after a descending one: how Explorer hands its window's sort to the
    /// program a file opens in.
    pub fn sort_arg(self, asc: bool) -> String {
        match asc {
            true => format!("--sort={}", self.name()),
            false => format!("--sort={}:desc", self.name()),
        }
    }

    pub fn from_sort_arg(arg: &str) -> Option<(Field, bool)> {
        let sort = arg.strip_prefix("--sort=")?;
        let (key, asc) = match sort.strip_suffix(":desc") {
            Some(key) => (key, false),
            None => (sort, true),
        };
        Some((Field::named(key)?, asc))
    }
}

pub fn details_fields() -> Vec<Field> {
    vec![Field::Name, Field::Size, Field::Kind, Field::Modified]
}

pub fn computer_fields() -> Vec<Field> {
    vec![Field::Name, Field::Kind, Field::Total, Field::Free]
}

pub fn bin_columns() -> Vec<listview::Column> {
    let mut cols = columns(&bin_fields());
    cols[1].title = tr!("details-original-location");
    (cols[3].width, cols[4].width) = (96, 120);
    cols
}

pub fn bin_fields() -> Vec<Field> {
    vec![Field::Name, Field::Folder, Field::Deleted, Field::Size, Field::Kind, Field::Modified]
}

pub fn search_fields() -> Vec<Field> {
    vec![Field::Name, Field::Folder, Field::Size, Field::Kind, Field::Modified]
}

/// What [`sort`] orders a column by after folders first and before the name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SortBy {
    Name,
    Size(u64),
    /// Lowercased by [`SortBy::file`], so case does not count.
    Text(String),
    Date(Option<i64>),
}

impl SortBy {
    /// A folder's size is 0; a field other than Size, Type and Date Modified has the name alone.
    pub fn file(field: Field, folder: bool, size: u64, kind: &str, mtime: Option<i64>) -> SortBy {
        match field {
            Field::Size => SortBy::Size(if folder { 0 } else { size }),
            Field::Kind => SortBy::Text(kind.to_lowercase()),
            Field::Modified => SortBy::Date(mtime),
            _ => SortBy::Name,
        }
    }
}

/// The same column again flips its direction, another sorts ascending. Then [`sort`].
pub fn sort_by_column(sv: &mut ShellView, col: usize) {
    let asc = match sv.sort {
        Some((c, asc)) if c == col => !asc,
        _ => true,
    };
    sv.sort = Some((col, asc));
    sort(sv);
}

/// The selection follows its rows. Ascending lists folders ([`Entry::is_folder`]) first; descending
/// is that order reversed. A view with no sort, or with groups, keeps the host's order.
pub fn sort(sv: &mut ShellView) {
    let Some((col, asc)) = sv.sort else {
        return;
    };
    if !sv.groups.is_empty() {
        return;
    }
    let field = sv.fields.get(col).copied().unwrap_or(Field::Name);
    let key = |e: &Entry| {
        let by = match field {
            Field::Total => SortBy::Size(e.space.as_ref().map_or(0, |sp| sp.total)),
            Field::Free => SortBy::Size(e.space.as_ref().map_or(0, |sp| sp.free)),
            Field::Folder => SortBy::Text(e.folder.to_lowercase()),
            f => SortBy::file(f, e.is_folder(), e.size, &e.kind, e.mtime),
        };
        (!e.is_folder(), by, crate::names::natural_key(&e.name))
    };
    let mut order: Vec<usize> = (0..sv.entries.len()).collect();
    order.sort_by_cached_key(|&i| key(&sv.entries[i]));
    if !asc {
        order.reverse();
    }
    let mut entries: Vec<Option<Entry>> =
        std::mem::take(&mut sv.entries).into_iter().map(Some).collect();
    sv.set_entries((order.iter()).map(|&i| entries[i].take().expect("each index once")).collect());
    sv.selection.reorder(&order);
}

/// A folder's size cell is empty unless [`Entry::sized`].
pub struct DetailsRows<'a>(pub &'a [Entry], pub &'a [Field]);

impl listview::Rows for DetailsRows<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn icon(&self, row: usize) -> Option<&Canvas> {
        self.0.get(row).and_then(|e| e.icon.as_deref())
    }
    fn icon_slot(&self, u: TextUnits) -> i32 {
        u.len(ICON_PX)
    }
    fn icon_in(&self, row: usize, slot: i32, s: i32) -> Option<&Canvas> {
        self.0.get(row).and_then(|e| list_icon(e, slot, s)).map(|c| &**c)
    }
    fn broken(&self, row: usize) -> bool {
        self.0.get(row).is_some_and(|e| e.broken)
    }
    fn faded(&self, row: usize) -> bool {
        self.0.get(row).is_some_and(|e| e.cut || e.hidden)
    }
    fn file_names(&self) -> bool {
        true
    }
    /// A path column keeps its last folder whole and gives way in its middle.
    fn keep(&self, row: usize, col: usize) -> usize {
        match (self.0.get(row), self.1.get(col)) {
            (Some(e), Some(Field::Folder)) => {
                (e.folder.trim_end_matches('/')).rfind('/').map_or(0, |i| e.folder.len() - i)
            }
            _ => 0,
        }
    }
    fn cell(&self, row: usize, col: usize) -> Cow<'_, str> {
        let Some(e) = self.0.get(row) else {
            return Cow::Borrowed("");
        };
        match self.1.get(col) {
            Some(Field::Name) => Cow::Borrowed(e.label()),
            Some(Field::Folder) => Cow::Borrowed(&e.folder),
            Some(Field::Size) if e.is_folder() && !e.sized => Cow::Borrowed(""),
            Some(Field::Size) => Cow::Owned(size_text(e.size)),
            Some(Field::Kind) => Cow::Borrowed(&e.kind),
            Some(Field::Modified) => Cow::Borrowed(&e.modified),
            Some(Field::Deleted) => Cow::Borrowed(&e.deleted),
            Some(Field::Total) => e
                .space
                .as_ref()
                .map_or(Cow::Borrowed(""), |sp| Cow::Borrowed(sp.total_text.as_str())),
            Some(Field::Free) => e
                .space
                .as_ref()
                .map_or(Cow::Borrowed(""), |sp| Cow::Borrowed(sp.free_text.as_str())),
            Some(Field::Track) => Cow::Borrowed(&e.track),
            Some(Field::Title) => Cow::Borrowed(&e.title),
            Some(Field::Artist) => Cow::Borrowed(&e.artist),
            Some(Field::Album) => Cow::Borrowed(&e.album),
            Some(Field::Length) => Cow::Borrowed(&e.length),
            Some(Field::Taken) => Cow::Borrowed(&e.taken),
            Some(Field::Dimensions) => Cow::Borrowed(&e.dimensions),
            None => Cow::Borrowed(""),
        }
    }
}

/// Borrows the columns, selection and groups, so a layout, hit or draw copies nothing large.
type DetailsView<'a> =
    ListView<DetailsRows<'a>, &'a [listview::Column], &'a Selection, &'a [listview::Group]>;

fn view_of<C, S, G>(
    sv: &ShellView,
    columns: C,
    selection: S,
    groups: G,
) -> ListView<DetailsRows<'_>, C, S, G> {
    ListView {
        top: sv.top,
        left: sv.left,
        sort: sv.sort,
        sort_tint: true,
        focus_ring: sv.focus_ring,
        edit: sv.edit.clone(),
        drop_row: sv.drop_target,
        bars: sv.bars,
        header: sv.header,
        hot: sv.hot,
        inactive: sv.inactive,
        reorder: sv.reorder,
        sorts: true,
        moving: sv.moving,
        ..ListView::over(columns, DetailsRows(&sv.entries, &sv.fields), selection, groups)
    }
}

pub(super) fn details_listview(sv: &ShellView) -> DetailsView<'_> {
    view_of(sv, &sv.columns, &sv.selection, &sv.groups)
}

pub(super) fn details_in<'a>(
    sv: &'a ShellView,
    lay: &Layout,
) -> (DetailsView<'a>, listview::Layout) {
    let lv = details_listview(sv);
    let lv_lay = listview::layout(&lv, lay.frame, &lay.controls);
    (lv, lv_lay)
}

/// Runs `f` on a Details `ListView` that owns `sv`'s columns, selection and rename for the call,
/// then moves changes back into `sv`.
pub(super) fn with_details<T>(
    sv: &mut ShellView,
    lay: &Layout,
    f: impl FnOnce(&mut ListView<DetailsRows<'_>>, &listview::Layout) -> T,
) -> T {
    let columns = std::mem::take(&mut sv.columns);
    let selection = std::mem::take(&mut sv.selection);
    let groups = std::mem::take(&mut sv.groups);
    let edit = sv.edit.take();
    let mut lv = ListView { edit, ..view_of(sv, columns, selection, groups) };
    let lv_lay = listview::layout(&lv, lay.frame, &lay.controls);
    let out = f(&mut lv, &lv_lay);
    let ListView { columns, selection, groups, top, left, focus_ring, edit, .. } = lv;
    (sv.columns, sv.selection, sv.groups) = (columns, selection, groups);
    (sv.top, sv.left, sv.focus_ring, sv.edit) = (top, left, focus_ring, edit);
    out
}

/// [`ListView::press_header`] on title `i`.
pub fn press_header(sv: &mut ShellView, i: usize, x: i32) {
    let mut lv = details_listview(sv);
    lv.press_header(i, x);
    let moving = lv.moving;
    sv.moving = moving;
}

/// True when what draws changed ([`ListView::drag_header`]).
pub fn drag_header(sv: &mut ShellView, lay: &Layout, x: i32) -> bool {
    let (mut lv, lv_lay) = details_in(sv, lay);
    let changed = lv.drag_header(&lv_lay, x);
    let (moving, header) = (lv.moving, lv.header);
    (sv.moving, sv.header) = (moving, header);
    changed
}

/// The column's old and new index when a held title moves it ([`ListView::drop_header`]);
/// the host applies it with [`move_column`].
pub fn drop_header(sv: &mut ShellView) -> Option<(usize, usize)> {
    let mut lv = details_listview(sv);
    let moved = lv.drop_header();
    let moving = lv.moving;
    sv.moving = moving;
    moved
}

/// True when a title was held ([`ListView::cancel_move`]).
pub fn cancel_move(sv: &mut ShellView) -> bool {
    let mut lv = details_listview(sv);
    let held = lv.cancel_move();
    let (moving, header) = (lv.moving, lv.header);
    (sv.moving, sv.header) = (moving, header);
    held
}

/// Move Details' column `from` to index `to`, its field with it and the sort following it.
pub fn move_column(sv: &mut ShellView, from: usize, to: usize) {
    let n = sv.columns.len().min(sv.fields.len());
    if from >= n || to >= n {
        return;
    }
    let col = sv.columns.remove(from);
    sv.columns.insert(to, col);
    let field = sv.fields.remove(from);
    sv.fields.insert(to, field);
    sv.sort = sv.sort.map(|(i, asc)| (listview::moved_index(i, from, to), asc));
}
