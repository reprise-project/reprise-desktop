//! The shell view: the file list of the Open/Save As dialog and of Explorer's
//! folder window, in all five view modes.
//!
//! - **List: row pitch 17, rows from 2 px below the field's top, down the
//!   columns.** A grouped List starts its rows under a [`listview::GROUP_H`] band instead, each
//!   group in a new column under a heading spanning its columns. Each column is as wide as its widest name past the icon, plus a
//!   gap, held to half the view (never under 196 px); only a name past that is
//!   ellipsized. A host's [`LayoutCache`] measures each name once per face and
//!   size, and fits the columns again when [`ShellView::names_changed`]; a plain
//!   [`layout`] gives every column 196 px.
//! - **Icon 16 px** at the cell's left edge, the label rect starting at
//!   `cell.x + ICON_PX` with no gap, flush to the top of the 17 px row.
//! - **Horizontal scrollbar only**, the look's scrollbar thickness tall
//!   (`ControlMetrics::scroll`, 16 px in Classic). Icons are not clipped at the body edge.
//!
//! Details delegates to `listview` through a transient `ListView` over
//! `sv.entries` (`with_details`, `details_listview`). The icon modes
//! (Thumbnails, Tiles, Icons) live in [`crate::controls::shellgrid`]. Icons
//! renames through `iconview`'s box, the other modes through `listview`'s.

use crate::classic::widgets::{Axis, BarHit, ScrollHit};
use crate::controls::iconview::Cell;
use crate::controls::listview;
use crate::controls::metrics::ControlMetrics;
use crate::icontheme::ListingSizes;
use crate::look::widgets::item::Mark;
use crate::pointer::{Lit, Pointer, RowCarry, Shape};
use crate::raster::{Canvas, Rect};
use crate::selection::Selection;
use crate::text::TextRenderer;
use crate::textedit::TextEdit;
use crate::theme::{Color, TextUnits};
use std::collections::HashMap;
use std::rc::Rc;

mod access;
mod details;
mod drag;
mod draw;
mod hit;
mod keys;
mod layout;
mod marquee;
mod near;
pub(crate) mod note;
mod rename;
mod scroll;

pub use access::access;
use access::cells_area;
pub use details::{
    DetailsRows, Field, SortBy, bin_columns, bin_fields, cancel_move, computer_columns,
    computer_fields, details_columns, details_fields, drag_header, drop_header, fit_column,
    fit_name, in_folder_column, move_column, press_header, resize_column, search_columns,
    search_fields, sort, sort_by_column,
};
pub use drag::{DragRow, drag_image};
pub use draw::draw;
pub use hit::{cell_hit, hit, name_hit};
pub use keys::{step, type_ahead};
#[cfg(test)]
pub(crate) use layout::{LAYOUTS, MEASURED, layout_titled, layout_with};
pub use layout::{LayoutCache, label_rect, layout, name_cut};
pub use marquee::{MARQUEE_SLOP, MarqueeDrag};
pub use near::{NEAR_SCREENS, THUMB_BUDGET, near_view, thumb_bytes, trim_thumbs};
pub use note::{Note, no_match, note_rects, on_note_button};
pub(crate) use rename::draw_wrapped_rename;
pub use rename::{edit_index_at, rename_rect};
pub use scroll::{
    drag_hthumb, drag_thumb, ensure_visible, follow, hpage, hscroll, hstep, page, reveal, scroll,
    scroll_across, top_in, wheel,
};

pub const ROW_H: i32 = 17;
pub const ICON_PX: i32 = 16;
/// A List column's width with its names unmeasured, and the least its cap comes to.
const COL_W: i32 = 196;
/// Room after a List column's widest name, before the next column.
const LIST_COL_GAP: i32 = 12;
/// List's first row starts this far below the field's inside edge.
const LIST_TOP: i32 = 2;

/// List mode's cell, grown with the text by `u`.
fn list_cell(u: TextUnits) -> Cell {
    Cell {
        w: u.len(COL_W),
        h: u.len(ROW_H),
        icon: list_icon_px(u),
        ..Cell::folder(u)
    }
}

pub use crate::controls::shellgrid::{
    GROUP_HEADER_H, ICON_CELL, THUMB_CELL, THUMB_FRAME, TILE_CELL, TILE_ICON,
};

/// One file or folder. The host fills the fields its modes need: `icon`
/// for List and Details (16 px, or [`list_icon_px`] grown with the text), `icon32` for Icons
/// (and List and Details when it fits their icon column, [`list_icon`]),
/// `icon48` for Tiles (`tile` in its place for a file with a thumbnail), `thumb` for Thumbnails,
/// and `thumb_icon` ([`Mode::thumb_px`]) where Thumbnails has no picture. `id` is the host's own handle (a `filedlg::FolderId` for a directory, whatever
/// it keys its files by otherwise); reprisekit only carries it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub id: u64,
    pub name: String,
    pub icon: Option<std::rc::Rc<Canvas>>,
    pub icon32: Option<std::rc::Rc<Canvas>>,
    pub icon48: Option<std::rc::Rc<Canvas>>,
    pub thumb_icon: Option<std::rc::Rc<Canvas>>,
    pub thumb: Option<std::rc::Rc<Canvas>>,
    /// The file's thumbnail at Tiles' size ([`tile_thumb`]).
    pub tile: Option<std::rc::Rc<Canvas>>,
    pub is_dir: bool,
    /// A shortcut: gets `iconview::shortcut_overlay` in the three icon modes. A
    /// shortcut to a folder lists as a file ([`Entry::is_folder`]).
    pub link: bool,
    /// A link whose target is gone: its icon wears [`crate::art::brokenmark`] in every view.
    pub broken: bool,
    pub cut: bool,
    /// A dot name or one its folder's `.hidden` lists, listed with hidden items shown: its icon
    /// draws faded, as a cut entry's does.
    pub hidden: bool,
    pub size: u64,
    /// A folder whose Size cell shows `size`, as a Recycle Bin folder's does.
    pub sized: bool,
    pub kind: String,
    pub modified: String,
    /// `modified` as seconds since the epoch, what [`sort`] orders Date Modified by.
    pub mtime: Option<i64>,
    pub detail: Vec<String>,
    /// The Original Location column's text, for a Recycle Bin item.
    pub folder: String,
    pub deleted: String,
    /// A song's Track, Title, Artist, Album and Length cells.
    pub track: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub length: String,
    /// A picture's Date Taken and Dimensions cells.
    pub taken: String,
    pub dimensions: String,
    /// A drive's space: Details' Total Size and Free Space, and a tile's usage bar.
    pub space: Option<Space>,
}

/// A drive's size and free space in bytes, with the texts its Details cells show.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Space {
    pub total: u64,
    pub free: u64,
    pub total_text: String,
    pub free_text: String,
}

impl Space {
    /// The share of the drive in use, 0 to 1.
    pub fn used(&self) -> f64 {
        match self.total {
            0 => 0.0,
            t => t.saturating_sub(self.free) as f64 / t as f64,
        }
    }
}

/// Entries wearing a pair's old icons wear its new ones, as
/// [`ListingIcons::refetch`](crate::icontheme::ListingIcons::refetch) and
/// [`put`](crate::icontheme::ListingIcons::put) give them; the rest keep theirs.
pub fn swap_icons(entries: &mut [Entry], swaps: &[(ListingSizes, ListingSizes)]) {
    let first = |s: [&Option<Rc<Canvas>>; 4]| s.into_iter().flatten().next().map(Rc::as_ptr);
    let new: HashMap<*const Canvas, &ListingSizes> = swaps
        .iter()
        .filter_map(|(old, new)| Some((first(old.each_ref())?, new)))
        .collect();
    for e in entries {
        let worn = [&e.icon, &e.icon32, &e.icon48, &e.thumb_icon];
        if let Some(n) = first(worn).and_then(|p| new.get(&p)) {
            [e.icon, e.icon32, e.icon48, e.thumb_icon] = (*n).clone();
        }
    }
}

impl Entry {
    /// Sorts among the folders and shows no size; a shortcut to a folder lists among the files with its own size.
    pub fn is_folder(&self) -> bool {
        self.is_dir && !self.link
    }
}

/// A group header, drawn before entry `first`. The host orders the entries: a
/// group covers `first` up to the next group's `first`; `groups` must be sorted and within `entries`.
pub use crate::controls::listview::Group;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    List,
    Details,
    /// Thumbnails with pictures twice as large.
    LargeThumbnails,
    Thumbnails,
    Tiles,
    Icons,
}

impl Mode {
    /// Whether each entry shows its picture in a frame.
    pub fn frames(self) -> bool {
        matches!(self, Mode::Thumbnails | Mode::LargeThumbnails)
    }

    /// The side of an entry's frame, its 1 px border included. A view without frames has
    /// Thumbnails', whose picture a details pane beside it shows.
    pub fn frame(self) -> i32 {
        match self {
            Mode::LargeThumbnails => 2 * THUMB_FRAME,
            _ => THUMB_FRAME,
        }
    }

    /// The square inside the frame's border that a thumbnail fits in.
    pub fn thumb_px(self) -> u32 {
        (self.frame() - 2) as u32
    }
}

/// The view's state. The host owns selection, scroll position and the entries; `shellview` reads them and reports hits.
#[derive(Clone, Debug, PartialEq)]
pub struct ShellView {
    /// The part of either scrollbar the pointer rests on or holds, tracked by the host.
    pub bars: Pointer<(Axis, ScrollHit)>,
    /// Details' header column the pointer rests on or holds, tracked by the host.
    pub header: Pointer<usize>,
    /// Set through [`ShellView::set_entries`]; a host changing names or order in place calls
    /// [`ShellView::names_changed`].
    pub entries: Vec<Entry>,
    /// Which names and order `entries` holds, what List fits its columns to ([`LayoutCache`]).
    pub names: NamesRound,
    /// Group headers, in entry order. Empty for an ungrouped view.
    pub groups: Vec<Group>,
    pub mode: Mode,
    pub selection: Selection,
    /// The column Details sorts by and whether ascending; it gets the header arrow.
    pub sort: Option<(usize, bool)>,
    /// Horizontal scroll offset in px: List's column scroll and Details' both.
    pub left: i32,
    /// Vertical scroll offset: **rows** in Details (drives the transient
    /// `ListView`'s `top`), **px** in the icon modes. Unused by List. A mode
    /// change goes through `set_mode`, which resets it. Drawn and scrolled from
    /// as [`top_in`] holds it.
    pub top: usize,
    /// Whether the focus rectangle shows on the focused entry.
    pub focus_ring: bool,
    /// A marquee drag's rectangle in `Layout`'s coordinates (the caller's, not
    /// the body's), drawn over the cells as a dotted rectangle. The host owns the
    /// drag and feeds the same rect to `Selection::marquee`.
    pub marquee: Option<Rect>,
    pub edit: Option<(usize, TextEdit)>,
    /// The entry a drag is hovering: highlighted like a selected one, never focused.
    pub drop_target: Option<usize>,
    /// Details' columns, seeded from `details_columns`; a host persists its widths here across a resize.
    /// Widths are 100% px, as every list column's ([`resize_column`] maps a drag back).
    pub columns: Vec<listview::Column>,
    pub fields: Vec<Field>,
    /// The entry under the pointer ([`ShellView::hover`]), lit by a look that boxes its items.
    pub hot: Option<usize>,
    /// The view lacks the keyboard: its selection is drawn dimmed.
    pub inactive: bool,
    /// The letters typed on the view in a row, for type-ahead.
    pub typed: crate::selection::TypeAhead,
    /// What the view says over its cells in place of items it cannot show.
    pub note: Option<Note>,
    /// Whether a Details column title dragged sideways moves its column
    /// ([`listview::ListView::reorder`]).
    pub reorder: bool,
    /// The Details column title held for a move ([`press_header`]).
    pub moving: Option<listview::ColumnMove>,
    /// The wheel's rows, and a sideways scroll's columns, short of a notch in List ([`scroll`],
    /// [`scroll_across`]).
    pub wheel: RowCarry,
    pub wheel_across: RowCarry,
}

impl Default for ShellView {
    fn default() -> Self {
        ShellView {
            entries: Vec::new(),
            names: NamesRound::default(),
            groups: Vec::new(),
            mode: Mode::List,
            selection: Selection::default(),
            sort: None,
            left: 0,
            top: 0,
            focus_ring: false,
            marquee: None,
            edit: None,
            drop_target: None,
            columns: details_columns(),
            fields: details_fields(),
            bars: Pointer::new(),
            header: Pointer::new(),
            hot: None,
            inactive: false,
            typed: Default::default(),
            note: None,
            reorder: false,
            moving: None,
            wheel: RowCarry::default(),
            wheel_across: RowCarry::default(),
        }
    }
}

/// What the pointer lights in a view: kept from [`ShellView::lights`] before an event, for
/// [`ShellView::relit`] after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lights {
    list: listview::Lights,
    /// The note's button.
    note: Lit<usize>,
}

/// Moves on each time a [`ShellView`]'s names or their order change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NamesRound(u64);

impl ShellView {
    pub fn set_entries(&mut self, entries: Vec<Entry>) {
        self.entries = entries;
        self.names_changed();
    }

    /// `entries` was renamed, reordered, grown or cut in place.
    pub fn names_changed(&mut self) {
        self.names.0 += 1;
    }

    /// The pointer moved to (`x`, `y`): the entry under it turns hot. True when
    /// that changed what a look that boxes its items draws.
    pub fn hover(&mut self, lay: &Layout, x: i32, y: i32, text: &TextRenderer, px: u32) -> bool {
        let hot = match hit(self, lay, x, y, text, px) {
            Hit::Entry(i) => Some(i),
            _ => None,
        };
        std::mem::replace(&mut self.hot, hot) != hot
    }

    pub fn unhover(&mut self) -> bool {
        self.hot.take().is_some()
    }

    pub fn lights(&self) -> Lights {
        Lights {
            list: listview::Lights {
                hot: self.hot,
                header: self.header.lit(),
                bars: self.bars.lit(),
                tip: None,
            },
            note: self.note.as_ref().and_then(|n| n.button.lit()),
        }
    }

    /// The rects, logical px, that draw otherwise since the view was lit as `was`: the entries,
    /// column titles and bars the pointer left and those it entered. All else about the view, its
    /// scroll too, has to be as it was then.
    pub fn relit(&self, lay: &Layout, was: Lights) -> Vec<Rect> {
        let now = self.lights();
        let mut rects = match self.mode {
            Mode::Details => {
                let (lv, lv_lay) = details::details_in(self, lay);
                lv.relit(&lv_lay, was.list)
            }
            _ => {
                let moved = was.list.hot != now.list.hot;
                let hot = [was.list.hot, now.list.hot];
                (hot.into_iter().flatten().filter(|_| moved))
                    .filter_map(|i| Some(lay.cells.get(i)?.intersect(&lay.body)))
                    .chain(listview::relit_bars(
                        was.list.bars,
                        now.list.bars,
                        lay.vscroll,
                        lay.hscroll,
                    ))
                    .filter(|r| !r.is_empty())
                    .collect()
            }
        };
        if was.note != now.note {
            rects.push(lay.body);
        }
        rects
    }

    pub(crate) fn mark(&self, i: usize) -> Mark {
        let drop = self.drop_target == Some(i);
        Mark {
            selected: self.selection.is(i) || drop,
            hot: self.hot == Some(i) || drop,
            lead: self.selection.focus == Some(i),
            dim: self.inactive && !drop,
            ring: self.focus_ring && self.selection.focus == Some(i) && !drop,
        }
    }

    /// Switch to `mode`, scrolled to the top-left: `top` and `left` mean different units in each
    /// mode. A Details title held for a move drops where it was, and thumbnails of another size
    /// than `mode`'s go.
    pub fn set_mode(&mut self, mode: Mode) {
        if mode.thumb_px() != self.mode.thumb_px() {
            self.entries.iter_mut().for_each(|e| e.thumb = None);
        }
        self.mode = mode;
        self.top = 0;
        self.left = 0;
        cancel_move(self);
    }
}

/// Where everything in the view sits, in the caller's unscaled coordinates.
/// `cells` is one rect per entry, already shifted by `left` / `top`; `labels`
/// is the label rect inside each (`label_rect`), `headers` one rect per group.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub frame: Rect,
    pub body: Rect,
    pub cells: Vec<Rect>,
    pub headers: Vec<Rect>,
    pub hscroll: Option<Rect>,
    pub vscroll: Option<Rect>,
    /// The content's full width and height, in the units `left` and `top` use for this mode.
    pub content: (i32, i32),
    /// The largest `top` that still fills the body, in `top`'s units; 0 in List.
    pub max_top: usize,
    /// The look's control sizes it was laid out with, which Details' `listview` layout is rebuilt at.
    pub controls: ControlMetrics,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Entry(usize),
    Background,
    Header(usize),
    Divider(usize),
    VBar(BarHit),
    HBar(BarHit),
    Nothing,
}

impl Hit {
    pub fn shape(self) -> Shape {
        match self {
            Hit::Divider(_) => Shape::ColResize,
            _ => Shape::Default,
        }
    }
}

/// Tiles' lines under `e`'s name: its kind and [`size_text`]; none for a folder. A drive with its
/// [`Space`] reads its free space under the usage bar. A picture's [`image_detail`] replaces them
/// once its size is known.
pub fn tile_detail(e: &Entry) -> Vec<String> {
    if let Some(sp) = &e.space {
        return vec![tr!(
            "shellview-free-of",
            free = sp.free_text.as_str(),
            total = sp.total_text.as_str()
        )];
    }
    if e.is_folder() {
        return Vec::new();
    }
    vec![e.kind.clone(), size_text(e.size)]
}

/// Tiles' lines under a picture's name: its `dims` over its `kind`.
pub fn image_detail(dims: (u32, u32), kind: &str) -> Vec<String> {
    vec![format!("{} x {}", dims.0, dims.1), kind.to_string()]
}

/// [`Mode::thumb_px`] of Thumbnails.
pub const THUMB_INNER: u32 = (THUMB_FRAME - 2) as u32;

/// `thumb` of a `dims` picture as an [`Entry::thumb`]: fitted inside a square of `side`
/// ([`Mode::thumb_px`]), never past the picture's own size, in device pixels at `scale`.
pub fn fit_thumb(thumb: Canvas, dims: (u32, u32), side: u32, scale: i32) -> Canvas {
    let s = scale.max(1) as u32;
    let (lw, lh) = crate::raster::fit_size(dims.0, dims.1, (side, side));
    let (w, h) = (lw.max(1) * s, lh.max(1) * s);
    let (sw, sh) = thumb.device_size();
    let device = if (sw, sh) == (w, h) {
        thumb
    } else {
        Canvas::resample_box_from(sw, sh, w, h, |x, y| thumb.pixels[(y * sw + x) as usize])
    };
    device.at_scale(scale)
}

/// The edge of a tile's picture, so that a white page shows on a white view.
const TILE_EDGE: Color = Color::rgb(0xb4, 0xb4, 0xb4);

/// `thumb` of a `dims` picture as an [`Entry::tile`]: fitted inside [`TILE_ICON`], never past the
/// picture's own size, centred on a clear [`TILE_ICON`] square, in device pixels at `scale`. One
/// that fills the square and is opaque at its corners has a 1 px [`TILE_EDGE`].
pub fn tile_thumb(thumb: &Canvas, dims: (u32, u32), scale: i32) -> Canvas {
    let s = scale.max(1) as u32;
    let side = TILE_ICON as u32;
    let (lw, lh) = crate::raster::fit_size(dims.0, dims.1, (side, side));
    let (w, h) = (lw.max(1) * s, lh.max(1) * s);
    let (sw, sh) = thumb.device_size();
    let mut pic =
        Canvas::resample_box_from(sw, sh, w, h, |x, y| thumb.pixels[(y * sw + x) as usize]);
    let corners = [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)];
    let opaque = |(x, y): (u32, u32)| pic.pixels[(y * w + x) as usize] >> 24 == 0xff;
    if lw.max(lh) == side && corners.into_iter().all(opaque) {
        for y in 0..h {
            for x in 0..w {
                if x < s || y < s || x >= w - s || y >= h - s {
                    pic.pixels[(y * w + x) as usize] = TILE_EDGE.argb();
                }
            }
        }
    }
    let mut out = Canvas::new(side * s, side * s);
    out.blit_over(
        ((side * s - w) / 2) as i32,
        ((side * s - h) / 2) as i32,
        &pic,
    );
    out.at_scale(scale)
}

/// A folder's picture (`thumb` of a `dims` picture) as the folder's [`Entry::thumb`]: the
/// picture standing in a drawn folder ([`crate::art::folderpic`]) filling a square
/// of `side`.
pub fn folder_thumb(thumb: &Canvas, dims: (u32, u32), side: u32, scale: i32) -> Canvas {
    let (sw, sh) = thumb.device_size();
    let px = |x, y| thumb.pixels[(y * sw + x) as usize];
    crate::art::folderpic::draw(side, scale, dims, (sw, sh), px).at_scale(scale)
}

/// A file's size in Explorer's Size column and under a tile's name: bytes
/// rounded up to whole KB, grouped in threes with the locale's separator (0
/// reads "0 KB", 1 and 1024 "1 KB", 1025 "2 KB", 12,345,678 "12,057 KB"). The
/// status bar, Details pane and infotip give three figures, also rounded up ([`crate::i18n::short_size`]).
pub fn size_text(bytes: u64) -> String {
    tr!("shellview-size-kb", kb = bytes.div_ceil(1024))
}

/// List and Details' icon column at text size `u`, the size a host fetches `Entry::icon` at.
pub fn list_icon_px(u: TextUnits) -> i32 {
    u.len(ICON_PX)
}

/// The sizes a host fetches a listing's icons at for a view in `mode` at text size `u`
/// ([`crate::icontheme::ListingIcons::sizes`]): List and Details' ([`list_icon_px`]), Icons'
/// ([`crate::controls::iconview::grid_icon_px`]), Tiles' 48 px, then Thumbnails'
/// [`Mode::thumb_px`].
pub fn listing_px(mode: Mode, u: TextUnits) -> [i32; 4] {
    let tiles = crate::icontheme::LISTING_PX[2];
    [
        list_icon_px(u),
        crate::controls::iconview::grid_icon_px(u),
        tiles,
        mode.thumb_px() as i32,
    ]
}

/// The icon List and Details draw for `e` in an icon column `slot` px wide at scale `s`:
/// `icon32` once the column is 32 px and it fits there, else `icon`.
pub fn list_icon(e: &Entry, slot: i32, s: i32) -> Option<&std::rc::Rc<Canvas>> {
    (e.icon32.as_ref())
        .filter(|c| slot >= 32 && c.height as i32 <= slot * s)
        .or(e.icon.as_ref())
}

/// The [`ListingIcons::sizes`](crate::icontheme::ListingIcons::sizes) `mode` draws an entry's
/// icon at: List and Details draw `icon`, fetched at their column's size.
pub fn drawn_sizes(mode: Mode) -> [bool; 4] {
    match mode {
        Mode::List | Mode::Details => [true, false, false, false],
        Mode::Icons => [false, true, false, false],
        Mode::Tiles => [false, false, true, false],
        Mode::Thumbnails | Mode::LargeThumbnails => [false, false, false, true],
    }
}

impl Hit {
    pub fn bar(self) -> Option<(Axis, ScrollHit)> {
        match self {
            Hit::VBar(b) => Some((Axis::Vertical, b.part()?)),
            Hit::HBar(b) => Some((Axis::Horizontal, b.part()?)),
            _ => None,
        }
    }
}

/// A six-entry view in `mode`, `grouped` splitting it into "Folders" and
/// "Files": one entry selected and focused, one cut, one a shortcut, and flat
/// coloured squares for icons (Thumbnails gives the folders no picture), so each mode shows
/// where its icon and label go. Used by `examples/gallery.rs` and the preview test.
pub fn sample(mode: Mode, grouped: bool) -> ShellView {
    let square = |n: u32, c: Color| {
        let mut sq = Canvas::new(n, n);
        sq.fill_rect(Rect::new(0, 0, n as i32, n as i32), c);
        sq
    };
    let folder = Color::rgb(255, 214, 112);
    let file = Color::rgb(198, 208, 224);
    let rows = [
        ("My Music", true, "File Folder", ""),
        ("My Pictures", true, "File Folder", ""),
        ("hills.jpg", false, "JPEG Image", "800 x 600"),
        ("notes.txt", false, "Text Document", "1 KB"),
        ("report.odt", false, "OpenDocument Text", "28 KB"),
        ("setup.exe", false, "Application", "412 KB"),
    ];
    let entries: Vec<Entry> = rows
        .iter()
        .enumerate()
        .map(|(i, (name, is_dir, kind, detail))| {
            let tint = if *is_dir { folder } else { file };
            Entry {
                id: i as u64,
                name: (*name).into(),
                icon: Some(square(16, tint).into()),
                icon32: Some(std::rc::Rc::new(square(32, tint))),
                icon48: Some(std::rc::Rc::new(square(48, tint))),
                thumb_icon: is_dir.then(|| square(THUMB_INNER, tint).into()),
                thumb: (!is_dir).then(|| square(80, tint).into()),
                tile: None,
                is_dir: *is_dir,
                link: i == 5,
                cut: i == 4,
                hidden: false,
                size: 1024 * (i as u64 + 1),
                sized: false,
                kind: (*kind).into(),
                modified: "14/09/2026 21:40".into(),
                mtime: None,
                detail: if detail.is_empty() {
                    vec![(*kind).into()]
                } else {
                    vec![(*detail).into(), (*kind).into()]
                },
                folder: String::new(),
                deleted: String::new(),
                space: None,
                ..Default::default()
            }
        })
        .collect();
    let mut sv = ShellView {
        entries,
        groups: if grouped {
            vec![
                Group {
                    title: "Folders".into(),
                    first: 0,
                },
                Group {
                    title: "Files".into(),
                    first: 2,
                },
            ]
        } else {
            Vec::new()
        },
        mode,
        sort: Some((0, true)),
        focus_ring: true,
        ..Default::default()
    };
    sv.selection.set_only(Some(2));
    sv
}

/// The grouped [`sample`] in List and the rect it lays out in at `cm`'s text size: two rows
/// to a column, room for a column and a half, scrolled to the end so "Files" starts half a
/// column off the left edge. Used by `examples/gallery.rs` and the pins.
pub fn scrolled_list_sample(cm: &ControlMetrics) -> (ShellView, Rect) {
    let u = cm.text;
    let pad = crate::classic::widgets::FIELD_PAD;
    let w = 2 * pad + u.len(COL_W) * 3 / 2;
    let h = 2 * pad + u.len(listview::GROUP_H) + 2 * list_cell(u).h + cm.scroll;
    let mut sv = sample(Mode::List, true);
    sv.left = i32::MAX;
    (sv, Rect::new(0, 0, w, h))
}

/// Computer in `mode`: two hard disks and a stick with their [`Space`], then a CD drive with
/// none, grouped as Explorer groups them, the stick selected. Used by `examples/gallery.rs` and
/// the drive pins.
pub fn drives_sample(mode: Mode) -> ShellView {
    let disk = |c: Color| {
        let square = |n: u32| {
            let mut sq = Canvas::new(n, n);
            sq.fill_rect(Rect::new(0, 0, n as i32, n as i32), c);
            Rc::new(sq)
        };
        (square(16), square(32), square(48))
    };
    let gb = |n: f64| (n * (1u64 << 30) as f64) as u64;
    let drives = [
        ("Local Disk (/)", "Local Disk", Some((40.0, 27.5))),
        ("Data (/srv/data)", "Local Disk", Some((465.0, 12.1))),
        (
            "STICK (/run/media/u/STICK)",
            "Removable Disk",
            Some((7.5, 6.9)),
        ),
        ("CD Drive (/dev/sr0)", "CD Drive", None),
    ];
    let entries = drives
        .iter()
        .enumerate()
        .map(|(i, (name, kind, space))| {
            let (icon, icon32, icon48) = disk(Color::rgb(160, 168, 184));
            let mut e = Entry {
                id: i as u64,
                name: (*name).into(),
                icon: Some(icon),
                icon32: Some(icon32),
                icon48: Some(icon48),
                is_dir: true,
                kind: (*kind).into(),
                space: space.map(|(total, free)| Space {
                    total: gb(total),
                    free: gb(free),
                    total_text: format!("{total:.1} GB"),
                    free_text: format!("{free:.1} GB"),
                }),
                ..Default::default()
            };
            e.detail = tile_detail(&e);
            e
        })
        .collect();
    let mut sv = ShellView {
        entries,
        groups: vec![
            Group {
                title: "Hard Disk Drives".into(),
                first: 0,
            },
            Group {
                title: "Devices with Removable Storage".into(),
                first: 2,
            },
        ],
        mode,
        columns: computer_columns(),
        fields: computer_fields(),
        sort: Some((0, true)),
        focus_ring: true,
        ..Default::default()
    };
    sv.selection.set_only(Some(2));
    sv
}

#[cfg(test)]
pub(crate) mod tests;
