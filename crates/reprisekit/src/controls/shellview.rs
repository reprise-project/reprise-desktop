//! The shell view: the file list of the Open/Save As dialog and of Explorer's folder window.
//!
//! List runs its rows down the columns, and each group starts a new column. A column is as wide as
//! its widest name, held to half the view; a host's [`LayoutCache`] measures each name once per
//! face and size, while a plain [`layout`] gives every column 196 px.
//!
//! Details delegates to `listview` through a transient `ListView` over `sv.entries`
//! (`with_details`). The icon modes live in [`crate::controls::shellgrid`]. List and Details rename
//! in `listview`'s single-line box, the icon modes in `iconview`'s wrapped one.

use crate::art::cmdglyph::CmdGlyph;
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
mod scrolled;
#[cfg(test)]
mod scrolled_tests;

pub use access::access;
use access::cells_area;
pub use details::{
    DetailsRows, Field, SortBy, bin_columns, bin_fields, cancel_move, columns, computer_fields,
    details_fields, drag_header, drop_header, fit_column, fit_name, move_column, press_header,
    resize_column, search_fields, sort, sort_by_column,
};
pub use drag::{DragRow, drag_image, grid_drag_cut};
pub use draw::draw;
pub use hit::{cell_hit, hit, name_hit};
pub use keys::{step, type_ahead};
#[cfg(test)]
pub(crate) use layout::{LAYOUTS, MEASURED, layout_titled, layout_with};
pub use layout::{LayoutCache, label_rect, layout, name_cut};
pub(crate) use marquee::drop_edge_of;
pub use marquee::{MARQUEE_SLOP, MarqueeDrag, drop_edge};
pub use near::{NEAR_SCREENS, THUMB_BUDGET, near_view, thumb_bytes, trim_thumbs};
pub use note::{Note, no_match, note_rects, on_note_button};
pub(crate) use rename::draw_wrapped_rename;
pub use rename::{edit_index_at, rename_rect};
pub use scroll::{
    bar_by, drag_hthumb, drag_thumb, ensure_visible, follow, hpage, hscroll, hstep, page, reveal,
    scroll, scroll_across, show_name, top_in, wheel,
};
pub use scrolled::Place;

pub const ROW_H: i32 = 17;
pub const ICON_PX: i32 = 16;
/// A List column's width with its names unmeasured, and the least its cap comes to.
const COL_W: i32 = 196;
const LIST_COL_GAP: i32 = 12;
const LIST_TOP: i32 = 2;

fn list_cell(u: TextUnits) -> Cell {
    Cell { w: u.len(COL_W), h: u.len(ROW_H), icon: list_icon_px(u), ..Cell::folder(u) }
}

pub use crate::controls::shellgrid::{
    GROUP_HEADER_H, ICON_CELL, THUMB_CELL, THUMB_FRAME, TILE_CELL, TILE_ICON,
};

/// The host fills the icons its modes need: `icon` for List and Details ([`list_icon_px`]),
/// `icon32` for Icons, `icon48` or `tile` for Tiles, `thumb` or `thumb_icon` ([`Mode::thumb_px`])
/// for Thumbnails. `id` is the host's own handle; reprisekit only carries it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub id: u64,
    pub name: String,
    /// The end of `name` that the view leaves off ([`Entry::label`]).
    pub hidden_ext: String,
    pub icon: Option<std::rc::Rc<Canvas>>,
    pub icon32: Option<std::rc::Rc<Canvas>>,
    pub icon48: Option<std::rc::Rc<Canvas>>,
    pub thumb_icon: Option<std::rc::Rc<Canvas>>,
    pub thumb: Option<std::rc::Rc<Canvas>>,
    /// The file's thumbnail at Tiles' size ([`tile_thumb`]).
    pub tile: Option<std::rc::Rc<Canvas>>,
    pub is_dir: bool,
    /// A shortcut; one to a folder lists as a file ([`Entry::is_folder`]).
    pub link: bool,
    /// A link whose target is gone: its icon wears [`crate::art::brokenmark`] in every view.
    pub broken: bool,
    pub cut: bool,
    /// A dot name or one its folder's `.hidden` lists; drawn faded, as a cut entry is.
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

impl Entry {
    /// `name` as the view shows it.
    pub fn label(&self) -> &str {
        self.name.strip_suffix(self.hidden_ext.as_str()).unwrap_or(&self.name)
    }
}

/// A drive's space in bytes, and the texts its Details cells show.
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

/// Entries wearing a pair's old icons wear its new ones
/// ([`ListingIcons::refetch`](crate::icontheme::ListingIcons::refetch)).
pub fn swap_icons(entries: &mut [Entry], swaps: &[(ListingSizes, ListingSizes)]) {
    let first = |s: [&Option<Rc<Canvas>>; 4]| s.into_iter().flatten().next().map(Rc::as_ptr);
    let new: HashMap<*const Canvas, &ListingSizes> =
        swaps.iter().filter_map(|(old, new)| Some((first(old.each_ref())?, new))).collect();
    for e in entries {
        let worn = [&e.icon, &e.icon32, &e.icon48, &e.thumb_icon];
        if let Some(n) = first(worn).and_then(|p| new.get(&p)) {
            [e.icon, e.icon32, e.icon48, e.thumb_icon] = (*n).clone();
        }
    }
}

impl Entry {
    /// Sorts among the folders and shows no size; a shortcut to a folder does not.
    pub fn is_folder(&self) -> bool {
        self.is_dir && !self.link
    }
}

/// A group covers `first` up to the next one's; `groups` must be sorted and within `entries`.
pub use crate::controls::listview::Group;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Thumbnails with pictures twice as large.
    LargeThumbnails,
    Thumbnails,
    #[default]
    Tiles,
    Icons,
    List,
    Details,
}

impl Mode {
    /// In the order of the variants, which is the View menu's: largest first.
    pub const ALL: [Mode; 6] = [
        Mode::LargeThumbnails,
        Mode::Thumbnails,
        Mode::Tiles,
        Mode::Icons,
        Mode::List,
        Mode::Details,
    ];

    /// The word that settings files keep.
    pub fn name(self) -> &'static str {
        match self {
            Mode::LargeThumbnails => "large-thumbnails",
            Mode::Thumbnails => "thumbnails",
            Mode::Tiles => "tiles",
            Mode::Icons => "icons",
            Mode::List => "list",
            Mode::Details => "details",
        }
    }

    pub fn from_name(name: &str) -> Option<Mode> {
        Mode::ALL.into_iter().find(|m| m.name() == name)
    }

    pub fn glyph(self) -> CmdGlyph {
        match self {
            Mode::LargeThumbnails => CmdGlyph::LargeThumbnails,
            Mode::Thumbnails => CmdGlyph::Thumbnails,
            Mode::Tiles => CmdGlyph::Tiles,
            Mode::Icons => CmdGlyph::Icons,
            Mode::List => CmdGlyph::List,
            Mode::Details => CmdGlyph::Details,
        }
    }

    /// The Views button's: Details goes back to the first.
    pub fn next(self) -> Mode {
        Mode::ALL[(self as usize + 1) % Mode::ALL.len()]
    }

    /// Whether each entry shows its picture in a frame.
    pub fn frames(self) -> bool {
        matches!(self, Mode::Thumbnails | Mode::LargeThumbnails)
    }

    /// 1 px border included. Views without frames answer Thumbnails', for a details pane's picture.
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

/// The host owns the selection, the scroll position and the entries, and tracks the pointer in
/// `bars` and `header`.
#[derive(Clone, Debug, PartialEq)]
pub struct ShellView {
    pub bars: Pointer<(Axis, ScrollHit)>,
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
    /// Rows in Details, px in the icon modes, unused by List. Drawn and scrolled from as
    /// [`top_in`] holds it.
    pub top: usize,
    pub focus_ring: bool,
    /// A marquee drag's rectangle in `Layout`'s coordinates; the host owns the drag.
    pub marquee: Option<Rect>,
    pub edit: Option<(usize, TextEdit)>,
    /// The entry a drag is hovering: highlighted like a selected one, never focused.
    pub drop_target: Option<usize>,
    /// Details' columns; widths are 100% px ([`resize_column`] maps a drag back).
    pub columns: Vec<listview::Column>,
    pub fields: Vec<Field>,
    /// The entry under the pointer ([`ShellView::hover`]), lit by a look that boxes its items.
    pub hot: Option<usize>,
    /// The view lacks the keyboard.
    pub inactive: bool,
    pub typed: crate::selection::TypeAhead,
    /// What the view says over its cells in place of items it cannot show.
    pub note: Option<Note>,
    /// A Details column title dragged sideways moves its column.
    pub reorder: bool,
    /// The Details column title held for a move ([`press_header`]).
    pub moving: Option<listview::ColumnMove>,
    /// The wheel's rows, and a sideways scroll's columns, short of a notch in List ([`wheel`],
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
            columns: columns(&details_fields()),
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

/// What the pointer lights: [`ShellView::lights`] before an event, [`ShellView::relit`] after it.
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

    /// True when the new hot entry changes what a look that boxes its items draws.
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

    /// The rects, logical px, that draw otherwise since the view was lit as `was`. All else about
    /// the view, its scroll too, must be as it was then.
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

    /// Scrolls to the top left, as `top` and `left` mean different units in each mode, and drops
    /// thumbnails of another size than `mode`'s.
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

/// In the caller's unscaled coordinates, already shifted by `left` and `top`: one cell per entry,
/// one header per group.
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
    /// The sizes it was laid out with, which Details' `listview` layout is rebuilt at.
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

/// Kind and [`size_text`]; none for a folder, the free space for a drive. A picture's
/// [`image_detail`] replaces them once its size is known.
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

pub fn image_detail(dims: (u32, u32), kind: &str) -> Vec<String> {
    vec![format!("{} x {}", dims.0, dims.1), kind.to_string()]
}

/// [`Mode::thumb_px`] of Thumbnails.
pub const THUMB_INNER: u32 = (THUMB_FRAME - 2) as u32;

/// Fitted inside a square of `side` ([`Mode::thumb_px`]), never past the picture's own size, in
/// device px at `scale`.
pub fn fit_thumb(thumb: Canvas, dims: (u32, u32), side: u32, scale: i32) -> Canvas {
    let s = scale as u32;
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

/// Fitted inside [`TILE_ICON`], never past the picture's own size, centred on a clear square, in
/// device px at `scale`. One that fills it and is opaque at its corners has a 1 px [`TILE_EDGE`].
pub fn tile_thumb(thumb: &Canvas, dims: (u32, u32), scale: i32) -> Canvas {
    let s = scale.max(1) as u32;
    let side = TILE_ICON as u32 * s;
    let mut pic = fit_thumb(thumb.clone(), dims, TILE_ICON as u32, scale).at_scale(1);
    let (w, h) = (pic.width, pic.height);
    let corners = [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)];
    let opaque = |(x, y): (u32, u32)| pic.pixels[(y * w + x) as usize] >> 24 == 0xff;
    if w.max(h) == side && corners.into_iter().all(opaque) {
        for y in 0..h {
            for x in 0..w {
                if x < s || y < s || x >= w - s || y >= h - s {
                    pic.pixels[(y * w + x) as usize] = TILE_EDGE.argb();
                }
            }
        }
    }
    crate::icon::centred(pic, side).at_scale(scale)
}

/// `thumb` standing in a drawn folder ([`crate::art::folderpic`]) that fills a square of `side`.
pub fn folder_thumb(thumb: &Canvas, dims: (u32, u32), side: u32, scale: i32) -> Canvas {
    let (sw, sh) = thumb.device_size();
    let px = |x, y| thumb.pixels[(y * sw + x) as usize];
    crate::art::folderpic::draw(side, scale, dims, (sw, sh), px).at_scale(scale)
}

/// Bytes rounded up to whole KB, as Explorer's Size column and a tile show them. The status bar,
/// Details pane and infotip use [`crate::i18n::short_size`].
pub fn size_text(bytes: u64) -> String {
    tr!("shellview-size-kb", kb = bytes.div_ceil(1024))
}

/// List and Details' icon column at text size `u`, the size a host fetches `Entry::icon` at.
pub fn list_icon_px(u: TextUnits) -> i32 {
    u.len(ICON_PX)
}

/// [`crate::icontheme::ListingIcons::sizes`] for a view in `mode` at text size `u`: List and
/// Details', Icons', Tiles', then Thumbnails'.
pub fn listing_px(mode: Mode, u: TextUnits) -> [i32; 4] {
    let tiles = crate::icontheme::LISTING_PX[2];
    [list_icon_px(u), crate::controls::iconview::grid_icon_px(u), tiles, mode.thumb_px() as i32]
}

/// `icon32` once the icon column (`slot` px at scale `s`) is 32 px and it fits there, else `icon`.
pub fn list_icon(e: &Entry, slot: i32, s: i32) -> Option<&std::rc::Rc<Canvas>> {
    (e.icon32.as_ref()).filter(|c| slot >= 32 && c.height as i32 <= slot * s).or(e.icon.as_ref())
}

/// Which of [`ListingIcons::sizes`](crate::icontheme::ListingIcons::sizes) `mode` draws.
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

/// For the gallery and the preview test: one entry selected and focused, one cut, one a
/// shortcut, with flat squares for icons.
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
                is_dir: *is_dir,
                link: i == 5,
                cut: i == 4,
                size: 1024 * (i as u64 + 1),
                kind: (*kind).into(),
                modified: "14/09/2026 21:40".into(),
                detail: if detail.is_empty() {
                    vec![(*kind).into()]
                } else {
                    vec![(*detail).into(), (*kind).into()]
                },
                ..Default::default()
            }
        })
        .collect();
    let mut sv = ShellView {
        entries,
        groups: if grouped {
            vec![
                Group { title: "Folders".into(), first: 0 },
                Group { title: "Files".into(), first: 2 },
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

/// For the gallery and the pins: [`sample`] in List with groups, scrolled so "Files"
/// starts half a column off the left edge.
pub fn scrolled_list_sample(cm: &ControlMetrics) -> (ShellView, Rect) {
    let u = cm.text;
    let pad = crate::classic::widgets::FIELD_PAD;
    let w = 2 * pad + u.len(COL_W) * 3 / 2;
    let h = 2 * pad + u.len(listview::GROUP_H) + 2 * list_cell(u).h + cm.scroll;
    let mut sv = sample(Mode::List, true);
    sv.left = i32::MAX;
    (sv, Rect::new(0, 0, w, h))
}

/// For the gallery and the pins: two hard disks and a stick with their [`Space`], then a
/// CD drive with none.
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
        ("STICK (/run/media/u/STICK)", "Removable Disk", Some((7.5, 6.9))),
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
            Group { title: "Hard Disk Drives".into(), first: 0 },
            Group { title: "Devices with Removable Storage".into(), first: 2 },
        ],
        mode,
        columns: columns(&computer_fields()),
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
