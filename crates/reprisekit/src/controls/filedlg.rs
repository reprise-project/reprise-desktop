//! The Open and Save As dialog. Unlike other dialogs in this crate it does
//! not compose into [`form::Form`]: it owns its focus order and client area,
//! and a host wires `key`/`hit`/`click`/`release` directly.
//!
//! No file system access: a click that wants a folder emits
//! [`Event::NeedListing`] with the host's opaque [`FolderId`] (or
//! [`Event::NeedPlace`] with a places tile index); the host answers with
//! [`FileDlg::set_listing`].
//!
//! The client opens at `CLIENT` and resizes no narrower; a host window held shorter than
//! that takes the height out of the shell view (see `set_size`).
//! Folders list by Name ascending; a Details column click re-sorts
//! (`shellview::sort_by_column`) and the sort carries to the next folder.
//! Recent Items lists by last use, newest first ([`FileDlg::set_listing_by_use`]).
//! Hosts keep the view and sort for the next dialog ([`Remembered`]).
//! The Views popup is a [`menu`](super::menu) context menu with a radio
//! bullet on the current mode.

use crate::art::icons;
use crate::classic::widgets::{BUTTON_W, BarHit};
use crate::controls::combo::{self, Combo};
use crate::controls::droplist;
use crate::controls::form;
use crate::controls::menu::MenuCtx;
use crate::controls::metrics::ControlMetrics;
use crate::controls::pathcomplete::{PathComplete, Scope};
use crate::controls::placesbar::{self, Place, PlacesBar};
use crate::controls::scrollbar::ThumbDrag;
use crate::controls::shellview::{self, Mode, ShellView};
use crate::controls::toolbar::{self, ToolBar};
use crate::history::History;
use crate::pointer::{Nav, PartCarry};
use crate::raster::{Canvas, Rect};
use crate::selection::Mods;
use crate::text::{TextRenderer, access_key, split_mnemonic};
use crate::textedit::{EditKey, FieldPress, TextEdit};
use crate::theme::{TextUnits, Theme};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

mod access_tree;
mod chrome;
mod context;
mod drag;
mod draw;
mod found;
mod keys;
mod layout;
mod pointer;
mod popped;
mod remembered;

pub use chrome::{NavDrive, SHELL_CLIENT};
pub use drag::NameLanding;
pub use found::found_path;
pub use popped::Popped;
pub use remembered::Remembered;

/// A host-assigned folder handle, opaque to this module.
pub type FolderId = u64;

/// The pattern a Files of type label carries in its closing parentheses:
/// `*.txt` in "Text Documents (*.txt)", `*.*` in "All Files (*.*)".
/// None for a label without one ("Programs"), whose listing is the
/// host's own business.
pub fn type_pattern(label: &str) -> Option<&str> {
    let inner = label.trim_end().strip_suffix(')')?;
    let inner = &inner[inner.rfind('(')? + 1..];
    inner.contains(['*', '?']).then_some(inner)
}

/// Whether `pattern` keeps a file named `name`: any of its `;`-separated
/// globs (`crate::glob`, case folded) matches the whole name. `*.*`
/// keeps every name, with an extension or without.
pub fn pattern_keeps(pattern: &str, name: &str) -> bool {
    pattern
        .split(';')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .any(|p| p == "*.*" || crate::glob::matches(p, name))
}

/// `txt` for `*.txt`, `html` for `*.html;*.htm` or `*.[hH][tT][mM][lL]`: the extension of the
/// pattern's first glob that is one plain `*.ext`, a letter's two cases in brackets read as the
/// lower one. None when no glob is (`*.*`, `*`, `*.tar.gz`).
pub fn pattern_ext(pattern: &str) -> Option<String> {
    pattern.split(';').find_map(glob_ext)
}

/// Whether `s`, what follows a typed name's last dot, can be an extension: `7z` can, the end of a
/// date (`2026.12.24`) or of a sentence (`v1.2 final`) cannot. Spaces at its end count for nothing.
fn reads_as_ext(s: &str) -> bool {
    let s = s.trim_end();
    !s.contains(' ') && s.contains(char::is_alphabetic)
}

fn glob_ext(glob: &str) -> Option<String> {
    let mut rest = glob.trim().strip_prefix("*.")?;
    let mut ext = String::new();
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        match c {
            '[' => {
                let (class, after) = rest.split_once(']')?;
                let mut cs = class.chars();
                let (Some(a), Some(b), None) = (cs.next(), cs.next(), cs.next()) else {
                    return None;
                };
                if a == b || !a.to_lowercase().eq(b.to_lowercase()) {
                    return None;
                }
                ext.extend(a.to_lowercase());
                rest = after;
            }
            '*' | '?' | ']' | '.' | ' ' | '/' | '\\' => return None,
            c => ext.push(c),
        }
    }
    (!ext.is_empty()).then_some(ext)
}

/// A Look in row above the pinned folders; the one whose `id` is the folder shown is picked.
#[derive(Clone, Debug, PartialEq)]
pub struct Crumb {
    pub id: FolderId,
    pub label: String,
    pub depth: usize,
    /// None wears the folder icon ([`FileDlg::set_folder_icon`]).
    pub icon: Option<Canvas>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub id: FolderId,
    pub parent: Option<FolderId>,
    pub crumbs: Vec<Crumb>,
    pub entries: Vec<shellview::Entry>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DlgMode {
    Open,
    Save,
    /// The host lists folders only, and Accept picks one.
    Folder,
}

/// Per-dialog settings; `title` is carried for the host's caption.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fields {
    pub title: String,
    pub accept_label: String,
    pub filters: Vec<String>,
    pub mode: DlgMode,
}

/// The client area at its opening size (563x477 frame).
pub const CLIENT: (i32, i32) = (555, 451);

const MARGIN: i32 = 6;
fn lookin_label(saves: bool) -> String {
    match saves {
        true => tr!("filedlg-save-in"),
        false => tr!("filedlg-look-in"),
    }
}

/// The name field's label: a folder picker names a folder.
fn filename_label(mode: DlgMode) -> String {
    match mode {
        DlgMode::Folder => tr!("filedlg-folder"),
        DlgMode::Open | DlgMode::Save => tr!("filedlg-file-name"),
    }
}

fn filetype_label() -> String {
    tr!("filedlg-file-type")
}

fn cancel_label() -> String {
    tr!("cancel")
}
/// [`FileDlg::labels`]: each label's text with its access key.
struct Labels<'a> {
    lookin: Cow<'static, str>,
    filename: Cow<'static, str>,
    filetype: Cow<'static, str>,
    accept: Cow<'a, str>,
}

/// `label` with an access key outside `taken`: its own when free, else its first letter not taken,
/// else none.
pub fn key_around<'a>(label: impl Into<Cow<'a, str>>, taken: &[char]) -> Cow<'a, str> {
    let label = label.into();
    let free = |c: char| c.is_alphanumeric() && c.to_lowercase().all(|l| !taken.contains(&l));
    if access_key(&label).is_some_and(free) {
        return label;
    }
    let (plain, _) = split_mnemonic(&label);
    let mut out = String::with_capacity(plain.len() + 2);
    let mut keyed = false;
    for c in plain.chars() {
        if !keyed && free(c) {
            out.push('&');
            keyed = true;
        }
        if c == '&' {
            out.push('&');
        }
        out.push(c);
    }
    if !keyed && !label.contains('&') {
        return label;
    }
    out.into()
}

/// Label text x: "Look in:" at 55, the wider "Save in:" at 52, "File name:" and
/// "Files of type:" at 102.
const LOOKIN_LABEL_X: i32 = 55;
const SAVEIN_LABEL_X: i32 = 52;
pub const ROW_LABEL_X: i32 = 102;
/// How far the File name label's text box sits below its field's top;
/// the Look in and Files of type labels sit 1 and 2 px higher.
const LABEL_DY: i32 = 5;
const LOOKIN_X: i32 = 99;
const LOOKIN_Y: i32 = 8;
const LOOKIN_H: i32 = 22;
/// The toolbar starts 12 px right of the combo and its four buttons end
/// 84 px short of the client's right edge, which stays empty.
const TOOLBAR_GAP: i32 = 12;
const TOOLBAR_MARGIN: i32 = 84;
const TOOLBAR_Y: i32 = 8;
const SHELL_Y: i32 = 37;

/// The places bar runs past the shell view down to the Files of type row's bottom.
const PLACES_H: i32 = 403;
const GAP_COL: i32 = 6;
const SHELL_X: i32 = MARGIN + placesbar::WIDTH + GAP_COL;
const GAP_ROW: i32 = 9;
/// The File name row: a 22 px field from x 195 with Open 33 px past its
/// right end. The Files of type row: a 21 px combo, Cancel 2 px above
/// its top.
const FILENAME_Y: i32 = 394;
const FILENAME_H: i32 = 22;
const FILETYPE_Y: i32 = 422;
const FILETYPE_H: i32 = 21;
pub const FIELD_X: i32 = 195;
const FIELD_BUTTON_GAP: i32 = 33;
/// The gap in a client too narrow for `FIELD_BUTTON_GAP`.
const FIELD_BUTTON_LEAST: i32 = 8;
const CANCEL_DY: i32 = -2;
const GRIP: i32 = 16;

/// The top of a host's extra rows (`FileDlg::set_extra`), 8 px under the
/// Files of type field, in client coordinates.
pub const EXTRA_Y: i32 = FILETYPE_Y + FILETYPE_H + 8;

fn rows(r: Rect, cm: &ControlMetrics) -> Rect {
    Rect::new(r.x, r.y + cm.file_dlg_dy, r.width, r.height)
}

/// The File name and Files of type fields' width in a client `client_w`
/// wide: an extra row lines up with them from `FIELD_X`.
pub fn field_w(client_w: i32) -> i32 {
    client_w - MARGIN - BUTTON_W - FIELD_BUTTON_GAP - FIELD_X
}

/// How far an extra row may run from `FIELD_X` in a client `client_w` wide: to the right
/// margin, under the buttons.
pub fn extra_w(client_w: i32) -> i32 {
    client_w - MARGIN - FIELD_X
}

/// What the file list gives up for the line over File name ([`FileDlg::again`]).
const AGAIN_H: i32 = 24;

const SHELL_H: i32 = FILENAME_Y - GAP_ROW - SHELL_Y;
/// The view's part of the shell chrome's least height: a header and three rows.
const SHELL_LEAST: i32 = 64;
/// The narrowest view the places bar stands beside: File name keeps some twelve letters.
const SHELL_LEAST_W: i32 = 260;
/// The Look in field's icon (the current crumb's) sits 6 px in and 3
/// down; the name starts 4 px past it.
const LOOKIN_ICON_X: i32 = 6;
const LOOKIN_ICON_Y: i32 = 3;
const LOOKIN_ICON_GAP: i32 = 3;
const LOOKIN_ICON_PX: i32 = 16;

/// The Look in field's folder icon slot in `field`, grown with the text by `u`.
fn lookin_icon(field: Rect, u: TextUnits) -> Rect {
    let side = u.len(LOOKIN_ICON_PX);
    let y = field.y + u.len(LOOKIN_ICON_Y) + (field.height - u.len(LOOKIN_H)) / 2;
    Rect::new(field.x + u.len(LOOKIN_ICON_X), y, side, side)
}

fn views_items() -> [(String, Mode); 6] {
    [
        (tr!("filedlg-view-large-thumbnails"), Mode::LargeThumbnails),
        (tr!("filedlg-view-thumbnails"), Mode::Thumbnails),
        (tr!("filedlg-view-tiles"), Mode::Tiles),
        (tr!("filedlg-view-icons"), Mode::Icons),
        (tr!("filedlg-view-list"), Mode::List),
        (tr!("filedlg-view-details"), Mode::Details),
    ]
}

const TOOLBAR_BACK: usize = 0;
const TOOLBAR_UP: usize = 1;
const TOOLBAR_NEW_FOLDER: usize = 2;
const TOOLBAR_VIEWS: usize = 3;

/// What a point inside `CLIENT` landed on; `click` turns it into an [`Event`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    FileName,
    FileType(combo::Hit),
    Accept,
    Cancel,
    Places(usize),
    /// The places bar's scrollbar, shown once pinned tiles overflow it.
    PlacesBar(BarHit),
    Shell(shellview::Hit),
    LookIn(combo::Hit),
    ToolBar(usize),
    Extra(form::Hit),
    Grip,
    /// The context menu's level and row; `None` on its border or a separator.
    Menu {
        level: usize,
        row: Option<usize>,
    },
    /// In the rename box, at this byte of its text.
    Rename(usize),
    /// A row of File name's completion list.
    Completion(usize),
    /// The nav row over the glass ([`chrome`]).
    Nav(crate::controls::navrow::Hit),
    /// A part of the command bar.
    Commands(crate::controls::commandbar::Hit),
    /// The navigation pane's tree.
    NavPane(crate::controls::treeview::Hit),
}

/// What happened after a key or a click. `Redraw` is a change to this
/// control's own pixels only.
#[derive(Debug)]
pub enum Event {
    None,
    Redraw,
    /// Of the dialog's own px, only those of [`FileDlg::edited_rect`] changed.
    Edited,
    NeedListing(FolderId),
    /// The chevron after a crumb opened on this folder: the host lists its subfolders off the
    /// loop and hands them to [`FileDlg::set_chevron`].
    NeedChevron(FolderId),
    /// A path typed into the address: the host goes there as it goes to a folder typed into
    /// File name, or to the folder holding a typed file, which it then selects.
    GoTo(String),
    /// The places bar tile at this index, in the order `new` took them.
    NeedPlace(usize),
    /// New Folder: the host makes a folder of this name, numbered past the names taken, and
    /// hands it to [`FileDlg::expect`] to be renamed.
    CreateFolder(String),
    /// F5, Ctrl+R, the menu's Refresh, or Hidden Items moved ([`FileDlg::show_hidden`]): the host
    /// lists the folder again.
    Refresh,
    /// Pin to Places (`pin`) or Unpin from Places on the shown folder's entry `name`.
    PinEntry {
        name: String,
        pin: bool,
    },
    /// Unpin from Places on the pinned tile at this index.
    UnpinPlace(usize),
    /// Move Up (`up`) or Move Down on the pinned tile at this index.
    ShiftPlace {
        tile: usize,
        up: bool,
    },
    /// The rename box closed on a new name for the entry `from`. The host renames it, then
    /// hands `to` to [`FileDlg::expect`], or [`FileDlg::resume_rename`] when it cannot.
    Rename {
        from: String,
        to: String,
    },
    /// Delete on these entries: the host deletes them as Explorer's Delete does, asking first
    /// as its Recycle Bin settings say; `erase` (Shift+Delete) deletes them for good.
    Delete {
        names: Vec<String>,
        erase: bool,
    },
    /// The names to accept: one typed or selected name, several quoted
    /// ones in the File name field's order, or `.` for the open folder in
    /// folder mode.
    Accept(Vec<String>),
    /// Files of type moved to this filter; the host lists the folder again.
    /// A pattern typed into File name stops filtering (see `Wildcard`).
    FilterChanged(usize),
    /// Open: File name's last part held `*` or `?`. `dir` is its folder part as typed; once that
    /// is a folder the host calls `FileDlg::apply_wildcard`, else it accepts `name`.
    Wildcard {
        dir: String,
        name: String,
    },
    /// The size grip was pressed: the host resizes its window from the
    /// lower-right corner, and hands the new size to `set_size`.
    Resize,
    /// Enter in the search: the host searches below the folder shown for `text` off the loop
    /// and hands what it finds to [`FileDlg::set_found`] with `serial`. It stops the search once
    /// [`FileDlg::searching`] names another.
    Search {
        serial: u64,
        text: String,
    },
    Cancel,
}

/// The names in a File name field: each `"quoted"` run when the field
/// starts with a quote, else the whole text as one name (spaces kept),
/// else none for a blank field.
pub fn split_names(field: &str) -> Vec<String> {
    if field.trim_start().starts_with('"') {
        field.split('"').skip(1).step_by(2).filter(|s| !s.is_empty()).map(str::to_string).collect()
    } else if field.trim().is_empty() {
        Vec::new()
    } else {
        vec![field.to_string()]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    FileName,
    FileType,
    Extra,
    Accept,
    Cancel,
    Places,
    Shell,
    LookIn,
    /// The nav row's address, its crumbs swapped for the typed path.
    Address,
    Search,
    Commands,
    NavPane,
    /// The toolbar right of Look in, on its button [`FileDlg::toolbar_stop`].
    ToolBar,
}

/// A scrollbar of the dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bar {
    /// The file list's, down or across.
    Shell,
    /// The navigation pane's.
    Pane,
    Places,
    LookIn,
    FileType,
}

const FOCUS_ORDER: [Focus; 9] = [
    Focus::FileName,
    Focus::FileType,
    Focus::Extra,
    Focus::Accept,
    Focus::Cancel,
    Focus::Places,
    Focus::Shell,
    Focus::LookIn,
    Focus::ToolBar,
];

/// Tab's order under the shell chrome: down from the nav row to the buttons.
const CHROME_ORDER: [Focus; 10] = [
    Focus::Address,
    Focus::Search,
    Focus::Commands,
    Focus::NavPane,
    Focus::Shell,
    Focus::FileName,
    Focus::FileType,
    Focus::Extra,
    Focus::Accept,
    Focus::Cancel,
];

/// The dialog's geometry inside a caller-given rect, rebuilt by `hit` and
/// `draw` rather than cached on the model. `key` and `click` lay out only
/// the shell view.
struct Layout {
    lookin_label: Rect,
    lookin: combo::Layout,
    toolbar: Rect,
    toolbar_rects: Vec<Rect>,
    places: Rect,
    places_rects: Vec<Rect>,
    filename_label: Rect,
    filename: Rect,
    accept: Rect,
    filetype_label: Rect,
    filetype: combo::Layout,
    cancel: Rect,
    shell: Rc<shellview::Layout>,
    grip: Rect,
    /// The shell's chrome under a look whose glass runs under the client.
    chrome: Option<chrome::Layout>,
}

/// The Open/Save As file dialog; owns its focus order and history.
#[derive(Clone, Debug, PartialEq)]
pub struct FileDlg {
    fields: Fields,
    /// Ctrl and Shift select several files. Honoured in `Open` only.
    pub multiple: bool,
    /// A line over File name asks to confirm the choice again.
    pub again: bool,
    /// The folder picked is one to save in ([`FileDlg::set_saves`]).
    saves: bool,
    places: PlacesBar,
    /// The wheel's rows short of a notch, over the places and the two combos.
    wheel: PartCarry<Focus>,
    /// Each tile's folder, in the order `new` took the tiles: the tile the folder shown is lights.
    place_folders: Vec<Option<FolderId>>,
    /// The shown folder's entries that are pinned ([`FileDlg::set_pinned_entries`]).
    pinned_entries: Vec<String>,
    toolbar: ToolBar,
    lookin: Combo,
    shell: ShellView,
    filename: TextEdit,
    /// File name's path completion, relative names from the open folder.
    complete: PathComplete,
    filetype: Combo,
    parent: Option<FolderId>,
    crumbs: Vec<Crumb>,
    /// The folder icon Look in's rows wear ([`FileDlg::set_folder_icon`]).
    folder_icon: Option<Canvas>,
    /// None until the first folder lands.
    history: Option<History<FolderId>>,
    /// The steps to the folder Back, Forward or the recent places asked for, not listed yet.
    jumping: isize,
    focus: Focus,
    /// Whether the host's window has the keyboard ([`FileDlg::set_keyboard`]).
    keyboard: bool,
    /// The toolbar button the keyboard last stood on.
    toolbar_at: usize,
    /// The background menu's View > Hidden Items, or Ctrl+H: the host lists dot names and those
    /// a folder's `.hidden` lists.
    show_hidden: bool,
    extra: Option<(form::Form, i32)>,
    /// The extra items' widths as the host set them: a narrow client shortens the items.
    extra_widths: Vec<i32>,
    /// The Files of type rows the extra rows apply to, greyed on the others; None leaves their
    /// greying to the host.
    extra_types: Option<Vec<usize>>,
    /// File name as Save last matched Files of type to it ([`FileDlg::type_follows_name`]).
    name_seen: String,
    /// Extensions a Files of type change took off File name, newest last: a row picked again
    /// puts the user's spelling back (`.jpeg` stays `.jpeg`).
    left_exts: Vec<String>,
    /// [`FileDlg::set_type_patterns`].
    type_patterns: Vec<String>,
    /// The sort a listing by last use set aside ([`FileDlg::set_listing_by_use`]); None in any
    /// other.
    used_aside: Option<(usize, bool)>,
    /// The client size the host's window has now, no narrower than
    /// `min_client`; see `set_size`.
    size: (i32, i32),
    /// The File name text the user typed or the host set, as opposed to
    /// a selection shown in the field: it comes back when the selection
    /// that replaced it is entered as a folder.
    typed: String,
    /// The name the host gave ([`FileDlg::set_file_name`]), under the extension Files of type last
    /// gave it. While File name reads so, edited and put back or not, it is one file name
    /// ([`FileDlg::one_name`]).
    given: Option<String>,
    /// The entry's name File name last took from the list, one name likewise.
    picked: Option<String>,
    /// The path of a file dropped on File name from another folder. While File name reads so it is
    /// looked up as a path and keeps its extension.
    dropped: Option<String>,
    /// File name's text for several files and their names ([`FileDlg::quote_names`]).
    quoted: Option<(String, Vec<String>)>,
    /// The pattern typed into File name that filters the view in place
    /// of Files of type, until another type is picked.
    wildcard: Option<String>,
    /// A drag resting on File name: its logical x, and the first byte shown while it rests.
    name_drop: Option<(i32, usize)>,
    context: Option<context::Context>,
    /// A marquee drag in the list of a dialog that picks several ([`FileDlg::click_at`]).
    marquee: Option<shellview::MarqueeDrag>,
    /// A Details divider held: its column, the press's x and the column's width at the press.
    resizing: Option<(usize, i32, i32)>,
    /// The scrollbar whose thumb or arrow the pointer holds.
    thumb: Option<(Bar, ThumbDrag)>,
    /// The part under the last press, and whether the pointer is on it, kept while `thumb` holds.
    pressed: Option<(Hit, bool)>,
    /// The left button in File name.
    name_press: FieldPress,
    /// The left button in the rename box.
    rename_press: FieldPress,
    /// An entry to select once a listing has it, and whether to rename it ([`FileDlg::expect`]); a
    /// key or press drops it, as what the person picks stays.
    expected: Option<(String, bool)>,
    drawn: Drawn,
    /// How its 100% layout grows with the text ([`FileDlg::set_text`]).
    text: TextUnits,
    /// Rename boxes opened so far, which tells a paste's box from a later one.
    renames: u64,
    /// Where the last paste key was pressed ([`FileDlg::paste`]).
    paste_to: Option<NamePaste>,
    chrome: chrome::Chrome,
}

/// The field a paste was asked in: a rename box, by [`FileDlg`]'s `renames` when it opened,
/// File name, or the nav row's address or search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NamePaste {
    Rename(u64),
    FileName,
    Address,
    Search,
}

/// [`FileDlg::kept_view`]: the view a relist of the folder shown carries over.
struct KeptView {
    selected: Vec<String>,
    focus: Option<String>,
    anchor: Option<String>,
    placed: bool,
    edit: Option<(String, TextEdit)>,
    scroll: (i32, usize),
    thumbs: HashMap<String, KeptThumb>,
}

/// A picture's thumbnail and the Tiles lines it brought, by its entry's stamp.
struct KeptThumb {
    mtime: Option<i64>,
    thumb: Option<Rc<Canvas>>,
    detail: Vec<String>,
}

/// What the open lists and menus are laid out with.
#[derive(Clone)]
pub struct Fit {
    pub text: Rc<TextRenderer>,
    pub px: u32,
    pub menu_hover_ms: i32,
    /// The room of a menu on popups: the output.
    pub within: Rect,
}

impl Default for Fit {
    fn default() -> Fit {
        let Theme { fonts, metrics, .. } = Theme::default();
        Fit {
            text: Rc::new(TextRenderer::deferred(&fonts)),
            px: fonts.size_px,
            menu_hover_ms: metrics.menu_hover_ms,
            within: Rect::new(0, 0, CLIENT.0, CLIENT.1),
        }
    }
}

impl Fit {
    fn menu_ctx<'a>(&'a self, theme: &'a Theme) -> MenuCtx<'a> {
        MenuCtx { text: &self.text, theme, within: self.within }
    }
}

/// What the last draw left for `hit`, `access`, the keys and the clicks, which lay the dialog out
/// without a theme, and some without text. Not dialog state: it compares equal.
#[derive(Clone, Default)]
struct Drawn {
    controls: Cell<ControlMetrics>,
    /// The look lights the part under the pointer.
    lights: Cell<bool>,
    view: shellview::LayoutCache,
    look: RefCell<crate::look::Look>,
    /// The look takes the shell's chrome.
    chrome: Cell<bool>,
    chrome_layout: RefCell<Option<chrome::Layout>>,
    /// The toolbar's Views button, for the menu under it.
    views: Cell<Rect>,
    fit: Fit,
    /// In device px per logical px, for the menus' icons.
    icon_scale: Cell<i32>,
    /// The crumbs « held when it last opened.
    folded: Cell<usize>,
    /// File name's first byte shown.
    name_first: Cell<usize>,
}

impl PartialEq for Drawn {
    fn eq(&self, _: &Drawn) -> bool {
        true
    }
}

impl std::fmt::Debug for Drawn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Drawn")
    }
}

impl FileDlg {
    /// File name's first byte as last drawn, kept to the text it holds now.
    fn name_first(&self) -> usize {
        let n = self.drawn.name_first.get();
        let t = &self.filename.text();
        if n <= t.len() && t.is_char_boundary(n) { n } else { 0 }
    }

    /// File name's completion and its edit, for a host that lists what it wants.
    pub fn completion(&mut self) -> (&mut PathComplete, &mut TextEdit) {
        if self.fields.mode == DlgMode::Save {
            self.complete.pattern = self.picked_pattern();
        }
        (&mut self.complete, &mut self.filename)
    }

    fn completion_layout(&self, lay: &Layout) -> droplist::Layout {
        droplist::layout(&self.complete.list, lay.filename, None, &self.drawn.controls.get())
    }
}

impl FileDlg {
    /// For a host that shows the popups, each time before it does: an open menu takes the icons and
    /// the greying its rows have now.
    pub fn fit_popups(&mut self, fit: Fit) {
        self.drawn.fit = fit;
        self.refresh_menu();
    }

    /// The host calls `set_listing` before the first draw.
    pub fn new(fields: Fields, places: Vec<Place>) -> FileDlg {
        let filter_items: Vec<&str> = fields.filters.iter().map(String::as_str).collect();
        // The list shows no more rows than fit over the field, and scrolls past them.
        let mut filetype = Combo::new(&filter_items, 0, filter_items.len().max(1));
        let fit = ((FILETYPE_Y - 2) / combo::SHELL_ROW_H).max(1) as usize;
        filetype.rows = filetype.rows.min(fit);
        let mut dlg = FileDlg {
            multiple: false,
            again: false,
            saves: false,
            toolbar: ToolBar {
                items: vec![
                    // Back is a plain 23 px button here: no drop arrow
                    // on it even with history behind it.
                    toolbar::Item::Button {
                        id: toolbar::BACK,
                        icon: None,
                        label: None,
                        enabled: false,
                    },
                    toolbar::Item::Button {
                        id: toolbar::UP,
                        icon: None,
                        label: None,
                        enabled: false,
                    },
                    toolbar::Item::Button {
                        id: toolbar::NEW_FOLDER,
                        icon: None,
                        label: None,
                        enabled: true,
                    },
                    toolbar::Item::DropButton {
                        id: toolbar::VIEWS,
                        icon: Some(icons::VIEWS_16.canvas()),
                        label: None,
                        enabled: true,
                    },
                ],
                ..ToolBar::default()
            },
            lookin: Combo::new(&[], 0, 8),
            shell: ShellView {
                mode: Mode::List,
                sort: Some((0, true)),
                inactive: true,
                ..Default::default()
            },
            given: None,
            dropped: None,
            picked: None,
            quoted: None,
            filename: TextEdit::new("", false),
            complete: PathComplete::new(match fields.mode {
                DlgMode::Save => Scope::Save,
                DlgMode::Open | DlgMode::Folder => Scope::Relative,
            }),
            filetype,
            places: PlacesBar { places, ..PlacesBar::default() },
            wheel: PartCarry::default(),
            place_folders: Vec::new(),
            pinned_entries: Vec::new(),
            parent: None,
            crumbs: vec![],
            folder_icon: None,
            history: None,
            jumping: 0,
            focus: Focus::FileName,
            keyboard: true,
            toolbar_at: TOOLBAR_UP,
            show_hidden: false,
            extra: None,
            extra_widths: Vec::new(),
            extra_types: None,
            name_seen: String::new(),
            left_exts: Vec::new(),
            type_patterns: Vec::new(),
            used_aside: None,
            size: CLIENT,
            typed: String::new(),
            wildcard: None,
            name_drop: None,
            context: None,
            marquee: None,
            resizing: None,
            thumb: None,
            pressed: None,
            name_press: FieldPress::default(),
            rename_press: FieldPress::default(),
            expected: None,
            drawn: Drawn::default(),
            text: TextUnits::ONE,
            renames: 0,
            paste_to: None,
            chrome: chrome::Chrome::new(),
            fields,
        };
        dlg.build_pane();
        dlg
    }

    /// A relist of the folder shown
    /// keeps the view and a menu whose rows still do the same; it waits behind search results.
    pub fn set_listing(&mut self, folder: Folder) {
        self.land(folder, false);
    }

    /// [`FileDlg::set_listing`] for a folder the host lists by last use, newest first (Recent
    /// Items): it keeps that order until a Details column sorts it. The next folder sorts by that
    /// column, or else as the one before it did.
    pub fn set_listing_by_use(&mut self, folder: Folder) {
        self.land(folder, true);
    }

    fn land(&mut self, folder: Folder, by_use: bool) {
        let same = self.folder() == Some(folder.id);
        if same && self.found_shown() {
            self.chrome.unsearched = Some(folder.entries);
            return;
        }
        let kept = (same && !self.shell.entries.is_empty()).then(|| self.kept_view());
        let menu = self.context.take().filter(|_| same);
        let chosen = self.shell.selection.len();
        if !same {
            self.expected = None;
            self.end_found();
            self.complete.forget();
        }
        let steps = std::mem::take(&mut self.jumping);
        match &mut self.history {
            None => self.history = Some(History::new(folder.id)),
            Some(h) if h.peek(steps) == Some(&folder.id) => _ = h.go(steps),
            Some(_) if same => {}
            Some(h) => h.visit(folder.id),
        }
        self.parent = folder.parent;
        // The deepest row naming the folder: `/` is Computer and, under it, its drive.
        let selected = (folder.crumbs.iter().rposition(|c| c.id == folder.id))
            .unwrap_or(folder.crumbs.len().saturating_sub(1));
        self.crumbs = folder.crumbs;
        self.lookin = Combo::with_items(self.lookin_items(), selected, 8);
        self.light_place();
        self.shell.set_entries(folder.entries);
        match (by_use, self.used_aside) {
            (true, None) => self.used_aside = self.shell.sort.take(),
            (false, Some(_)) => self.shell.sort = self.shell.sort.or(self.used_aside.take()),
            _ => {}
        }
        shellview::sort(&mut self.shell);
        self.narrow_listing(same);
        self.marquee = None;
        self.shell.marquee = None;
        match kept {
            Some(kept) => self.restore_view(kept),
            None => {
                // Folder mode starts with nothing selected, so Accept picks the
                // folder just opened rather than its first subfolder.
                let named = self.named_file();
                self.shell.selection.set_only(
                    if self.shell.entries.is_empty() || self.fields.mode == DlgMode::Folder {
                        None
                    } else {
                        Some(named.unwrap_or(0))
                    },
                );
                self.shell.edit = None;
                self.shell.left = 0;
                self.shell.top = 0;
                if let Some(i) = named {
                    self.scroll_to(i);
                }
                // Open names the file it lights, unless a name was typed to carry along.
                let lit = (self.shell.selection.focus).and_then(|i| self.shell.entries.get(i));
                let lit_file = lit.is_some_and(|e| !e.is_dir);
                if self.fields.mode == DlgMode::Open && self.typed.is_empty() {
                    match lit_file {
                        true => self.sync_name_field(),
                        false => self.filename.set_selected(""),
                    }
                }
            }
        }
        self.chrome_listed(same);
        // A press aimed at a row must not land on the files under it, nor on another row.
        self.context = menu.filter(|c| !c.on_selection() || self.shell.selection.len() == chosen);
        self.refresh_menu();
        if let Some((name, rename)) = self.expected.take()
            && !self.take_expected(&name, rename)
        {
            self.expected = Some((name, rename));
        }
        if self.focus == Focus::Shell {
            self.hold_list_keys();
        }
        self.sync_toolbar();
    }

    /// Selects the entry `name` once a listing has it, now if this one does, and with `rename`
    /// opens its rename box: a folder the host just made, or the new name of one it renamed.
    pub fn expect(&mut self, name: &str, rename: bool) {
        self.expected = None;
        if !self.take_expected(name, rename) {
            self.expected = Some((name.to_string(), rename));
        }
    }

    fn take_expected(&mut self, name: &str, rename: bool) -> bool {
        if !self.select_named(name) {
            return false;
        }
        self.context = None;
        self.focus = Focus::Shell;
        if let Some(i) = self.shell.selection.focus {
            self.scroll_to(i);
        }
        if rename {
            self.begin_rename();
        }
        true
    }

    fn scroll_to(&mut self, i: usize) {
        let cm = self.drawn.controls.get();
        let lay = self.shell_layout(Rect::new(0, 0, self.size.0, self.size.1), &cm);
        shellview::show_name(&mut self.shell, i, &lay);
    }

    /// The listed file File name names, outside Folder mode.
    fn named_file(&self) -> Option<usize> {
        if self.fields.mode == DlgMode::Folder {
            return None;
        }
        let name = self.filename.text();
        (self.shell.entries.iter()).position(|e| !e.is_dir && e.name == name)
    }

    /// Opens the rename box on `name` again holding `to` less the extension the list hides, all of
    /// it selected: the host did not rename the entry to it.
    pub fn resume_rename(&mut self, name: &str, to: &str) -> bool {
        if !self.select_named(name) {
            return false;
        }
        let Some(i) = self.shell.selection.focus else {
            return false;
        };
        self.focus = Focus::Shell;
        self.context = None;
        let hidden = self.shell.entries[i].hidden_ext.as_str();
        let mut ed = TextEdit::rename(to.strip_suffix(hidden).unwrap_or(to), true);
        ed.select_all();
        self.scroll_to(i);
        self.shell.edit = Some((i, ed));
        self.renames += 1;
        true
    }

    /// What a relist keeps of the view, by entry name: the selection, focus and anchor, a rename
    /// in progress, the scroll, and each picture's thumbnail and size until new ones arrive.
    fn kept_view(&self) -> KeptView {
        let sv = &self.shell;
        let name = |i: Option<usize>| Some(sv.entries.get(i?)?.name.clone());
        KeptView {
            selected: (sv.selection.set.iter()).filter_map(|&i| name(Some(i))).collect(),
            focus: name(sv.selection.focus),
            anchor: name(sv.selection.anchor),
            placed: sv.selection.placed,
            edit: (sv.edit.as_ref()).and_then(|(i, ed)| Some((name(Some(*i))?, ed.clone()))),
            scroll: (sv.left, self.drawn.view.shown_top(sv)),
            thumbs: (sv.entries.iter())
                .filter(|e| e.thumb.is_some() || e.detail != shellview::tile_detail(e))
                .map(|e| {
                    let kept = KeptThumb {
                        mtime: e.mtime,
                        thumb: e.thumb.clone(),
                        detail: e.detail.clone(),
                    };
                    (e.name.clone(), kept)
                })
                .collect(),
        }
    }

    fn restore_view(&mut self, kept: KeptView) {
        let sv = &mut self.shell;
        // Backwards, so that the first of two entries of one name is found.
        let index: HashMap<&str, usize> =
            (sv.entries.iter().enumerate().rev()).map(|(i, e)| (&*e.name, i)).collect();
        let at = |name: &str| index.get(name).copied();
        let focus = kept.focus.as_deref().and_then(at);
        let mut selection = crate::selection::Selection {
            focus,
            anchor: kept.anchor.as_deref().and_then(at),
            placed: kept.placed && focus.is_some(),
            ..Default::default()
        };
        let mut gone = Vec::new();
        for name in &kept.selected {
            match at(name) {
                Some(i) => _ = selection.set.insert(i),
                None => gone.push(name),
            }
        }
        sv.edit = kept.edit.and_then(|(n, ed)| Some((at(&n)?, ed)));
        let shown = self.names();
        let lost = gone.iter().any(|n| shown.contains(*n));
        let sv = &mut self.shell;
        sv.selection = selection;
        for e in &mut sv.entries {
            if e.thumb.is_none()
                && let Some(k) = kept.thumbs.get(&e.name).filter(|k| k.mtime == e.mtime)
            {
                e.thumb = k.thumb.clone();
                e.detail = k.detail.clone();
            }
        }
        (sv.left, sv.top) = kept.scroll;
        let cm = self.drawn.controls.get();
        let lay = self.shell_layout(Rect::new(0, 0, self.size.0, self.size.1), &cm);
        shellview::scroll(&mut self.shell, 0, &lay);
        shellview::hscroll(&mut self.shell, 0, &lay);
        // File name shows the selection: an entry that left takes its name out, while typed
        // text (a name Files of type just followed) stays.
        if lost {
            self.sync_name_field();
        }
    }

    /// Host extra rows of `h` px under the Files of type row, laid out from
    /// `(FIELD_X, EXTRA_Y)`; the client grows by `h`. A combo's open list drops
    /// past the client on the host's popup ([`Popped`]), as Files of type's does.
    pub fn set_extra(&mut self, form: form::Form, h: i32) {
        let at_open = self.size == self.open_client();
        self.extra_widths = form.items.iter().map(|it| it.rect.width).collect();
        self.extra = Some((form, h));
        if at_open {
            self.size = self.open_client();
        }
        self.grow_to_min();
        self.refit();
    }

    /// The extra rows apply only to Files of type rows `rows`, and grey while another is picked.
    pub fn set_extra_types(&mut self, rows: Vec<usize>) {
        self.extra_types = Some(rows);
        self.grey_extra();
    }

    fn grey_extra(&mut self) {
        let Some(rows) = &self.extra_types else {
            return;
        };
        let on = rows.contains(&self.filter());
        if let Some((form, _)) = &mut self.extra {
            let ids: Vec<_> = form.items.iter().map(|i| i.id).collect();
            for id in ids {
                form.set_enabled(id, on);
            }
        }
    }

    pub fn extra(&self) -> Option<&form::Form> {
        self.extra.as_ref().map(|(f, _)| f)
    }

    pub fn extra_mut(&mut self) -> Option<&mut form::Form> {
        self.extra.as_mut().map(|(f, _)| f)
    }

    fn extra_h(&self) -> i32 {
        self.extra.as_ref().map_or(0, |(_, h)| *h)
    }

    /// A host's window minimum: `CLIENT` with the extra rows, the shell chrome's least size
    /// under a look that takes it ([`FileDlg::follow_look`]).
    pub fn min_client(&self) -> (i32, i32) {
        if self.glass() {
            return self.chrome_min();
        }
        let u = self.text;
        (u.len(CLIENT.0), u.len(CLIENT.1 + self.extra_h()))
    }

    /// The client size the dialog opens at: [`FileDlg::min_client`], or [`SHELL_CLIENT`] with
    /// the extra rows under the shell chrome.
    pub fn open_client(&self) -> (i32, i32) {
        if !self.glass() {
            return self.min_client();
        }
        let (u, min) = (self.text, self.min_client());
        let open = (u.len(SHELL_CLIENT.0), u.len(SHELL_CLIENT.1 + self.extra_h()));
        (open.0.max(min.0), open.1.max(min.1))
    }

    /// Lay the dialog out for text grown by `u` from here on: the host draws it with a theme of
    /// the same [`Theme::text`]. A client at its opening size takes the new one; a larger one
    /// keeps its size, no smaller than the new minimum.
    pub fn set_text(&mut self, u: TextUnits) {
        let at_open = self.size == self.open_client();
        self.text = u;
        if at_open {
            self.size = self.open_client();
        }
        self.grow_to_min();
        self.refit();
    }

    /// The text size the dialog is laid out for ([`FileDlg::set_text`]).
    pub fn text(&self) -> TextUnits {
        self.text
    }

    fn grow_to_min(&mut self) {
        let min = self.min_client();
        self.size = (self.size.0.max(min.0), self.size.1.max(min.1));
    }

    pub fn client(&self) -> (i32, i32) {
        self.size
    }

    /// The host window's client size, under `min_client` on an output too small for the dialog.
    /// A shorter one is laid out by `grow`. In a narrower one the empty room beside the toolbar
    /// and the buttons goes first, then the view and the fields narrow, and last the places bar
    /// goes.
    pub fn set_size(&mut self, size: (i32, i32)) {
        self.size = (size.0.max(1), size.1.max(1));
        self.refit();
    }

    /// Fits what the layout does not work out as it draws to the client: the extra rows' widths,
    /// and the keyboard leaves a places bar that is not shown.
    pub(super) fn refit(&mut self) {
        self.fit_extra();
        if self.focus == Focus::Places && !self.places_shown() {
            self.focus = Focus::FileName;
        }
    }

    fn places_shown(&self) -> bool {
        let r = Rect::new(0, 0, self.size.0, self.size.1);
        !self.places_rect(r, &self.drawn.controls.get()).is_empty()
    }

    /// How far `r` is taller than `min_client`: the shell view and the places bar grow by
    /// it, and every row under them moves down by it. A shorter `r` shrinks them by up to
    /// `shrink`, so the rows under them stay inside it.
    fn grow(&self, r: Rect, cm: &ControlMetrics) -> i32 {
        (r.height - self.min_client().1).max(-self.shrink(cm))
    }

    /// How far the dialog lays out shorter than `min_client`: until nothing of the shell view is
    /// left. The places bar shrinks with it and scrolls the tiles that no longer fit.
    fn shrink(&self, cm: &ControlMetrics) -> i32 {
        cm.text.len(SHELL_Y + SHELL_H) - cm.text.len(SHELL_Y)
    }

    fn extra_list_open(&self) -> bool {
        self.extra.as_ref().is_some_and(|(f, _)| {
            f.items
                .iter()
                .any(|it| matches!(&it.control, form::Control::Combo(c) if c.open.is_some()))
        })
    }

    fn multi(&self) -> bool {
        self.multiple && self.fields.mode == DlgMode::Open
    }

    /// Puts the selection in the File name field: several files quoted
    /// (from the focused entry, wrapping), one file by name, a lone folder
    /// by name outside Save, anything else the typed text.
    fn sync_name_field(&mut self) {
        let set = &self.shell.selection.set;
        let from = self.shell.selection.focus.unwrap_or(0);
        let sel: Vec<&shellview::Entry> = set
            .range(from..)
            .chain(set.range(..from))
            .filter_map(|&i| self.shell.entries.get(i))
            .collect();
        let files: Vec<&str> = sel.iter().filter(|e| !e.is_dir).map(|e| e.name.as_str()).collect();
        let one = match (&files[..], &sel[..]) {
            ([one], _) => Some(one.to_string()),
            (_, [one]) if self.fields.mode != DlgMode::Save => Some(one.name.clone()),
            _ => None,
        };
        if one.is_some() {
            self.picked.clone_from(&one);
        }
        self.quoted = None;
        let text = if self.multi() && files.len() >= 2 {
            let names = files.iter().map(|n| n.to_string()).collect();
            self.quote_names(names)
        } else {
            one.unwrap_or_else(|| self.typed.clone())
        };
        self.filename.set_selected(text);
    }

    /// `names` each in quotes, as File name shows several: [`FileDlg::names`] gives them back
    /// while it reads so, for a name may hold a quote.
    fn quote_names(&mut self, names: Vec<String>) -> String {
        let quoted: Vec<String> = names.iter().map(|n| format!("\"{n}\"")).collect();
        let text = quoted.join(" ");
        self.quoted = Some((text.clone(), names));
        text
    }

    /// The names of [`FileDlg::quote_names`] while File name still shows them.
    fn quoted_names(&self) -> Option<&[String]> {
        let (text, names) = self.quoted.as_ref()?;
        (text == self.filename.text()).then_some(names.as_slice())
    }

    /// Whether File name reads as one file name and not as typed text: the host gave it, Files of
    /// type renamed it, or it names an entry of the list. Quotes, `*` and a leading `~` or `\\`
    /// in it are the name's own. The quoted names of several files are never one.
    fn reads_as_one(&self) -> bool {
        if self.quoted_names().is_some() {
            return false;
        }
        let text = self.filename.text();
        let known = [&self.given, &self.picked].map(Option::as_deref);
        !text.trim().is_empty() && (known.contains(&Some(text)) || self.named_file().is_some())
    }

    /// The names in File name.
    fn names(&self) -> Vec<String> {
        if let Some(names) = self.quoted_names() {
            return names.to_vec();
        }
        match self.reads_as_one() {
            true => vec![self.filename.text().to_string()],
            false => split_names(self.filename.text()),
        }
    }

    /// Whether `name`, out of an [`Event::Accept`], is a file name in the folder shown rather than
    /// text the person typed, which may hold a path or an address.
    pub fn one_name(&self, name: &str) -> bool {
        self.filename.text() == name && self.reads_as_one()
    }

    /// Enters folder `id` named `name`: the field goes back to what was typed, or empties when
    /// what was typed is the folder's own name, and the host is asked for the listing.
    fn enter(&mut self, id: FolderId, name: &str) -> Event {
        if self.typed == name || self.fields.mode == DlgMode::Folder {
            self.typed.clear();
        }
        self.filename.set_selected(self.typed.clone());
        Event::NeedListing(id)
    }

    /// The host opened a folder the user typed a path to: the field
    /// empties so Accept does not take the path again.
    pub fn clear_file_name(&mut self) {
        self.typed.clear();
        self.filename.set_selected("");
    }

    fn sel_mods(&self, mods: Mods) -> Mods {
        if self.multi() { mods } else { Mods::default() }
    }

    /// Set the toolbar icons (Back, Up, New Folder, Views); `None` clears a
    /// slot, except Views, which falls back to `icons::VIEWS_16`.
    pub fn set_toolbar_icons(
        &mut self,
        back: Option<Canvas>,
        up: Option<Canvas>,
        new_folder: Option<Canvas>,
        views: Option<Canvas>,
    ) {
        for (item, new_icon) in self.toolbar.items.iter_mut().zip([
            back,
            up,
            new_folder,
            views.or_else(|| Some(icons::VIEWS_16.canvas())),
        ]) {
            match item {
                toolbar::Item::Button { icon, .. } | toolbar::Item::DropButton { icon, .. } => {
                    *icon = new_icon;
                }
                toolbar::Item::Separator => {}
            }
        }
    }

    /// Names each tile's folder, in the order `new` took the tiles, so the bar lights the tile
    /// of whichever folder is shown, however it was reached.
    pub fn set_place_folders(&mut self, folders: Vec<Option<FolderId>>) {
        self.place_folders = folders;
        self.light_place();
        self.relist_lookin();
        self.sync_pane();
    }

    /// The pinned tiles and their folders, `None` for one that is not there.
    fn pinned_places(&self) -> impl Iterator<Item = (&Place, Option<FolderId>)> {
        let folders = self.place_folders.iter().copied().chain(std::iter::repeat(None));
        (self.places.places.iter().zip(folders)).filter(|(p, _)| p.pinned)
    }

    /// Look in's rows: the shown folder's crumbs, then each pinned folder, greyed where it is
    /// not there.
    fn lookin_items(&self) -> Vec<combo::ListItem> {
        let crumbs = self.crumbs.iter().map(|c| {
            let icon = c.icon.clone().or_else(|| self.folder_icon.clone());
            combo::ListItem::shell(&c.label, icon, c.depth as i32)
        });
        let pins = self.pinned_places().map(|(p, folder)| combo::ListItem {
            greyed: folder.is_none(),
            ..combo::ListItem::shell(&p.label, self.folder_icon.clone(), 0)
        });
        crumbs.chain(pins).collect()
    }

    /// Lists Look in's rows again, its pick and open list kept on the rows still there.
    fn relist_lookin(&mut self) {
        let items = self.lookin_items();
        let last = items.len().saturating_sub(1);
        let l = &mut self.lookin;
        l.items = items;
        l.selected = l.selected.min(last);
        l.open = l.open.map(|o| o.min(last));
        l.top = l.top.min(last);
    }

    /// The folder Look in's row `i` lists: a crumb's, or a pinned folder that is there.
    fn lookin_target(&self, i: usize) -> Option<FolderId> {
        match self.crumbs.get(i) {
            Some(c) => Some(c.id),
            None => self.pinned_places().nth(i - self.crumbs.len())?.1,
        }
    }

    /// Replaces the tiles (the pinned folders changed) and names their folders as
    /// [`FileDlg::set_place_folders`] does.
    pub fn set_places(&mut self, places: Vec<Place>, folders: Vec<Option<FolderId>>) {
        let menu = self.context.as_ref().and_then(|c| match c.of {
            context::Menu::Place(i) => Some(i),
            _ => None,
        });
        let was = menu.and_then(|i| self.pinned_folder(i));
        let pb = &mut self.places;
        if pb.top >= places.len() {
            pb.top = 0;
        }
        (pb.places, pb.hot, pb.pressed, pb.cursor) = (places, None, None, None);
        self.build_pane();
        self.set_place_folders(folders);
        // The menu acts on whichever folder has its tile, and two that are not there look alike.
        if menu.is_some_and(|i| was.is_none() || self.pinned_folder(i) != was) {
            self.context = None;
        }
        self.refresh_menu();
        self.refit();
    }

    /// `None` for a built-in tile and for a pinned folder that is not there.
    fn pinned_folder(&self, i: usize) -> Option<FolderId> {
        self.places.places.get(i).filter(|p| p.pinned)?;
        self.place_folders.get(i).copied().flatten()
    }

    pub fn places(&self) -> &[Place] {
        &self.places.places
    }

    /// Names the entries of the shown folder that are pinned, so their menu offers Unpin.
    pub fn set_pinned_entries(&mut self, names: Vec<String>) {
        self.pinned_entries = names;
    }

    /// Lights the shown folder's tile; a host that names no folders keeps the tile last picked.
    fn light_place(&mut self) {
        if self.place_folders.is_empty() {
            return;
        }
        let shown = self.folder();
        self.places.selected =
            shown.and_then(|f| self.place_folders.iter().position(|p| *p == Some(f)));
    }

    /// Replace the places tiles' icons, in the order `new` took the tiles.
    pub fn set_place_icons(&mut self, icons: Vec<Option<Canvas>>) {
        for (place, icon) in self.places.places.iter_mut().zip(icons) {
            place.icon = icon;
        }
        self.build_pane();
    }

    /// The 16 px folder icon the pinned Look in rows and the crumbs without their own wear.
    pub fn set_folder_icon(&mut self, icon: Option<Canvas>) {
        self.folder_icon = icon;
        self.relist_lookin();
        self.sync_crumb_icon();
    }

    /// Names folder `id`'s crumbs `label` in Look in and the address, as when its name arrives
    /// after its listing: true when one changed.
    pub fn rename_crumb(&mut self, id: FolderId, label: &str) -> bool {
        let mut renamed = false;
        for c in (self.crumbs.iter_mut()).filter(|c| c.id == id && c.label != label) {
            c.label = label.to_string();
            renamed = true;
        }
        if renamed {
            self.relist_lookin();
        }
        self.chrome_renamed(id, label) | renamed
    }

    /// Replaces the crumbs' own icons, in the order the listing gave the crumbs.
    pub fn set_crumb_icons(&mut self, icons: Vec<Option<Canvas>>) {
        for (crumb, icon) in self.crumbs.iter_mut().zip(icons) {
            crumb.icon = icon;
        }
        self.relist_lookin();
        self.sync_crumb_icon();
    }

    /// The toolbar button with the keyboard: the one it last stood on while live, else the
    /// first live one.
    fn toolbar_stop(&self) -> Option<usize> {
        Some(self.toolbar_at)
            .filter(|&i| self.toolbar.live(i))
            .or_else(|| self.toolbar.first_live())
    }

    fn sync_toolbar(&mut self) {
        let at = self.jumping;
        let (back, forward) = (self.visited(at - 1).is_some(), self.visited(at + 1).is_some());
        let buttons = &mut self.chrome.nav.buttons;
        (buttons.can_back, buttons.can_forward) = (back, forward);
        if let toolbar::Item::Button { enabled, .. } = &mut self.toolbar.items[TOOLBAR_BACK] {
            *enabled = back;
        }
        if let toolbar::Item::Button { enabled, .. } = &mut self.toolbar.items[TOOLBAR_UP] {
            *enabled = self.parent.is_some();
        }
        let makes = self.runs(context::Cmd::NewFolder);
        if let toolbar::Item::Button { enabled, .. } = &mut self.toolbar.items[TOOLBAR_NEW_FOLDER] {
            *enabled = makes;
        }
        self.chrome.can_make_folders(makes);
    }

    fn visited(&self, steps: isize) -> Option<FolderId> {
        self.history.as_ref()?.peek(steps).copied()
    }

    /// One step from the folder shown, or from the one a jump under way goes to.
    pub fn nav(&mut self, nav: Nav) -> Event {
        self.jump(match nav {
            Nav::Back => self.jumping - 1,
            Nav::Forward => self.jumping + 1,
        })
    }

    /// Asks for the folder `steps` from the one shown. The history moves once it lands; 0 calls a
    /// jump under way off.
    fn jump(&mut self, steps: isize) -> Event {
        if steps == 0 && self.jumping == 0 {
            return Event::Redraw;
        }
        let Some(to) = self.visited(steps) else {
            return Event::None;
        };
        self.jumping = steps;
        self.sync_toolbar();
        Event::NeedListing(to)
    }

    /// The host could not list `id`: a jump to it is off, and the folder shown stays.
    pub fn listing_failed(&mut self, id: FolderId) {
        if self.visited(self.jumping) == Some(id) {
            self.jumping = 0;
            self.sync_toolbar();
        }
    }

    fn up(&mut self) -> Event {
        match self.parent {
            Some(id) => Event::NeedListing(id),
            None => Event::None,
        }
    }

    pub fn mode(&self) -> DlgMode {
        self.fields.mode
    }

    pub fn title(&self) -> &str {
        &self.fields.title
    }

    pub fn folder(&self) -> Option<FolderId> {
        self.visited(0)
    }

    /// Shows `text` in the list until the next listing.
    pub fn say(&mut self, text: String) {
        self.shell.note = Some(shellview::Note { text, ..Default::default() });
    }

    /// The line the list shows in place of its items.
    pub fn said(&self) -> Option<&str> {
        self.shell.note.as_ref().map(|note| note.text.as_str())
    }

    pub fn file_name(&self) -> &str {
        self.filename.text()
    }

    /// The access keys the dialog's labels and accept button take, for a host keying its extra
    /// rows around them.
    pub fn label_keys(&self) -> Vec<char> {
        let l = self.labels();
        [&*l.lookin, &*l.filename, &*l.filetype, &*l.accept]
            .into_iter()
            .filter_map(access_key)
            .collect()
    }

    /// The host's window took (`true`) or lost the keyboard; `true` when that closed File name's
    /// completion. [`FileDlg::hold_list_keys`] reads it too.
    pub fn set_keyboard(&mut self, has: bool) -> bool {
        self.keyboard = has;
        let shown = self.complete.list.is_open();
        if !has {
            self.complete.close();
        }
        shown && !has
    }

    /// While the file list holds the dialog's keyboard it is on an entry (the first, left
    /// unselected, when none is focused), and while the window also has the keyboard its focus
    /// rectangle shows there; otherwise the list shows none and greys its selection. A host
    /// calls it after each event, a listing on its own; whether any of it changed.
    pub fn hold_list_keys(&mut self) -> bool {
        let on_list = self.focus == Focus::Shell;
        let held = on_list && self.keyboard;
        let sv = &mut self.shell;
        let before = (sv.selection.focus, sv.focus_ring, sv.inactive);
        if on_list {
            sv.selection.enter(sv.entries.len());
        }
        sv.focus_ring = held;
        sv.inactive = !held;
        before != (sv.selection.focus, sv.focus_ring, sv.inactive)
    }

    /// The rename box while it is open, else the field with the focus: File name, or under
    /// Glass the address while it edits and the search.
    pub fn focused_edit(&self) -> Option<&TextEdit> {
        if let Some((_, ed)) = &self.shell.edit {
            return Some(ed);
        }
        let nav = &self.chrome.nav;
        match self.focus {
            Focus::FileName => Some(&self.filename),
            Focus::Address if nav.crumbs.editing() => nav.crumbs.edit.combo.edit.as_ref(),
            Focus::Search => Some(&nav.search.edit),
            _ => None,
        }
    }

    /// Whether `ek` writes in File name: text, or a delete that takes back typed text and no
    /// selection, as a suggested name is.
    pub fn writes_name(&self, ek: &EditKey) -> bool {
        let name = &self.filename;
        self.focus == Focus::FileName
            && !self.popup_open()
            && match ek {
                EditKey::Insert(_) => true,
                EditKey::Backspace { word: false } | EditKey::DeleteSurrounding { .. } => {
                    !name.has_selection() || self.complete.typed(name) != name.text()
                }
                _ => false,
            }
    }

    /// Where [`FileDlg::focused_edit`] draws in `r`; `None` for a field of the nav row. The rename
    /// box grows with its text.
    pub fn edited_rect(&self, text: &TextRenderer, px: u32, r: Rect) -> Option<Rect> {
        let cm = self.drawn.controls.get();
        match &self.shell.edit {
            Some((i, _)) => {
                shellview::rename_rect(&self.shell, &self.shell_layout(r, &cm), *i, text, px)
            }
            None => (self.focus == Focus::FileName).then(|| self.layout(text, px, r, &cm).filename),
        }
    }

    /// Whether a field draws a caret: the dialog's own ([`FileDlg::focused_edit`]) or one in the
    /// extra rows.
    pub(super) fn caret_shows(&self) -> bool {
        let extra = self.extra.as_ref().filter(|_| self.focus == Focus::Extra);
        self.focused_edit().is_some() || extra.is_some_and(|(f, _)| f.focused_edit().is_some())
    }

    pub fn entries(&self) -> &[shellview::Entry] {
        &self.shell.entries
    }

    /// The selected entries, in listing order.
    pub fn selected(&self) -> Vec<&shellview::Entry> {
        let sv = &self.shell;
        sv.selection.set.iter().filter_map(|&i| sv.entries.get(i)).collect()
    }

    /// Selects and focuses the entry named `name` alone, File name following; false when the
    /// listing has none.
    pub fn select_named(&mut self, name: &str) -> bool {
        let Some(i) = self.shell.entries.iter().position(|e| e.name == name) else {
            return false;
        };
        self.shell.selection.set_only(Some(i));
        self.sync_name_field();
        true
    }

    /// For a host filling in what arrives after the listing, such as a picture's thumbnail.
    pub fn entries_mut(&mut self) -> &mut [shellview::Entry] {
        &mut self.shell.entries
    }

    /// The view's layout at the last drawn control sizes.
    fn view_layout(&self) -> Rc<shellview::Layout> {
        let cm = self.drawn.controls.get();
        self.shell_layout(Rect::new(0, 0, self.size.0, self.size.1), &cm)
    }

    /// The entries a host fetches thumbnails for ([`shellview::near_view`]).
    pub fn near_view(&self) -> Vec<usize> {
        shellview::near_view(&self.view_layout())
    }

    /// Drops the thumbnails far from the view over the budget ([`shellview::trim_thumbs`]).
    pub fn trim_thumbs(&mut self) -> bool {
        let lay = self.view_layout();
        shellview::trim_thumbs(&mut self.shell, &lay)
    }

    /// The view picked from Views.
    pub fn view(&self) -> Mode {
        self.shell.mode
    }

    /// Whether the host lists hidden entries ([`Event::Refresh`] follows a change).
    pub fn show_hidden(&self) -> bool {
        self.show_hidden
    }

    /// View > Hidden Items moves: the host lists the folder again.
    pub(super) fn toggle_hidden(&mut self) -> Event {
        self.show_hidden = !self.show_hidden;
        self.end_found_for_relist();
        Event::Refresh
    }

    /// The view and sort to hand the next dialog. A view with no sort column reads as Name.
    pub fn remembered(&self) -> Remembered {
        let (fields, sort) = self.folder_sort();
        let (col, ascending) = sort.unwrap_or((0, true));
        let mode = self.folder_mode();
        match fields.get(col) {
            Some(&sort) => Remembered { mode, sort, ascending, hidden: self.show_hidden },
            None => Remembered { mode, hidden: self.show_hidden, ..Remembered::default() },
        }
    }

    /// Opens in `r`'s view and sort; a sort column this dialog does not show sorts by Name
    /// ascending.
    pub fn restore(&mut self, r: Remembered) {
        self.shell.set_mode(r.mode);
        self.show_hidden = r.hidden;
        self.shell.sort = Some(match self.shell.fields.iter().position(|&f| f == r.sort) {
            Some(col) => (col, r.ascending),
            None => (0, true),
        });
        shellview::sort(&mut self.shell);
    }

    pub fn set_filter(&mut self, i: usize) {
        self.filetype.selected = i.min(self.fields.filters.len().saturating_sub(1));
        self.grey_extra();
    }

    pub fn filter(&self) -> usize {
        self.filetype.selected
    }

    /// Makes the last part of `name` (after any `/`) the view's filter and
    /// the File name text (`/etc/*.conf` leaves `*.conf`). A host calls it
    /// for an `Event::Wildcard` whose folder part is a folder.
    pub fn apply_wildcard(&mut self, name: &str) {
        let pattern = name.rsplit('/').next().unwrap_or(name);
        self.wildcard = Some(pattern.to_string());
        self.typed = pattern.to_string();
        self.filename.set_selected(pattern);
    }

    /// The pattern typed into File name that filters the view, if any:
    /// a host lists the files it keeps (`pattern_keeps`) and every
    /// folder, whatever Files of type says.
    pub fn wildcard(&self) -> Option<&str> {
        self.wildcard.as_deref()
    }

    /// The picked Files of type row's pattern ([`FileDlg::set_type_patterns`], else its label's
    /// `type_pattern`), owned so a host's keep can hold it while it lists into the dialog.
    pub fn picked_pattern(&self) -> Option<String> {
        self.row_pattern(self.filetype.selected).map(str::to_string)
    }

    fn row_pattern(&self, i: usize) -> Option<&str> {
        match self.type_patterns.get(i) {
            Some(p) => Some(p.as_str()).filter(|p| !p.is_empty()),
            None => type_pattern(self.fields.filters.get(i)?),
        }
    }

    /// Each Files of type row's `;`-separated globs, for rows whose labels name none (a portal
    /// caller's filters); an empty one has no globs.
    pub fn set_type_patterns(&mut self, patterns: Vec<String>) {
        self.type_patterns = patterns;
    }

    fn crumb_icon(&self) -> Option<&Canvas> {
        self.lookin.items.get(self.lookin.selected)?.icon.as_ref()
    }

    /// The folder picked is one to save files in: its list reads Save in.
    pub fn set_saves(&mut self) {
        self.saves = true;
    }

    fn saves(&self) -> bool {
        self.saves || self.fields.mode == DlgMode::Save
    }

    /// Starts File name on a file name the host suggests, which stays one name in the folder shown
    /// ([`FileDlg::one_name`]) until the person edits it. Only what follows the last `/` is taken.
    pub fn set_file_name(&mut self, name: &str) {
        let name = name.rsplit('/').next().unwrap_or(name);
        self.given = Some(name.to_string());
        self.quoted = None;
        self.type_file_name(name);
    }

    /// Sets File name as if `name` was typed, selecting and scrolling to the listed file it names,
    /// else the first row (outside Folder mode); in a Save dialog, Files of type moves to the row
    /// its extension names.
    pub fn type_file_name(&mut self, name: &str) {
        self.filename.set_selected(name);
        self.typed = name.to_string();
        self.left_exts.clear();
        if self.fields.mode == DlgMode::Save {
            self.type_follows_name(name);
        }
        self.name_seen = self.filename.text().to_string();
        if self.fields.mode == DlgMode::Folder || self.shell.entries.is_empty() {
            return;
        }
        let i = self.named_file().unwrap_or(0);
        self.shell.selection.set_only(Some(i));
        self.scroll_to(i);
    }

    /// Save, after an event: Files of type moved, and File name follows it; or File name changed,
    /// and Files of type follows that.
    pub(super) fn match_name_and_type(&mut self, before: usize) {
        if self.fields.mode != DlgMode::Save {
            return;
        }
        let name = self.filename.text().to_string();
        if self.filetype.selected != before {
            self.name_follows_type();
            self.name_seen = self.filename.text().to_string();
        } else if name != self.name_seen {
            self.type_follows_name(&name);
            self.name_seen = name;
        }
    }

    /// File name took a paste or a drop: in a Save dialog, Files of type follows the new name as it
    /// does a typed one.
    fn name_edited(&mut self) {
        self.match_name_and_type(self.filetype.selected);
    }

    /// The first Files of type row naming `name`'s extension: one of its `*.ext` globs keeps
    /// it. `*.*` names none.
    fn row_naming(&self, name: &str) -> Option<usize> {
        (0..self.fields.filters.len()).position(|i| {
            self.row_pattern(i).is_some_and(|p| {
                p.split(';').filter(|g| pattern_ext(g).is_some()).any(|g| pattern_keeps(g, name))
            })
        })
    }

    /// Save: Files of type moves to the row that names `name`'s extension, unless the picked row
    /// keeps the name or is a host's without globs, which may keep it.
    pub(super) fn type_follows_name(&mut self, name: &str) {
        let name = name.trim();
        let no_globs =
            (self.type_patterns.get(self.filetype.selected)).is_some_and(|p| p.is_empty());
        if no_globs || self.name_quoted() {
            return;
        }
        let kept = (self.picked_pattern()).is_some_and(|p| pattern_keeps(&p, name));
        if let Some(row) = self.row_naming(name).filter(|_| !kept) {
            self.filetype.selected = row;
            self.grey_extra();
        }
    }

    /// Save: Files of type moved, so a File name with an extension another row names takes the
    /// picked row's: one it had before, else the row's first (`b.png` becomes `b.jpg` under JPEG).
    pub(super) fn name_follows_type(&mut self) {
        self.grey_extra();
        if self.name_quoted() {
            return;
        }
        let name = self.filename.text().trim().to_string();
        let Some(pattern) = self.picked_pattern() else {
            return;
        };
        let (Some(ext), Some(_)) = (pattern_ext(&pattern), self.row_naming(&name)) else {
            return;
        };
        let Some((stem, old)) = name.rsplit_once('.') else {
            return;
        };
        if pattern_keeps(&pattern, &name) {
            return;
        }
        let back = (self.left_exts.iter().rev())
            .find(|e| pattern_keeps(&pattern, &format!("{stem}.{e}")))
            .cloned();
        let old = old.to_string();
        self.left_exts.retain(|e| *e != old);
        self.left_exts.push(old);
        let renamed = format!("{stem}.{}", back.unwrap_or(ext));
        if self.reads_as_one() {
            self.given = Some(renamed.clone());
        }
        self.filename.set_selected(&renamed);
        self.typed = renamed;
    }

    /// The person typed a quote first: Save keeps the name as typed, adding no extension.
    pub fn name_quoted(&self) -> bool {
        self.filename.text().trim_start().starts_with('"') && !self.reads_as_one()
    }

    /// The path Save writes for `picked`, the file a typed name resolved to: with the picked
    /// type's extension ([`pattern_ext`]) added when the name has none and File name is not
    /// quoted. In a typed name what follows the last dot is an extension only when it reads as
    /// one ([`reads_as_ext`]) or the picked type keeps the name; a name the host gave, the list
    /// holds or a drop brought keeps what it has.
    pub fn with_type_ext(&self, picked: std::path::PathBuf) -> std::path::PathBuf {
        let pattern = self.picked_pattern();
        let ext = pattern.as_deref().and_then(pattern_ext);
        let name = (picked.file_name().and_then(|n| n.to_str())).map(str::trim_end);
        let known = self.reads_as_one() || self.dropped.as_deref() == Some(self.filename.text());
        let kept = (pattern.as_deref().zip(name)).is_some_and(|(p, n)| pattern_keeps(p, n));
        let has = picked
            .extension()
            .is_some_and(|e| known || kept || e.to_str().is_none_or(reads_as_ext));
        match ext {
            Some(ext) if !has && !self.name_quoted() => {
                if let Some(name) = name.filter(|n| n.ends_with('.')) {
                    return picked.with_file_name(format!("{name}{ext}"));
                }
                let mut s = picked.into_os_string();
                s.push(".");
                s.push(ext);
                s.into()
            }
            _ => picked,
        }
    }
}

#[cfg(test)]
mod tests;
