use super::{Entry, ICON_PX, Layout, ShellView, list_icon, size_text};
use crate::controls::listview;
use crate::controls::metrics::ControlMetrics;
use crate::look::Paint;
use crate::raster::{Canvas, Rect};
use crate::selection::Selection;
use crate::text::TextRenderer;
use crate::theme::TextUnits;
use std::borrow::Cow;

pub fn details_columns() -> Vec<listview::Column> {
    vec![
        listview::Column::new(&tr!("details-name"), 178),
        listview::Column {
            title: tr!("details-size"),
            width: 94,
            right: true,
            figure: None,
        },
        listview::Column::new(&tr!("details-type"), 118),
        listview::Column::new(&tr!("details-date-modified"), 120),
    ]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Name,
    Folder,
    Size,
    Kind,
    Modified,
    Deleted,
    Total,
    Free,
    Track,
    Title,
    Artist,
    Album,
    Length,
    Taken,
    Dimensions,
}

impl Field {
    const ALL: [Field; 15] = [
        Field::Name,
        Field::Folder,
        Field::Size,
        Field::Kind,
        Field::Modified,
        Field::Deleted,
        Field::Total,
        Field::Free,
        Field::Track,
        Field::Title,
        Field::Artist,
        Field::Album,
        Field::Length,
        Field::Taken,
        Field::Dimensions,
    ];

    /// What a host saves the field under.
    pub fn key(self) -> &'static str {
        match self {
            Field::Name => "name",
            Field::Folder => "folder",
            Field::Size => "size",
            Field::Kind => "type",
            Field::Modified => "modified",
            Field::Deleted => "deleted",
            Field::Total => "total",
            Field::Free => "free",
            Field::Track => "track",
            Field::Title => "title",
            Field::Artist => "artist",
            Field::Album => "album",
            Field::Length => "length",
            Field::Taken => "taken",
            Field::Dimensions => "dimensions",
        }
    }

    pub fn from_key(key: &str) -> Option<Field> {
        Field::ALL.into_iter().find(|f| f.key() == key)
    }

    /// `--sort=<key>`, `:desc` after a descending one: how Explorer hands its window's sort to the
    /// program a file opens in.
    pub fn sort_arg(self, asc: bool) -> String {
        match asc {
            true => format!("--sort={}", self.key()),
            false => format!("--sort={}:desc", self.key()),
        }
    }

    pub fn from_sort_arg(arg: &str) -> Option<(Field, bool)> {
        let sort = arg.strip_prefix("--sort=")?;
        let (key, asc) = match sort.strip_suffix(":desc") {
            Some(key) => (key, false),
            None => (sort, true),
        };
        Some((Field::from_key(key)?, asc))
    }
}

pub fn details_fields() -> Vec<Field> {
    vec![Field::Name, Field::Size, Field::Kind, Field::Modified]
}

pub fn computer_columns() -> Vec<listview::Column> {
    let right = |title: &str| listview::Column {
        title: title.into(),
        width: 94,
        right: true,
        figure: None,
    };
    vec![
        listview::Column::new(&tr!("details-name"), 178),
        listview::Column::new(&tr!("details-type"), 118),
        right(&tr!("details-total-size")),
        right(&tr!("details-free-space")),
    ]
}

pub fn computer_fields() -> Vec<Field> {
    vec![Field::Name, Field::Kind, Field::Total, Field::Free]
}

pub fn bin_columns() -> Vec<listview::Column> {
    vec![
        listview::Column::new(&tr!("details-name"), 178),
        listview::Column::new(&tr!("details-original-location"), 180),
        listview::Column::new(&tr!("details-date-deleted"), 120),
        listview::Column {
            title: tr!("details-size"),
            width: 96,
            right: true,
            figure: None,
        },
        listview::Column::new(&tr!("details-type"), 120),
        listview::Column::new(&tr!("details-date-modified"), 120),
    ]
}

pub fn bin_fields() -> Vec<Field> {
    vec![
        Field::Name,
        Field::Folder,
        Field::Deleted,
        Field::Size,
        Field::Kind,
        Field::Modified,
    ]
}

pub fn search_columns() -> Vec<listview::Column> {
    let mut cols = details_columns();
    cols.insert(1, in_folder_column());
    cols
}

pub fn in_folder_column() -> listview::Column {
    listview::Column::new(&tr!("details-in-folder"), 180)
}

pub fn search_fields() -> Vec<Field> {
    vec![
        Field::Name,
        Field::Folder,
        Field::Size,
        Field::Kind,
        Field::Modified,
    ]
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
            f => SortBy::file(f, e.is_folder(), e.size, &e.kind, e.mtime),
        };
        (!e.is_folder(), by, crate::names::natural_key(&e.name))
    };
    let mut order: Vec<usize> = (0..sv.entries.len()).collect();
    order.sort_by_cached_key(|&i| key(&sv.entries[i]));
    if !asc {
        order.reverse();
    }
    let mut entries: Vec<Option<Entry>> = std::mem::take(&mut sv.entries)
        .into_iter()
        .map(Some)
        .collect();
    sv.set_entries(
        (order.iter())
            .map(|&i| entries[i].take().expect("each index once"))
            .collect(),
    );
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
        self.0
            .get(row)
            .and_then(|e| list_icon(e, slot, s))
            .map(|c| &**c)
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
            (Some(e), Some(Field::Folder)) => (e.folder.trim_end_matches('/'))
                .rfind('/')
                .map_or(0, |i| e.folder.len() - i),
            _ => 0,
        }
    }
    fn cell(&self, row: usize, col: usize) -> Cow<'_, str> {
        let Some(e) = self.0.get(row) else {
            return Cow::Borrowed("");
        };
        match self.1.get(col) {
            Some(Field::Name) => Cow::Borrowed(&e.name),
            Some(Field::Folder) => Cow::Borrowed(&e.folder),
            Some(Field::Size) if e.is_folder() && !e.sized => Cow::Borrowed(""),
            Some(Field::Size) => Cow::Owned(size_text(e.size)),
            Some(Field::Kind) => Cow::Borrowed(&e.kind),
            Some(Field::Modified) => Cow::Borrowed(&e.modified),
            Some(Field::Deleted) => Cow::Borrowed(&e.deleted),
            Some(Field::Total) => e.space.as_ref().map_or(Cow::Borrowed(""), |sp| {
                Cow::Borrowed(sp.total_text.as_str())
            }),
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
type DetailsView<'a> = listview::ListView<
    DetailsRows<'a>,
    &'a [listview::Column],
    &'a Selection,
    &'a [listview::Group],
>;

pub(super) fn details_listview(sv: &ShellView) -> DetailsView<'_> {
    listview::ListView {
        columns: &sv.columns,
        rows: DetailsRows(&sv.entries, &sv.fields),
        selection: &sv.selection,
        top: sv.top,
        left: sv.left,
        sort: sv.sort,
        sort_tint: true,
        focus_ring: sv.focus_ring,
        edit: sv.edit.clone(),
        drop_row: sv.drop_target,
        full_row: false,
        checks: None,
        held_check: Default::default(),
        groups: &sv.groups,
        frame: true,
        bars: sv.bars,
        header: sv.header,
        hot: sv.hot,
        inactive: sv.inactive,
        clicks: Default::default(),
        thumb: Default::default(),
        typed: Default::default(),
        dotted: false,
        note: None,
        reorder: sv.reorder,
        sorts: true,
        moving: sv.moving,
        arrow_room: None,
        resizing: None,
        tip: None,
        cell_tips: true,
    }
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
    f: impl FnOnce(&mut listview::ListView<DetailsRows<'_>>, &listview::Layout) -> T,
) -> T {
    let ShellView {
        entries,
        selection,
        sort,
        left,
        top,
        focus_ring,
        edit,
        drop_target,
        columns,
        fields,
        bars,
        header,
        reorder,
        moving,
        groups,
        ..
    } = sv;
    let mut lv = listview::ListView {
        columns: std::mem::take(columns),
        rows: DetailsRows(entries, fields),
        selection: std::mem::take(selection),
        top: *top,
        left: *left,
        sort: *sort,
        sort_tint: true,
        focus_ring: *focus_ring,
        edit: edit.take(),
        drop_row: *drop_target,
        full_row: false,
        checks: None,
        held_check: Default::default(),
        groups: std::mem::take(groups),
        frame: true,
        bars: *bars,
        header: *header,
        hot: None,
        inactive: false,
        clicks: Default::default(),
        thumb: Default::default(),
        typed: Default::default(),
        dotted: false,
        note: None,
        reorder: *reorder,
        sorts: true,
        moving: *moving,
        arrow_room: None,
        resizing: None,
        tip: None,
        cell_tips: true,
    };
    let lv_lay = listview::layout(&lv, lay.frame, &lay.controls);
    let out = f(&mut lv, &lv_lay);
    *columns = lv.columns;
    *selection = lv.selection;
    *groups = lv.groups;
    *top = lv.top;
    *left = lv.left;
    *focus_ring = lv.focus_ring;
    *edit = lv.edit;
    out
}

/// [`listview::ListView::press_header`] on title `i`.
pub fn press_header(sv: &mut ShellView, i: usize, x: i32) {
    let mut lv = details_listview(sv);
    lv.press_header(i, x);
    let moving = lv.moving;
    sv.moving = moving;
}

/// True when what draws changed ([`listview::ListView::drag_header`]).
pub fn drag_header(sv: &mut ShellView, lay: &Layout, x: i32) -> bool {
    let (mut lv, lv_lay) = details_in(sv, lay);
    let changed = lv.drag_header(&lv_lay, x);
    let (moving, header) = (lv.moving, lv.header);
    (sv.moving, sv.header) = (moving, header);
    changed
}

/// The column's old and new index when a held title moves it ([`listview::ListView::drop_header`]);
/// the host applies it with [`move_column`].
pub fn drop_header(sv: &mut ShellView) -> Option<(usize, usize)> {
    let mut lv = details_listview(sv);
    let moved = lv.drop_header();
    let moving = lv.moving;
    sv.moving = moving;
    moved
}

/// True when a title was held ([`listview::ListView::cancel_move`]).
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
    sv.sort = sv
        .sort
        .map(|(i, asc)| (listview::moved_index(i, from, to), asc));
}
