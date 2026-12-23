//! Details' columns and fields, sorting by a column, and the transient `listview` Details runs through.

use super::{Entry, ICON_PX, Layout, ShellView, list_icon, size_text};
use crate::controls::listview;
use crate::controls::metrics::ControlMetrics;
use crate::look::Paint;
use crate::raster::{Canvas, Rect};
use crate::selection::Selection;
use crate::text::TextRenderer;
use crate::theme::TextUnits;
use std::borrow::Cow;

/// Details' four columns in Explorer's fixed order: Name 178, Size 94 and
/// Type 118 wide, Size aligned right, Date Modified 120.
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

/// Details' column `col`, `from` 100% px wide when its divider was pressed,
/// dragged `dx` px at text size `u`: it takes the longest 100% width that grows
/// to at most the dragged edge, held to `listview::MIN_COL_W`. `true` when it changed.
pub fn resize_column(sv: &mut ShellView, col: usize, from: i32, dx: i32, u: TextUnits) -> bool {
    let Some(c) = sv.columns.get_mut(col) else {
        return false;
    };
    let width = u.within(u.len(from) + dx).max(listview::MIN_COL_W);
    std::mem::replace(&mut c.width, width) != width
}

/// Details' column `col` at the width that shows its title (with the sort arrow while sorted) and
/// every cell whole in `text` at `px` in `p`'s look, narrower or wider than it was: a double-click on its divider. `true`
/// when it changed.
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

/// Name at `base`, widened toward its widest cell as far as Details laid out in `frame` leaves
/// room beside the other columns and the vertical bar, so a long name shows whole without a
/// horizontal bar.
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
    /// A drive's [`super::Space`] total, and its free space.
    Total,
    Free,
    /// A song's tags, which a host shows in its Music folders.
    Track,
    Title,
    Artist,
    Album,
    Length,
    /// A picture's date taken and its size, which a host shows in its picture folders.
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

    /// The name a host saves the field under, as in a saved column order.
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

    /// The field [`Field::key`] names.
    pub fn from_key(key: &str) -> Option<Field> {
        Field::ALL.into_iter().find(|f| f.key() == key)
    }

    /// A sort as a program's launch argument, `--sort=<key>`, `:desc` after a descending one:
    /// how Explorer hands its window's sort to the program a file opens in.
    pub fn sort_arg(self, asc: bool) -> String {
        match asc {
            true => format!("--sort={}", self.key()),
            false => format!("--sort={}:desc", self.key()),
        }
    }

    /// The field and direction a [`Field::sort_arg`] names.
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

/// Computer's four columns: Name 178, Type 118, Total Size 94 and Free Space 94, both
/// right-aligned.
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

/// The Recycle Bin's six columns: Name 178, Original Location 180, Date
/// Deleted 120, Size 96 (right-aligned), Type 120, Date Modified 120.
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

/// Search results' five columns: Name 178, In Folder 180, Size 94 (right-aligned), Type 118,
/// Date Modified 120.
pub fn search_columns() -> Vec<listview::Column> {
    let mut cols = details_columns();
    cols.insert(1, in_folder_column());
    cols
}

/// Search results' In Folder column, 180 wide.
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
    /// Compared without case.
    Text(String),
    Date(Option<i64>),
}

impl SortBy {
    /// A file's or folder's key under `field`: Size (a folder's as 0), Type or Date Modified, and
    /// the name alone for any other column.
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

/// Puts `sv.entries` in `sv.sort`'s order, the selection following its rows.
/// Ascending lists folders ([`Entry::is_folder`]) first, each part by the
/// column's key (type case-insensitively, size and date numerically), then by
/// name ([`crate::names::natural_cmp`]); descending is that order reversed, so
/// files come first. A view with no sort, or with groups, keeps the host's
/// order. The file dialog's [`details_fields`] are the columns it sorts; any
/// other sorts by name.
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

/// `sv.entries` as Details rows through `sv.fields`: a folder's size cell is
/// empty unless [`Entry::sized`], a file's is `size_text`.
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

/// The transient `listview::ListView` a Details arm builds over `sv`; it
/// borrows the columns, selection and groups, so a layout, hit or draw copies nothing large.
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

/// Details' transient view of `sv` and its layout in `lay`.
pub(super) fn details_in<'a>(
    sv: &'a ShellView,
    lay: &Layout,
) -> (DetailsView<'a>, listview::Layout) {
    let lv = details_listview(sv);
    let lv_lay = listview::layout(&lv, lay.frame, &lay.controls);
    (lv, lv_lay)
}

/// Run `f` on a Details `ListView` that owns `sv`'s columns, selection and rename for the
/// call (moved out, not copied) and on its layout in `lay`, then move changes back into `sv`.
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

/// A left press at `x` on Details' column `i` title ([`listview::ListView::press_header`]).
pub fn press_header(sv: &mut ShellView, i: usize, x: i32) {
    let mut lv = details_listview(sv);
    lv.press_header(i, x);
    let moving = lv.moving;
    sv.moving = moving;
}

/// The pointer at `x` with a Details title held for a move
/// ([`listview::ListView::drag_header`]). True when what draws changed.
pub fn drag_header(sv: &mut ShellView, lay: &Layout, x: i32) -> bool {
    let (mut lv, lv_lay) = details_in(sv, lay);
    let changed = lv.drag_header(&lv_lay, x);
    let (moving, header) = (lv.moving, lv.header);
    (sv.moving, sv.header) = (moving, header);
    changed
}

/// The release ends a Details title's move: the column's old and new index when it moves
/// ([`listview::ListView::drop_header`]). The host applies it with [`move_column`].
pub fn drop_header(sv: &mut ShellView) -> Option<(usize, usize)> {
    let mut lv = details_listview(sv);
    let moved = lv.drop_header();
    let moving = lv.moving;
    sv.moving = moving;
    moved
}

/// Drop a held Details title where it was ([`listview::ListView::cancel_move`]). True when one
/// was held.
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
