//! The host side of `reprisekit::controls::filedlg` every program shares: places tiles, icons,
//! folder listings and the search Enter runs below the folder shown. Folder ids are handles in the
//! program's `FolderTable`.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::{Event, PointerInput};
use reprisefs::listing::{Item, Row};
use reprisefs::netshare::{Address, Share, Snapshot};
use reprisefs::pins::{Pin, Pins};
use reprisefs::places::{ComputerDrives, DialogPlace, Drive, LinkKind, UserDirs};
use reprisefs::search::Query;
use reprisekit::controls::filedlg::DlgMode;
use reprisekit::controls::form;
use reprisekit::raster::Rect;
use reprisekit::selection::Mods;
use reprisekit::text::TextRenderer;
use reprisekit::textedit::keysym;
use std::sync::Mutex;
use std::sync::mpsc::Receiver;

use crate::asks::{self, Asks};
use crate::iconjobs::IconWaits;
use crate::listicons::{ListIcons, ReadIcons};
use crate::listjob::Job;
use crate::oneshot::{MsgBox, Outcome};
use crate::thumbs::{self, Thumbs};
use reprisefs::bincap::{self, ConfirmKind, Plan, TooBig, TooBigStep};
use reprisefs::dialogops;
use reprisefs::folders::FolderTable;
use reprisekit::art::viewsicon;
use reprisekit::controls::dlgtemplate::{self, FOLDER_TEXT_H, Template};
use reprisekit::controls::filedlg::{
    Crumb, Fields, FileDlg, Folder, FolderId, Hit, NavDrive, Remembered,
};
use reprisekit::controls::msgbox;
use reprisekit::controls::placesbar::{self, Place};
use reprisekit::controls::shellview::{self, Entry, Mode};
use reprisekit::icontheme::{self, IconCache, IconTheme, ListingIcons};
use reprisekit::look::Paint;
use reprisekit::pointer::DoubleClick;
use reprisekit::raster::Canvas;
use reprisekit::theme::{Metrics, TextUnits, Theme};

fn dialog_places(dirs: &UserDirs, pins: &[Pin], shares: &[Share]) -> Vec<DialogPlace> {
    let recent = repriseconf::current().recent_files;
    reprisefs::places::dialog_places_with(recent, dirs, pins, shares)
}

/// The built-in tiles, without icons or pinned folders.
pub fn places() -> Vec<Place> {
    tiles(&dialog_places(&UserDirs::read(), &[], &[]), |_| None)
}

/// The tiles for `places`, each wearing the icon `icon` gives its index.
fn tiles(places: &[DialogPlace], icon: impl Fn(usize) -> Option<Canvas>) -> Vec<Place> {
    places
        .iter()
        .enumerate()
        .map(|(i, p)| Place {
            enabled: p.dir.is_some(),
            label: p.label.clone(),
            icon: icon(i),
            pinned: p.pin.is_some(),
        })
        .collect()
}

/// How long a dialog opening waits for the pinned folders' first read; tests wait as long as it
/// takes.
const PINS_WAIT: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_secs(60)
} else {
    std::time::Duration::from_millis(100)
};

/// The toolbar's icon names in `FileDlg::set_toolbar_icons`' order (Back, Up, New Folder, Views).
/// `view-list` may not resolve; then Views gets the drawn icon ([`viewsicon::draw16_near`]).
const TOOLBAR_ICONS: [&str; 4] = ["go-previous", "go-up", "folder-new", "view-list"];
const TOOLBAR_VIEWS: usize = 3;
const TOOLBAR_PX: i32 = 16;
/// The icon the navigation pane's Favorites heading wears.
const FAVORITES_ICON: &str = "user-bookmarks";
/// The Look in icons [`Icons::link`] gives: Recent Items, Home, Computer, then each kind of drive
/// as Computer draws it ([`reprisefs::places::DriveKind::icon`]).
const LINK_ICONS: [&str; 11] = [
    "document-open-recent",
    "user-home",
    "computer",
    "drive-harddisk",
    "drive-removable-media",
    "media-optical",
    "folder-remote",
    "network-server",
    "phone",
    "camera-photo",
    "multimedia-player",
];

#[derive(Default)]
pub struct Icons {
    pub places: [Option<Canvas>; 6],
    /// A pinned folder's tile icon.
    pub pinned: Option<Canvas>,
    pub toolbar: [Option<Canvas>; 4],
    /// The Look in field's folder, grown with the text like the toolbar's.
    pub folder: Option<Canvas>,
    /// Look in's Recent Items, Home, Computer and drive rows ([`LINK_ICONS`]), grown like `folder`.
    links: [Option<Canvas>; 11],
    /// The navigation pane's place rows, a pinned folder's and its Favorites heading, grown like
    /// `folder`.
    pane: [Option<Canvas>; 6],
    pane_pinned: Option<Canvas>,
    favorites: Option<Canvas>,
    /// The cache's scale and theme and the text size when they were fetched.
    scale: i32,
    theme: Option<Arc<IconTheme>>,
    text: TextUnits,
    /// One wears a blank stand-in until its icon lands ([`Host::icons_landed`]).
    waiting: bool,
    /// A stand-in gave way to its icon since the dialog last took them: the program's own
    /// [`Icons::prime`] may be what fetched it.
    landed: bool,
}

/// The drawn Views icon `px` logical px across on a canvas at `scale`, as the cache's are.
fn views_icon(px: i32, scale: i32) -> Canvas {
    viewsicon::draw16_near(px * scale).at_scale(scale)
}

impl Icons {
    /// Fetches the icons not yet held, at the text size they were last fetched at.
    pub fn prime(&mut self, icons: &mut IconCache) {
        self.prime_at(icons, self.text);
    }

    /// Fetches the icons not yet held, grown by `u` as the dialog's places bar and toolbar are;
    /// all of them again when `icons` is at another scale or theme, `u` is another size, or one
    /// wore a stand-in. A cold SVG wears a blank one until it lands ([`crate::iconjobs`]).
    fn prime_at(&mut self, icons: &mut IconCache, u: TextUnits) {
        let worn = self.waiting.then(|| self.worn());
        if !self.fetched_from(icons, u) || self.waiting {
            *self = Icons {
                scale: icons.scale(),
                theme: Some(icons.theme()),
                text: u,
                landed: self.landed,
                ..Icons::default()
            };
        }
        let mut waiting = false;
        let mut get = |icons: &mut IconCache, name: &str, px: i32| match icons.get_unread(name, px)
        {
            Some(icon) => icon.map(|c| icontheme::grown_icon(Arc::unwrap_or_clone(c), px, u)),
            None => {
                waiting = true;
                let s = icons.scale();
                Some(Canvas::new((px * s) as u32, (px * s) as u32).at_scale(s))
            }
        };
        let place_px = u.len(placesbar::ICON_PX);
        let place_icons = reprisefs::places::DIALOG_PLACE_ICONS;
        for (icon, name) in self.places.iter_mut().zip(place_icons) {
            if icon.is_none() {
                *icon = get(icons, name, place_px);
            }
        }
        if self.pinned.is_none() {
            self.pinned = get(icons, "folder", place_px);
        }
        let px = u.len(TOOLBAR_PX);
        for (i, (icon, name)) in self.toolbar.iter_mut().zip(TOOLBAR_ICONS).enumerate() {
            if icon.is_none() {
                *icon = get(icons, name, px)
                    .or_else(|| (i == TOOLBAR_VIEWS).then(|| views_icon(px, icons.scale())));
            }
        }
        if self.folder.is_none() {
            self.folder = get(icons, "folder", px);
        }
        for (icon, name) in self.links.iter_mut().zip(LINK_ICONS) {
            if icon.is_none() {
                *icon = get(icons, name, px);
            }
        }
        for (icon, name) in self
            .pane
            .iter_mut()
            .zip(reprisefs::places::DIALOG_PLACE_ICONS)
        {
            if icon.is_none() {
                *icon = get(icons, name, px);
            }
        }
        if self.pane_pinned.is_none() {
            self.pane_pinned = get(icons, "folder", px);
        }
        if self.favorites.is_none() {
            self.favorites = get(icons, FAVORITES_ICON, px);
        }
        self.waiting = waiting;
        self.landed |= worn.is_some_and(|w| w != self.worn());
    }

    fn worn(&self) -> (Vec<Option<Canvas>>, Option<Canvas>) {
        let mut worn: Vec<_> = (self.places.iter().chain(&self.toolbar).chain(&self.links))
            .chain(&self.pane)
            .cloned()
            .collect();
        worn.extend([self.pinned.clone(), self.pane_pinned.clone()]);
        worn.push(self.favorites.clone());
        (worn, self.folder.clone())
    }

    fn fetched_from(&self, icons: &IconCache, u: TextUnits) -> bool {
        self.scale == icons.scale()
            && self.text == u
            && self
                .theme
                .as_ref()
                .is_some_and(|t| Arc::ptr_eq(t, &icons.theme()))
    }

    /// The icon a Look in row of `kind` wears; None for a folder, which wears `folder`. A drive
    /// wears its kind's icon.
    fn link(&self, kind: LinkKind) -> Option<Canvas> {
        let i = match kind {
            LinkKind::Recent => 0,
            LinkKind::Home => 1,
            LinkKind::Computer => 2,
            LinkKind::Drive(d) => (LINK_ICONS.iter().position(|&n| n == d.icon())).unwrap_or(4),
            LinkKind::Folder => return None,
        };
        self.links[i].clone()
    }

    /// The icon of each of `places`' tiles.
    fn place_icons(&self, places: &[DialogPlace]) -> Vec<Option<Canvas>> {
        let icon = |(i, p): (usize, &DialogPlace)| match p.pin {
            Some(_) => self.pinned.clone(),
            None => self.places.get(i).cloned().flatten(),
        };
        places.iter().enumerate().map(icon).collect()
    }

    /// The navigation pane's icon for each of `places`.
    fn pane_icons(&self, places: &[DialogPlace]) -> Vec<Option<Canvas>> {
        let icon = |(i, p): (usize, &DialogPlace)| match p.pin {
            Some(_) => self.pane_pinned.clone(),
            None => self.pane.get(i).cloned().flatten(),
        };
        places.iter().enumerate().map(icon).collect()
    }

    /// The built-in tiles with their icons.
    pub fn places(&self) -> Vec<Place> {
        self.places_for(&dialog_places(&UserDirs::read(), &[], &[]))
    }

    fn places_for(&self, places: &[DialogPlace]) -> Vec<Place> {
        let icons = self.place_icons(places);
        tiles(places, |i| icons[i].clone())
    }

    /// The dialog with the built-in tiles.
    pub fn dialog(&self, fields: Fields) -> FileDlg {
        self.dialog_with(fields, &dialog_places(&UserDirs::read(), &[], &[]))
    }

    fn dialog_with(&self, fields: Fields, places: &[DialogPlace]) -> FileDlg {
        let mut dlg = FileDlg::new(fields, self.places_for(places));
        self.set_toolbar(&mut dlg);
        dlg.set_folder_icon(self.folder.clone());
        dlg.set_pane_icons(self.pane_icons(places));
        dlg.set_favorites_icon(self.favorites.clone());
        dlg.set_drives(computer_place(places), Vec::new());
        dlg
    }

    fn set_toolbar(&self, dlg: &mut FileDlg) {
        let [back, up, new_folder, views] = self.toolbar.clone();
        dlg.set_toolbar_icons(back, up, new_folder, views);
    }
}

/// The place the navigation pane hangs the drives under: Computer, the root's tile.
fn computer_place(places: &[DialogPlace]) -> Option<usize> {
    let root = Some(Path::new("/"));
    places
        .iter()
        .position(|p| p.pin.is_none() && p.dir.as_deref() == root)
}

struct Listing {
    folder: Folder,
    /// Names shown for paths they don't spell: non-UTF-8 names and Recent Items' files.
    aliases: Vec<(String, OsString)>,
    /// The paths of files with thumbnails ([`Item::thumbnailable`]); file `i`'s entry has id `i + 1`.
    pictures: Vec<PathBuf>,
    /// Each folder with a picture of its own ([`reprisefs::meta::folder_picture`]): its entry's id
    /// and the picture, which Thumbnails view draws on it.
    worn: Vec<(u64, PathBuf)>,
    icons: ListingIcons,
}

/// A folder's rows and their icons as a listing's thread read them ([`read`]).
struct Read {
    path: PathBuf,
    rows: Vec<Row>,
    /// Why `path` could not be listed; `rows` is then empty.
    unread: Option<std::io::Error>,
    icons: ReadIcons,
    /// The sizes the icon files were decoded at ([`shellview::listing_px`]).
    sizes: [i32; 4],
    /// The phone's or camera's folder holding `path`, and its mount's own name, which Look in
    /// gives it until [`Host::name_device`] has the device's.
    device: Option<(PathBuf, String)>,
}

/// Folder `path`'s rows, hidden entries (unless `hidden`) and those `keep` refuses left out, with
/// their icons read at `scale` and `sizes`. Runs on a listing's thread: any
/// of it may sit on a mount that never answers.
fn read(
    path: PathBuf,
    hidden: bool,
    keep: impl FnMut(&Item) -> bool,
    scale: i32,
    sizes: [i32; 4],
) -> Read {
    let globs = reprisefs::apps::mime_globs();
    let (mut rows, unread) = match reprisefs::listing::dialog_rows(&path, &globs, hidden, keep) {
        Ok(rows) => (rows, None),
        Err(e) => (Vec::new(), Some(e)),
    };
    for r in &mut rows {
        r.item.describe(&globs);
    }
    let icons = ReadIcons::read(rows.iter().map(|r| &r.item), sizes, scale);
    let device = reprisefs::portable::mount_holding(&path);
    Read {
        path,
        rows,
        unread,
        icons,
        sizes,
        device,
    }
}

/// What a folder's read depends on besides `keep`, which follows the dialog's filter. A relist
/// with the same key while the read is in flight waits on that read instead of starting another.
#[derive(Clone, Debug, PartialEq)]
struct ReadKey {
    id: FolderId,
    folders_only: bool,
    typed: Option<String>,
    filter: usize,
    hidden: bool,
    scale: i32,
    sizes: [i32; 4],
}

impl ReadKey {
    fn of(dlg: &FileDlg, id: FolderId, scale: i32) -> ReadKey {
        ReadKey {
            id,
            folders_only: dlg.mode() == DlgMode::Folder,
            typed: dlg.wildcard().map(str::to_string),
            filter: dlg.filter(),
            hidden: dlg.show_hidden(),
            scale,
            sizes: shellview::listing_px(dlg.view(), dlg.text()),
        }
    }
}

/// What a listing keeps: every folder, and in a file dialog the entries a `typed` pattern
/// accepts, else those `keep` does.
fn picks(
    folders_only: bool,
    typed: Option<String>,
    keep: impl Fn(&Item) -> bool,
) -> impl Fn(&Item) -> bool {
    move |i| {
        i.is_dir
            || (!folders_only
                && match &typed {
                    Some(p) => reprisekit::controls::filedlg::pattern_keeps(p, &i.name),
                    None => keep(i),
                })
    }
}

/// The listing sizes the dialog fetches theme icons at in `mode`. Outside Thumbnails all but its
/// frame-filling one: a view switch the host has not yet followed ([`Host::follow_view`]) then
/// draws the 32 px icon in the frame, never a blank cell.
fn drawn_sizes(mode: Mode) -> [bool; 4] {
    [true, true, true, mode.frames()]
}

/// Folder `id`'s `read` as the dialog lists it. Entries wear Explorer's icons at the `drawn`
/// sizes ([`drawn_sizes`]; a cold SVG a blank stand-in until it lands), with `exec_icon` a file
/// with an execute bit the program icon, and its Tiles lines; a picture's thumbnail and a
/// folder's own picture arrive later ([`take_thumbs`]). Every subfolder gets its own handle in
/// `folders`.
fn listing(
    folders: &mut FolderTable,
    id: FolderId,
    read: Read,
    icons: &mut IconCache,
    drawn: [bool; 4],
    exec_icon: bool,
    specials: &[(PathBuf, &'static str)],
) -> Listing {
    let Read {
        path,
        rows,
        icons: read_icons,
        unread: _,
        sizes,
        device: _,
    } = read;
    read_icons.put(icons);
    let names: Vec<String> = rows
        .iter()
        .zip(&read_icons.own)
        .map(|(r, own)| match &r.item {
            it if exec_icon && it.exec && !it.is_dir => "application-x-executable".to_string(),
            it => reprisefs::icons::item_icon_with(it, own.as_deref(), specials, &|n| {
                icons.has_unread(n)
            }),
        })
        .collect();
    let mut shared = (ListingIcons::default().with_sizes(sizes))
        .drawing(drawn)
        .unread();
    let mut aliases: Vec<(String, OsString)> = Vec::new();
    let mut pictures = Vec::new();
    let mut worn = Vec::new();
    let entries = rows
        .into_iter()
        .zip(names)
        .zip(read_icons.pictures)
        .map(|((r, name), picture)| {
            let it = r.item;
            if let Some(raw) = reprisefs::dialogops::alias(&path, &it.path) {
                aliases.push((it.name.clone(), raw));
            }
            let id = if it.is_dir {
                let id = folders.id(&it.path);
                worn.extend(picture.map(|p| (id, p)));
                id
            } else if it.thumbnailable() {
                pictures.push(it.path.clone());
                pictures.len() as u64
            } else {
                0
            };
            let [icon, icon32, icon48, thumb_icon] = shared.get(icons, &name);
            let mut e = Entry {
                id,
                icon,
                icon32,
                icon48,
                thumb_icon,
                name: it.name,
                is_dir: it.is_dir,
                link: it.is_link,
                broken: it.broken_link,
                hidden: it.hidden,
                size: it.size,
                kind: it.kind,
                modified: r.modified,
                mtime: it.modified,
                ..Default::default()
            };
            e.detail = shellview::tile_detail(&e);
            e
        })
        .collect();
    let parent = reprisefs::places::dialog_parent(&path).map(|p| folders.id(p));
    Listing {
        folder: Folder {
            id,
            parent,
            crumbs: Vec::new(),
            entries,
        },
        aliases,
        pictures,
        worn,
        icons: shared,
    }
}

/// What a search found, as the dialog lists results ([`FileDlg::set_found`]): each entry's In
/// Folder text is its folder's path, a path that text and the name do not spell is aliased by
/// them ([`reprisekit::controls::filedlg::found_path`]), and no file asks for a thumbnail.
fn found_listing(
    folders: &mut FolderTable,
    id: FolderId,
    read: Read,
    icons: &mut IconCache,
    drawn: [bool; 4],
    exec_icon: bool,
    specials: &[(PathBuf, &'static str)],
) -> (Vec<Entry>, Vec<(String, OsString)>, ListingIcons) {
    let paths: Vec<PathBuf> = read.rows.iter().map(|r| r.item.path.clone()).collect();
    let l = listing(folders, id, read, icons, drawn, exec_icon, specials);
    let mut aliases = Vec::new();
    let entries = (l.folder.entries.into_iter().zip(paths))
        .map(|(mut e, path)| {
            e.folder = (path.parent()).map_or_else(String::new, |d| d.display().to_string());
            if !e.is_dir {
                e.id = 0;
            }
            let shown = reprisekit::controls::filedlg::found_path(&e.folder, &e.name);
            if Path::new(&shown) != path {
                aliases.push((shown, path.into_os_string()));
            }
            e
        })
        .collect();
    (entries, aliases, l.icons)
}

/// The tool behind the dialog's search: [`reprisefs::search::try_run`] unless a test gives another.
type Runner = Arc<dyn Fn(&Query, &AtomicBool) -> Option<Vec<PathBuf>> + Send + Sync>;

/// A search Enter asked for, read on a listing thread; dropping it stops the tool.
struct Searching {
    serial: u64,
    cancel: Arc<AtomicBool>,
    job: Job<Found>,
}

impl Drop for Searching {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// What search `serial` found, read as a listing is ([`read`]).
struct Found {
    serial: u64,
    read: Read,
}

/// Starts thumbnails for the file dialog in window `win` ([`crate::Extended::drop_file_dialog`]):
/// the repriseapp host calls it before each event, so no program wires them up.
pub(crate) fn thumbs_on(app: &mut dyn crate::App, win: crate::WinId, wake: &crate::Waker) {
    if let Some(f) = app.drop_file_dialog(win) {
        f.host.thumbs_on(wake);
    }
}

/// The file dialog in window `win` has Files of type moved off its listing ([`Host::type_moved`]).
pub(crate) fn type_moved(app: &mut dyn crate::App, win: crate::WinId) -> bool {
    app.drop_file_dialog(win)
        .is_some_and(|f| f.host.type_moved(f.dlg))
}

/// The file dialog in window `win`, if any, draws at `scale` ([`Host::follow_scale`]).
pub(crate) fn follow_scale(
    app: &mut dyn crate::App,
    win: crate::WinId,
    scale: i32,
    ctx: &mut crate::Ctx,
) {
    if let Some(f) = app.drop_file_dialog(win) {
        f.host.follow_scale(f.dlg, scale, &mut ctx.icons, &ctx.wake);
    }
}

/// Hands the file dialogs in `wins` the thumbnails and icon files that arrived: the windows
/// that show one.
pub(crate) fn take_thumbs(
    app: &mut dyn crate::App,
    wins: impl IntoIterator<Item = crate::WinId>,
    icons: &mut IconCache,
) -> Vec<crate::WinId> {
    wins.into_iter()
        .filter(|&win| {
            app.drop_file_dialog(win)
                .is_some_and(|f| f.host.take_thumbs(f.dlg, icons))
        })
        .collect()
}

/// Whether the marquee in window `win`'s file dialog is past the list's edge, so the window
/// ticks ([`marquee_tick`]).
pub(crate) fn marquee_scrolls(app: &mut dyn crate::App, win: crate::WinId) -> bool {
    app.drop_file_dialog(win).is_some_and(|f| {
        let (w, h) = f.dlg.client();
        f.dlg.marquee_scrolls(Rect::new(0, 0, w, h))
    })
}

/// A tick on window `win` while its file dialog's marquee is past the list's edge: the list
/// scrolls a step. True when the dialog took the tick.
pub(crate) fn marquee_tick(app: &mut dyn crate::App, win: crate::WinId, ctx: &crate::Ctx) -> bool {
    app.drop_file_dialog(win).is_some_and(|f| {
        let (w, h) = f.dlg.client();
        let px = ctx.forms().fonts.size_px;
        f.dlg.marquee_tick(&ctx.text, px, Rect::new(0, 0, w, h))
    })
}

pub fn type_keep(dlg: &FileDlg) -> impl Fn(&Item) -> bool + Clone + Send + 'static + use<> {
    let pattern = dlg.picked_pattern();
    move |i| {
        pattern
            .as_deref()
            .is_none_or(|p| reprisekit::controls::filedlg::pattern_keeps(p, &i.name))
    }
}

#[derive(Debug)]
pub enum Step {
    Closed,
    Redraw,
    None,
    /// A press on the dialog's size grip: the window resizes from its lower-right corner.
    Resize,
    /// The dialog laid out anew at another least size: the window refits to it.
    Refit,
    Out(reprisekit::controls::filedlg::Event),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    Folder(FolderId, PathBuf),
    File(PathBuf),
}

/// What [`Host::drive`] leaves to the program once the dialog has done its own part.
#[derive(Debug, PartialEq, Eq)]
pub enum Driven {
    /// The dialog's own redraw, resize or nothing, for the program to return.
    Reply(Box<crate::Reply>),
    /// Accept on a file name in a folder that exists, or on a folder in folder mode.
    Picked(PathBuf),
    /// Cancel, Escape or the close box.
    Cancelled,
}

/// Where dialogs keep their folder, view and sort, and the app id they keep them under.
#[derive(Clone, Debug)]
pub struct Memory {
    pub file: PathBuf,
    pub app: String,
}

/// The [`Memory`] of every dialog, once [`remember_as`] ran: a test that never runs a program
/// opens every dialog in the default view and stores nothing.
static MEMORY: std::sync::OnceLock<Memory> = std::sync::OnceLock::new();

/// Dialogs opened from here on open with what `app`'s last one left, and store theirs under it.
/// The first call wins: [`crate::run`] names the program, the portal names the requesting app
/// before that.
pub fn remember_as(app: &str) {
    MEMORY.get_or_init(|| Memory {
        file: repriseconf::filedialog::path(),
        app: app.to_string(),
    });
}

/// The app id [`remember_as`] named, empty before it ran.
pub fn remembered_app() -> String {
    MEMORY.get().map(|m| m.app.clone()).unwrap_or_default()
}

/// A step of Delete done off the loop, for [`Host::deleted`].
enum Deleting {
    /// How the items go and whether that is asked first; `is_dir` for a lone folder.
    Mode {
        paths: Vec<PathBuf>,
        name: String,
        mode: bincap::DeleteMode,
        others: reprisefs::owners::Others,
        is_dir: bool,
    },
    /// Measured against their Recycle Bins, with the folders among them.
    Measured(TooBig, Vec<PathBuf>),
    /// Deleted, up to the first failure.
    Done(Result<(), (PathBuf, std::io::Error)>),
}

/// What a box over the dialog (Delete's question, or why a rename or a delete failed) holds
/// beside its [`MsgBox`].
pub(crate) struct Pending {
    icon: &'static str,
    /// Set once [`Host::prime_box`] fetched `icon`: what it waits on to fetch it again.
    primed: Option<IconWaits>,
    then: Then,
}

impl Pending {
    fn new(icon: &'static str, then: Then) -> Pending {
        Pending {
            icon,
            primed: None,
            then,
        }
    }
}

/// The boxes over the dialog, in the file dialog box's windows ([`crate::filebox`]).
struct Boxes(Asks<Pending>);

impl Default for Boxes {
    fn default() -> Boxes {
        Boxes(Asks::new(crate::filebox::FILE_BOX))
    }
}

impl std::ops::Deref for Boxes {
    type Target = Asks<Pending>;
    fn deref(&self) -> &Asks<Pending> {
        &self.0
    }
}

impl std::ops::DerefMut for Boxes {
    fn deref_mut(&mut self) -> &mut Asks<Pending> {
        &mut self.0
    }
}

/// What the box's answer does.
enum Then {
    Nothing,
    /// Yes deletes these, each to its Recycle Bin or (`erase`) for good.
    Delete {
        paths: Vec<PathBuf>,
        erase: Vec<bool>,
    },
    /// The answer about the item too big for its bin goes to the asker; the folders are the
    /// batch's.
    TooBig(TooBig, Vec<PathBuf>),
}

/// Starts a read of a folder with the last [`Host::list`]'s filter and sizes.
/// Starts a read of a folder, listing hidden entries with the `bool`.
type StartRead = Box<dyn Fn(&Path, bool) -> Job<Read>>;

/// Runs a search as the last [`Host::search`] ran, keeping what it kept: its serial and text.
type Rerun = Box<dyn Fn(&mut Host, &mut FileDlg, u64, &str)>;

/// The folder a drop on the file list leads to, and the files dropped, the first of which is in it.
struct Dropped {
    dir: PathBuf,
    files: Vec<PathBuf>,
}

#[derive(Default)]
pub struct Host {
    pub folders: FolderTable,
    pub folder: Option<FolderId>,
    pub icons: Icons,
    clicks: DoubleClick<Option<Hit>>,
    aliases: HashMap<String, OsString>,
    thumbs: Option<Thumbs>,
    /// `[thumbnail_cache]` as the last dialog opened: what `thumbs` keeps its pictures by.
    cache: Option<repriseconf::ThumbnailCache>,
    pictures: Pictures,
    list_icons: ListIcons,
    /// The scale the dialog's places tiles and toolbar wear their icons at.
    icons_scale: i32,
    /// Wakes the program's loop when a late listing lands ([`Host::take_thumbs`]).
    wake: Option<crate::Waker>,
    /// A folder still being read after [`LIST_WAIT`]; the dialog shows the one before.
    reading: Option<(ReadKey, Job<Read>)>,
    /// The folder [`Host::open_at`] opened on when its check did not answer: its first listing
    /// does not wait.
    unanswered: Option<PathBuf>,
    /// The icon theme the shown listing's icons came from.
    listed_theme: Option<Arc<IconTheme>>,
    /// The shown folder read again for a new icon theme's icons ([`Host::restyle`]).
    restyling: Option<Job<Read>>,
    /// The last [`Host::list`] and how to start it again: a link it listed unfollowed that
    /// answers since (`relist`), a gvfs metadata change in the folder (`gvfs`, a folder icon
    /// `gio set` gives), or an entry made, deleted or renamed in it (`watch`), reads the folder
    /// anew.
    again: Option<(ReadKey, PathBuf, StartRead)>,
    watch: Option<reprisefs::folderwatch::Watch>,
    /// The folder shown when `watch` saw it go, and the nearest folder at or above where it went
    /// that is still there ([`Host::follow_gone`]).
    climbing: Option<(PathBuf, Job<Option<PathBuf>>)>,
    /// The folder `watch` is on.
    watched: Option<PathBuf>,
    relist: Option<reprisefs::listing::Relist>,
    gvfs: Option<reprisefs::gvfsmeta::Changes>,
    /// A typed path whose folders did not answer within [`RESOLVE_WAIT`]; the next resolve of the
    /// same path takes its answer instead of starting another probe.
    probing: Option<(PathBuf, Job<Probed>)>,
    /// The check of a last folder (None without one) and the fallback's lookup that did not
    /// answer within [`LIST_WAIT`]; the next open on the same last folder takes the answer.
    last_probe: Option<(Option<PathBuf>, Job<PathBuf>)>,
    /// Delete's work under way off the loop; [`Host::take_thumbs`] takes each step.
    deleting: Option<Job<Deleting>>,
    /// The boxes the dialog shows over itself, the one up first ([`Host::asking`]).
    ask: Boxes,
    /// The view and sort the open dialog last stored ([`Host::remember`]).
    remembered: Remembered,
    /// Where they are stored; None is [`MEMORY`].
    memory: Option<Memory>,
    /// Reads and stores the files under home the dialog keeps to (its memory, the user folders)
    /// in order, off the loop; None is the process's own, shared by every Host so that a Host
    /// made per dialog waits on a dead home once.
    home_files: Option<&'static reprisexdg::worker::Worker>,
    /// This app's section of the memory file and the user folders, as last read.
    kept: String,
    user_dirs: UserDirs,
    /// The folder read File name's completion asked for.
    completing: crate::pathjob::PathJob,
    /// The pinned folders, read off the loop, or the owner's ([`Host::share_pins`]); the Host's own
    /// wake through `pins_wake`, filled once the loop's waker is known.
    pins: Option<Pins>,
    pins_wake: Arc<Mutex<Option<crate::Waker>>>,
    /// The pinned folders the dialog's tiles show.
    shown_pins: Arc<Vec<Pin>>,
    /// The bookmarks file a test reads instead of the user's; this crate's tests without one
    /// show no pinned folders.
    pins_at: Option<PathBuf>,
    /// Every file with an execute bit wears the program icon, whatever its type.
    pub exec_icon: bool,
    /// The view the dialog opens in until one is picked from Views and kept; None is List, or
    /// Details in a dialog with chrome.
    pub first_view: Option<Mode>,
    /// The drives Look in lists under Computer.
    drives: ComputerDrives,
    /// The shares gvfs has mounted, listed after the drives, and where it posts them as they
    /// change.
    shares: Vec<Share>,
    share_changes: Option<Receiver<Snapshot>>,
    /// The kind of each Look in row the shown folder's listing gave, for their icons.
    chain: Vec<LinkKind>,
    /// The subfolders of the folder a chevron opened on, read off the loop: a folder on a mount
    /// that stopped answering never holds the dialog up.
    chevron: Option<(FolderId, Job<Subfolders>)>,
    /// The look the next dialog opens in ([`Host::set_forms`]).
    forms: Option<Theme>,
    /// The paths dropped on the navigation pane, read for folders off the loop.
    dropped: Option<Job<Vec<PathBuf>>>,
    /// Where the paths dropped on the file list lead, read off the loop; `Err` with the first of
    /// them when they lead nowhere.
    went: Option<Job<Result<Dropped, PathBuf>>>,
    /// The names a drop on the file list fills in once this folder has listed.
    dropped_names: Option<(FolderId, Vec<String>)>,
    /// The search Enter in the dialog's search field runs ([`Host::search`]).
    searching: Option<Searching>,
    search_run: Option<Runner>,
    rerun: Option<Rerun>,
    /// The names the volume monitors gave phones and cameras, by their FUSE folder.
    device_names: HashMap<PathBuf, String>,
    /// The device folder whose name the monitors are asked for, off the listing.
    naming: Option<(PathBuf, Job<Option<String>>)>,
    /// The device folder the listings shown are in, once its name was asked for: a miss is asked
    /// again only on a later visit.
    asked: Option<PathBuf>,
}

/// How long the dialog waits for a listing before it goes on. Tests wait as long as it takes.
const LIST_WAIT: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_secs(60)
} else {
    crate::listjob::WAIT
};

/// The listed pictures and how far their thumbnails have got.
#[derive(Default)]
struct Pictures {
    /// Picture `i`'s path; its entry's id is `i + 1`.
    paths: Vec<PathBuf>,
    ids: HashMap<PathBuf, u64>,
    /// The folders wearing each picture ([`Listing::worn`]), by their entries' ids.
    worn: HashMap<PathBuf, Vec<u64>>,
    /// [`Pictures::worn`] the other way: each folder's picture, by the folder entry's id.
    wears: HashMap<u64, PathBuf>,
    /// The pictures whose answer Tiles took its size line from, which it asks for no more.
    answered: HashSet<PathBuf>,
    /// Bumped by every listing, so thumbnails for an earlier one are dropped.
    generation: u64,
    /// The scale the window draws at, the one thumbnails are asked for at.
    scale: i32,
}

impl Pictures {
    /// The picture a file entry lists.
    fn file(&self, e: &Entry) -> Option<&PathBuf> {
        self.paths.get(usize::try_from(e.id.checked_sub(1)?).ok()?)
    }
}

impl Host {
    /// The dialog on `dir`, laid out for text grown by `u` ([`crate::Ctx::forms`]'s): the host
    /// draws it with that theme and sizes its window from [`FileDlg::client`].
    pub fn open(&mut self, dir: &Path, fields: Fields, u: TextUnits) -> FileDlg {
        self.open_in(Some(dir), PathBuf::new, fields, u)
    }

    /// [`Host::open`] on the folder this app's last dialog was confirmed in, else on the folder
    /// `fallback` names. Both are looked up off the loop: past [`LIST_WAIT`] the dialog opens on
    /// home, unchecked.
    pub fn open_last(
        &mut self,
        fallback: impl FnOnce() -> PathBuf + Send + 'static,
        fields: Fields,
        u: TextUnits,
    ) -> FileDlg {
        self.open_in(None, fallback, fields, u)
    }

    /// [`Host::open`] on `start`, a document's folder, while it is still a folder, else
    /// [`Host::open_last`]. The check runs on a listing thread; past [`LIST_WAIT`] the dialog opens
    /// on `start`, and its first [`Host::list`] goes on without waiting for the read.
    pub fn open_at(
        &mut self,
        start: Option<&Path>,
        fallback: impl FnOnce() -> PathBuf + Send + 'static,
        fields: Fields,
        u: TextUnits,
    ) -> FileDlg {
        let Some(start) = start else {
            return self.open_last(fallback, fields, u);
        };
        let dir = start.to_path_buf();
        let check = Job::spawn(None, move || dir.is_dir());
        self.open_checked(start, check, LIST_WAIT, fallback, fields, u)
    }

    /// [`Host::open_at`] on `start`, `check` answering whether it is still a folder within `wait`.
    fn open_checked(
        &mut self,
        start: &Path,
        check: Job<bool>,
        wait: std::time::Duration,
        fallback: impl FnOnce() -> PathBuf + Send + 'static,
        fields: Fields,
        u: TextUnits,
    ) -> FileDlg {
        match check.wait(wait) {
            Some(true) => self.open(start, fields, u),
            Some(false) => self.open_last(fallback, fields, u),
            None => {
                let dlg = self.open(start, fields, u);
                self.unanswered = Some(start.to_path_buf());
                dlg
            }
        }
    }

    /// The look the next dialog opens in, for a host that opens one before its program has
    /// published a look (the portal). Without it the dialog opens in the published look.
    pub fn set_forms(&mut self, forms: Theme) {
        self.forms = Some(forms);
    }

    fn open_in(
        &mut self,
        dir: Option<&Path>,
        fallback: impl FnOnce() -> PathBuf + Send + 'static,
        fields: Fields,
        u: TextUnits,
    ) -> FileDlg {
        let kept = self.read_home();
        let dir = match dir {
            Some(dir) => dir.to_path_buf(),
            None => self.last_folder(repriseconf::filedialog::folder(&kept), fallback),
        };
        self.folder = Some(self.folders.id(&dir));
        self.watched = None;
        self.unanswered = None;
        (self.went, self.dropped_names) = (None, None);
        self.ask.drain();
        self.deleting = None;
        self.searching = None;
        self.reading = None;
        self.restyling = None;
        self.again = None;
        self.climbing = None;
        self.chevron = None;
        if let Some(w) = &mut self.watch {
            w.clear();
            w.take_changed();
        }
        self.follow_cache(repriseconf::current().thumbnail_cache);
        self.start_pins();
        self.start_shares();
        let tiles = self.tiles();
        let mut dlg = self.icons.dialog_with(fields, &tiles);
        dlg.set_place_folders(self.place_folders(&tiles));
        self.icons_scale = 0;
        dlg.set_text(u);
        if let Some(theme) = self.forms.take().or_else(crate::look::published_theme) {
            dlg.follow_look(&Paint {
                text: u,
                s: 1,
                ..theme.paint()
            });
        }
        self.remembered = Remembered::parse(&kept);
        let viewed = kept
            .lines()
            .any(|l| l.split_once('=').is_some_and(|(k, _)| k.trim() == "view"));
        match self.first_view {
            _ if viewed => {}
            Some(mode) => self.remembered.mode = mode,
            None if dlg.has_chrome() => self.remembered.mode = Mode::Details,
            None => {}
        }
        dlg.restore(self.remembered);
        dlg
    }

    /// `last` while it is still a folder, else `fallback`'s folder, both looked up on a listing
    /// thread for [`LIST_WAIT`]; past it, home unchecked. A lookup that does not answer is kept,
    /// and the next open on the same `last` takes its answer without waiting again. With no `last`
    /// the answer is the caller's own fallback, so each open looks up its own.
    fn last_folder(
        &mut self,
        last: Option<PathBuf>,
        fallback: impl FnOnce() -> PathBuf + Send + 'static,
    ) -> PathBuf {
        let found = match self.last_probe.take() {
            Some((p, job)) if p.is_some() && p == last => job.take().ok_or(job),
            _ => {
                let job = folder_or(last.clone(), fallback);
                job.wait(LIST_WAIT).ok_or(job)
            }
        };
        match found {
            Ok(found) => found,
            Err(job) => {
                log::warn!(
                    "file dialog: the last folder ({last:?}) or the fallback is not responding; \
                     opening home"
                );
                self.last_probe = Some((last, job));
                std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
            }
        }
    }

    /// Reads and edits the pinned folders through `pins`, its owner's, so a program writes the
    /// bookmarks file from one thread.
    pub fn share_pins(&mut self, pins: Pins) {
        self.pins = Some(pins);
    }

    /// Starts reading the pinned folders, waiting [`PINS_WAIT`] for the first read; later opens
    /// read them again, for a drive that came or went.
    fn start_pins(&mut self) {
        match &self.pins {
            Some(p) => p.refresh(),
            None => {
                if cfg!(test) && self.pins_at.is_none() {
                    return;
                }
                let file = self.pins_file();
                let slot = self.pins_wake.clone();
                let p = Pins::start_at(file, move || {
                    if let Some(w) = slot.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                        w.wake();
                    }
                });
                p.wait_first(PINS_WAIT);
                self.pins = Some(p);
            }
        }
        if let Some(p) = &mut self.pins {
            p.take_changed();
            self.shown_pins = p.current();
        }
    }

    fn pins_file(&self) -> PathBuf {
        (self.pins_at.clone()).unwrap_or_else(reprisefs::pins::bookmarks_file)
    }

    /// Follows gvfs's mounted shares from the first dialog on, waiting [`PINS_WAIT`] for them once.
    /// This crate's tests set their own.
    fn start_shares(&mut self) {
        if self.share_changes.is_some() {
            self.take_shares();
            return;
        }
        if cfg!(test) {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let slot = self.pins_wake.clone();
        reprisefs::netshare::follow(move |snap| {
            let kept = tx.send(snap).is_ok();
            if kept && let Some(w) = slot.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                w.wake();
            }
            kept
        });
        if let Ok(snap) = rx.recv_timeout(PINS_WAIT) {
            self.keep_shares(snap);
        }
        self.share_changes = Some(rx);
    }

    /// Takes the latest shares gvfs posted; true when they changed.
    fn take_shares(&mut self) -> bool {
        let snap = self
            .share_changes
            .as_ref()
            .and_then(|c| c.try_iter().last());
        snap.is_some_and(|s| self.keep_shares(s))
    }

    fn keep_shares(&mut self, snap: Snapshot) -> bool {
        let shares: Vec<Share> = (snap.shares.into_iter())
            .filter(|s| !s.is_portable())
            .collect();
        let changed = shares != self.shares;
        self.shares = shares;
        changed
    }

    /// The drives and connected shares Computer holds.
    fn computer_drives(&mut self) -> Vec<Drive> {
        let mut drives = self.drives.listed().to_vec();
        drives.extend(self.shares.iter().map(Drive::of_share));
        drives
    }

    fn tiles(&self) -> Vec<DialogPlace> {
        dialog_places(&self.user_dirs, &self.shown_pins, &self.shares)
    }

    fn place_folders(&mut self, tiles: &[DialogPlace]) -> Vec<Option<FolderId>> {
        (tiles.iter())
            .map(|p| p.dir.as_ref().map(|d| self.folders.id(d)))
            .collect()
    }

    /// Shows the pinned folders and connected shares anew once either changed; true when one did.
    fn follow_pins(&mut self, dlg: &mut FileDlg) -> bool {
        let shares = self.take_shares();
        let pins = self.pins.as_mut().is_some_and(|p| p.take_changed());
        if !shares && !pins {
            return false;
        }
        if let Some(p) = &self.pins {
            self.shown_pins = p.current();
        }
        let tiles = self.tiles();
        let folders = self.place_folders(&tiles);
        dlg.set_places(self.icons.places_for(&tiles), folders);
        dlg.set_pane_icons(self.icons.pane_icons(&tiles));
        self.wear_drives(dlg);
        self.mark_pinned(dlg);
        true
    }

    /// The drives the navigation pane lists under Computer, as Look in orders them: hard disks
    /// first.
    fn wear_drives(&mut self, dlg: &mut FileDlg) {
        let computer = computer_place(&self.tiles());
        let drives = self.computer_drives();
        let fixed = |d: &&reprisefs::places::Drive| d.kind().fixed();
        let ordered = (drives.iter().filter(fixed)).chain(drives.iter().filter(|d| !fixed(d)));
        let nav = ordered
            .map(|d| NavDrive {
                label: d.name(),
                icon: self.icons.link(LinkKind::Drive(d.kind())),
                id: self.folders.id(&d.mount),
            })
            .collect();
        dlg.set_drives(computer, nav);
    }

    /// Tells the dialog which of the shown folder's entries are pinned.
    fn mark_pinned(&self, dlg: &mut FileDlg) {
        let Some(dir) = self.folder.and_then(|id| self.folders.path(id)) else {
            return;
        };
        let names = (dlg.entries().iter())
            .filter(|e| e.is_dir)
            .filter(|e| {
                let path = self.entry_path(dir, &e.name);
                reprisefs::pins::is_pinned(&self.shown_pins, &path)
            })
            .map(|e| e.name.clone())
            .collect();
        dlg.set_pinned_entries(names);
    }

    fn entry_path(&self, dir: &Path, name: &str) -> PathBuf {
        match self.aliases.get(name) {
            Some(raw) => dir.join(raw),
            None => dir.join(name),
        }
    }

    /// Pin to Places, Unpin from Places and Move Up/Down: the pins thread edits the bookmarks
    /// file off this loop, and its watch shows the change in every window.
    fn pin(&mut self, ev: reprisekit::controls::filedlg::Event) {
        use reprisekit::controls::filedlg::Event as E;
        let tile = |i: usize| self.tiles().into_iter().nth(i).and_then(|p| p.pin);
        let edit: Box<dyn FnOnce(&mut reprisefs::pins::Bookmarks) -> bool + Send> = match ev {
            E::PinEntry { name, pin } => {
                let Some(dir) = self.folder.and_then(|id| self.folders.path(id)) else {
                    return;
                };
                let dir = self.entry_path(dir, &name);
                Box::new(move |b| if pin { b.pin(&dir) } else { b.unpin(&dir) })
            }
            E::UnpinPlace(i) => match tile(i) {
                Some(dir) => Box::new(move |b| b.unpin(&dir)),
                None => return,
            },
            E::ShiftPlace { tile: i, up } => match tile(i) {
                Some(dir) => Box::new(move |b| b.shift(&dir, up)),
                None => return,
            },
            _ => return,
        };
        if let Some(p) = &self.pins {
            p.edit(edit);
        }
    }

    /// Folders dropped on the navigation pane are pinned; anything else dropped there is not.
    /// Which are folders is read off the loop and lands through [`Host::take_thumbs`].
    pub(crate) fn pin_dropped(&mut self, paths: &[PathBuf]) {
        let paths = paths.to_vec();
        self.dropped = Some(Job::spawn(self.wake.as_ref(), move || {
            (paths.into_iter()).filter(|p| p.is_dir()).collect()
        }));
    }

    /// The folders a drop on the pane brought, checked off the loop, are pinned.
    fn land_dropped(&mut self) {
        let Some(dirs) = self.dropped.as_ref().and_then(Job::take) else {
            return;
        };
        self.dropped = None;
        if let Some(p) = &self.pins {
            p.edit(Box::new(move |b: &mut reprisefs::pins::Bookmarks| {
                dirs.iter().fold(false, |any, d| b.pin(d) | any)
            }));
        }
    }

    /// Paths dropped on the file list: the dialog goes to a dropped folder, or to a dropped file's
    /// with its name in File name, and the drop accepts nothing. What they are is read off the
    /// loop and lands through [`Host::take_thumbs`]. Files out of a compressed folder lead nowhere:
    /// what is saved in their scratch folder is deleted with it.
    pub(crate) fn go_to_dropped(&mut self, paths: &[PathBuf]) {
        let Some(first) = paths.first().cloned() else {
            return;
        };
        if paths.iter().any(|p| reprisefs::archive::is_copy(p)) {
            return;
        }
        let paths = paths.to_vec();
        self.went = Some(Job::spawn(self.wake.as_ref(), move || {
            if first.is_dir() {
                let (dir, files) = (first, Vec::new());
                return Ok(Dropped { dir, files });
            }
            let files: Vec<PathBuf> = paths.into_iter().filter(|p| p.is_file()).collect();
            match files
                .first()
                .and_then(|f| f.parent())
                .map(Path::to_path_buf)
            {
                Some(dir) => Ok(Dropped { dir, files }),
                None => Err(first),
            }
        }));
    }

    #[cfg(test)]
    pub(crate) fn goes_to_dropped(&self) -> bool {
        self.went.is_some()
    }

    /// The folder a drop on the file list leads to starts to list, and its files are named once it
    /// has ([`Host::show_read`]), so no name is left beside another folder. A drop that leads
    /// nowhere says so in a box.
    fn land_went(&mut self, dlg: &mut FileDlg) -> bool {
        let Some(found) = self.went.as_ref().and_then(Job::take) else {
            return false;
        };
        self.went = None;
        let Dropped { dir, files } = match found {
            Ok(found) => found,
            Err(path) => {
                self.tell(dlg.title(), reprisefs::dialogops::not_found_text(&path));
                return true;
            }
        };
        let names = match dlg.mode() {
            DlgMode::Folder => Vec::new(),
            _ => crate::fielddrop::file_names(&files, Some(&dir)),
        };
        let shown = dlg.folder().and_then(|id| self.folders.path(id)) == Some(&*dir);
        if shown && self.reading.is_none() {
            return dlg.set_dropped_names(&names);
        }
        self.dropped_names = Some((self.folders.id(&dir), names));
        self.read_instead(dir);
        false
    }

    fn memory(&self) -> Option<Memory> {
        self.memory.clone().or_else(|| MEMORY.get().cloned())
    }

    fn home_files(&self) -> &'static reprisexdg::worker::Worker {
        static HOME_FILES: std::sync::LazyLock<reprisexdg::worker::Worker> =
            std::sync::LazyLock::new(|| reprisexdg::worker::Worker::new("filedialog"));
        self.home_files.unwrap_or(&HOME_FILES)
    }

    /// This app's section of the memory file, and the user folders, read for [`LIST_WAIT`]; past
    /// it the last read.
    fn read_home(&mut self) -> String {
        let memory = self.memory();
        let read = self.home_files().ask(LIST_WAIT, move || {
            let kept = memory.map(|m| {
                repriseconf::filedialog::section(
                    &repriseconf::filedialog::load_from(&m.file),
                    &m.app,
                )
            });
            (kept.unwrap_or_default(), UserDirs::read())
        });
        match read {
            Some((kept, dirs)) => (self.kept, self.user_dirs) = (kept, dirs),
            None => log::warn!("file dialog: home is not responding"),
        }
        self.kept.clone()
    }

    /// Writes `lines` into this app's section of the memory file, waiting [`LIST_WAIT`] for it.
    fn store(&self, lines: &str) {
        let Some(m) = self.memory() else {
            return;
        };
        let lines = lines.to_string();
        self.home_files().run(LIST_WAIT, move || {
            if let Err(e) = repriseconf::filedialog::save_to(&m.file, &m.app, &lines) {
                log::warn!(
                    "file dialog: could not store {lines:?} in {}: {e}",
                    m.file.display()
                );
            }
        });
    }

    /// Stores the dialog's view and sort once they change, for every dialog opened after.
    fn remember(&mut self, dlg: &FileDlg) {
        let now = dlg.remembered();
        if now == self.remembered {
            return;
        }
        self.remembered = now;
        self.store(&now.text());
    }

    /// The next dialog of this app opens in `dir`, where this one was confirmed. [`Host::resolve`]
    /// keeps a picked file's folder; a host that confirms a folder pick keeps it here.
    pub fn keep_folder(&self, dir: &Path) {
        if let Some(line) = repriseconf::filedialog::folder_text(dir) {
            self.store(&line);
        }
    }

    /// Starts the worker that decodes the listed pictures for Thumbnails and Tiles, once; `wake`
    /// fires as they arrive and [`Host::take_thumbs`] shows them.
    fn thumbs_on(&mut self, wake: &crate::Waker) {
        self.wake.get_or_insert_with(|| wake.clone());
        let mut slot = self.pins_wake.lock().unwrap_or_else(|e| e.into_inner());
        slot.get_or_insert_with(|| wake.clone());
        drop(slot);
        self.relist.get_or_insert_with(|| {
            let wake = wake.clone();
            reprisefs::listing::Relist::new(move || wake.wake())
        });
        self.gvfs.get_or_insert_with(|| {
            let wake = wake.clone();
            reprisefs::gvfsmeta::Changes::new(move || wake.wake())
        });
        if self.watch.is_none() {
            let wake = wake.clone();
            match reprisefs::folderwatch::Watch::new(move || wake.wake()) {
                Ok(w) => self.watch = Some(w),
                Err(e) => log::warn!("file dialog: no folder watch: {e}"),
            }
        }
        if self.thumbs.is_some() {
            return;
        }
        let cache = *self
            .cache
            .get_or_insert_with(|| repriseconf::current().thumbnail_cache);
        self.thumbs = Some(Thumbs::new(
            std::sync::Arc::new(crate::decode::Decoders::default_set()),
            thumbs::cache_for(cache),
            cache.external_thumbnailers,
            wake.clone(),
        ));
    }

    /// Stops a worker started under another `[thumbnail_cache]` than `want`; the next event
    /// starts one under `want`.
    fn follow_cache(&mut self, want: repriseconf::ThumbnailCache) {
        if self.cache.replace(want).is_some_and(|had| had != want)
            && let Some(old) = self.thumbs.take()
        {
            // Dropping joins the worker, which first decodes what the last listing queued.
            std::thread::spawn(move || drop(old));
        }
    }

    /// In Thumbnails and Tiles, queues the pictures near the view ([`FileDlg::near_view`]),
    /// nearest first, and in Thumbnails the folders' pictures. Thumbnails asks for those without
    /// a thumbnail at the window's scale; Tiles, which draws none, for those it has no answer for.
    /// Requests for entries that left the view are forgotten.
    fn ask_thumbs(&mut self, dlg: &FileDlg) {
        let Some(worker) = &mut self.thumbs else {
            return;
        };
        let p = &self.pictures;
        let mode = dlg.view();
        worker.set_side(mode.thumb_px());
        let near = match mode {
            Mode::LargeThumbnails | Mode::Thumbnails | Mode::Tiles => dlg.near_view(),
            _ => Vec::new(),
        };
        let entries = dlg.entries();
        let wanted: Vec<&PathBuf> = (near.into_iter())
            .filter_map(|i| {
                let e = entries.get(i)?;
                let path = match e.is_dir {
                    true => p.wears.get(&e.id).filter(|_| mode.frames())?,
                    false => p.file(e)?,
                };
                let needed = match mode.frames() {
                    true => e.thumb.as_ref().is_none_or(|t| t.scale() != p.scale),
                    false => !p.answered.contains(path),
                };
                needed.then_some(path)
            })
            .collect();
        let keep: HashSet<&Path> = wanted.iter().map(|p| p.as_path()).collect();
        worker.retain(|path, scale| scale == p.scale && keep.contains(path));
        for path in wanted {
            worker.request(path.clone(), p.generation, p.scale);
        }
    }

    /// The dialog draws at `scale`, `icons`' scale: its places, toolbar and entries wear their
    /// icons at that scale, the places and toolbar from `icons`' theme at the dialog's text size
    /// ([`FileDlg::text`]), and its pictures are
    /// asked for again at it. The thumbnails and icon files it shows stay until theirs arrive
    /// and `wake` fires.
    fn follow_scale(
        &mut self,
        dlg: &mut FileDlg,
        scale: i32,
        icons: &mut IconCache,
        wake: &crate::Waker,
    ) {
        let rescaled = std::mem::replace(&mut self.icons_scale, scale) != scale;
        if rescaled || !self.icons.fetched_from(icons, dlg.text()) {
            self.icons.prime_at(icons, dlg.text());
            self.wear_chrome(dlg);
        }
        let theme = icons.theme();
        if let Some(had) = &self.listed_theme
            && !Arc::ptr_eq(had, &theme)
        {
            self.listed_theme = Some(theme);
            if let Some((key, path, start)) = &self.again {
                self.restyling = Some(start(path, key.hidden));
            }
        }
        let sizes = shellview::listing_px(dlg.view(), dlg.text());
        self.list_icons
            .follow(scale, sizes, icons, dlg.entries_mut(), wake);
        if std::mem::replace(&mut self.pictures.scale, scale) != scale {
            self.ask_thumbs(dlg);
        }
    }

    /// Lands File name's completion read and starts the next it wants, from the open folder;
    /// true when the field or its list changed.
    fn complete(&mut self, dlg: &mut FileDlg) -> bool {
        let Some(wake) = self.wake.clone() else {
            return false;
        };
        let base = self
            .folder
            .and_then(|id| self.folders.path(id))
            .map(Path::to_path_buf);
        let (pc, edit) = dlg.completion();
        let landed = self.completing.land(pc, edit, base.as_deref(), &wake);
        self.completing.start(pc, base.as_deref(), &wake);
        if landed {
            dlg.name_edited();
        }
        landed
    }

    /// Hands the thumbnails and icon files that arrived to their entries, the icon files to
    /// `cache` too: true when one did.
    fn take_thumbs(&mut self, dlg: &mut FileDlg, cache: &mut IconCache) -> bool {
        let stepped = match self.deleting.as_ref().and_then(Job::take) {
            Some(step) => {
                self.deleting = None;
                self.deleted(step);
                true
            }
            None => false,
        };
        self.land_dropped();
        let went = self.land_went(dlg);
        let pinned = self.follow_pins(dlg);
        let landed = self.icons_landed(dlg, cache) | self.box_landed(cache);
        let chevron = self.land_chevron(dlg) | self.land_device_name(dlg);
        let listed = self.take_listed(dlg, cache);
        self.land_found(dlg, cache) || listed || stepped || pinned || landed || chevron || went
    }

    /// Asks the volume monitors for the name of the device at `folder`, once a visit: a monitor
    /// that never answers holds up no listing.
    fn name_device(&mut self, folder: PathBuf) {
        if self.asked.as_ref() == Some(&folder) {
            return;
        }
        self.asked = Some(folder.clone());
        let at = folder.clone();
        let job = Job::spawn(self.wake.as_ref(), move || {
            reprisefs::portable::device_name(&at)
        });
        self.naming = Some((folder, job));
    }

    /// The device name [`Host::name_device`] asked for, kept and put on its Look in row.
    fn land_device_name(&mut self, dlg: &mut FileDlg) -> bool {
        let Some(name) = self.naming.as_ref().and_then(|(_, job)| job.take()) else {
            return false;
        };
        let Some((folder, _)) = self.naming.take() else {
            return false;
        };
        let Some(name) = name else {
            return false;
        };
        self.device_names.insert(folder.clone(), name.clone());
        dlg.rename_crumb(self.folders.id(&folder), &name)
    }

    /// Puts the places, toolbar and Look in folder icons on `dlg`.
    fn wear_chrome(&mut self, dlg: &mut FileDlg) {
        dlg.set_place_icons(self.icons.place_icons(&self.tiles()));
        dlg.set_pane_icons(self.icons.pane_icons(&self.tiles()));
        dlg.set_favorites_icon(self.icons.favorites.clone());
        self.wear_drives(dlg);
        self.icons.set_toolbar(dlg);
        dlg.set_folder_icon(self.icons.folder.clone());
        dlg.set_crumb_icons(self.chain.iter().map(|k| self.icons.link(*k)).collect());
        self.icons.landed = false;
    }

    /// Theme icons that landed in `cache` ([`crate::iconjobs`]): the places, toolbar, Look in
    /// folder and entries wearing a stand-in take theirs, and a listing whose name decodes at no
    /// size is read again for the next name. True when one changed.
    fn icons_landed(&mut self, dlg: &mut FileDlg, cache: &mut IconCache) -> bool {
        if self.icons.waiting {
            self.icons.prime_at(cache, dlg.text());
        }
        let chrome = self.icons.landed;
        if chrome {
            self.wear_chrome(dlg);
        }
        let (listed, broken) = self.list_icons.landed(cache, dlg.entries_mut());
        if broken
            && self.restyling.is_none()
            && let Some((key, path, start)) = &self.again
        {
            self.restyling = Some(start(path, key.hidden));
        }
        chrome || listed
    }

    /// [`Host::take_thumbs`]' listings, icons and thumbnails.
    fn take_listed(&mut self, dlg: &mut FileDlg, cache: &mut IconCache) -> bool {
        self.read_due();
        self.follow_gone();
        if self.complete(dlg) {
            return true;
        }
        if let Some((id, read)) = self
            .reading
            .as_ref()
            .and_then(|(k, j)| Some((k.id, j.take()?)))
        {
            self.reading = None;
            self.show_read(dlg, id, read, cache);
            return true;
        }
        if let Some(read) = self.restyling.as_ref().and_then(Job::take) {
            self.restyling = None;
            self.restyle(dlg, read, cache);
            return true;
        }
        let icons = self.list_icons.take(dlg.entries_mut(), cache);
        let Some(worker) = &mut self.thumbs else {
            return icons;
        };
        worker.set_side(dlg.view().thumb_px());
        let done = worker.drain();
        if done.is_empty() {
            return icons;
        }
        let (mut at, mut dirs) = (HashMap::new(), HashMap::new());
        for (i, e) in dlg.entries().iter().enumerate().filter(|(_, e)| e.id != 0) {
            match e.is_dir {
                true => dirs.insert(e.id, i),
                false => at.insert(e.id, i),
            };
        }
        let mut shown = icons;
        let (thumbnails, side) = (dlg.view().frames(), dlg.view().thumb_px());
        for d in done {
            let wearing = (self.pictures.worn.get(&d.path).into_iter().flatten())
                .filter_map(|id| dirs.get(id))
                .filter(|_| thumbnails);
            for &i in wearing {
                let e = &mut dlg.entries_mut()[i];
                e.thumb = Some(shellview::folder_thumb(&d.thumb, d.dims, side, d.scale).into());
                shown = true;
            }
            let Some(&i) = self.pictures.ids.get(&d.path).and_then(|id| at.get(id)) else {
                continue;
            };
            let e = &mut dlg.entries_mut()[i];
            if thumbnails {
                e.thumb = Some(shellview::fit_thumb(d.thumb, d.dims, side, d.scale).into());
            }
            if d.sized {
                e.detail = shellview::image_detail(d.dims, &e.kind);
            }
            self.pictures.answered.insert(d.path);
            shown = true;
        }
        if thumbnails {
            dlg.trim_thumbs();
        }
        shown
    }

    pub fn event(
        &mut self,
        dlg: &mut FileDlg,
        ev: &Event,
        text: &TextRenderer,
        forms: &Theme,
        size: (i32, i32),
        metrics: &Metrics,
    ) -> Step {
        // The window draws the caret alone for a blink, so nothing else changes during one.
        if *ev == Event::Blink {
            let out = dlg.blink();
            return self.outcome(dlg, out);
        }
        // A text size change reaches the dialog as a resize of its window, at the old size. A
        // window its screen already holds back gets no other, so the refit tells the dialog its
        // size again.
        if *ev == Event::Resized && dlg.text() != forms.text {
            dlg.set_text(forms.text);
            return Step::Refit;
        }
        // A look switch the program did not pass on relays the dialog out; the window then
        // refits to its new least size.
        let relaid = self.follow_look(
            dlg,
            &Paint {
                s: 1,
                ..forms.paint()
            },
        );
        let mut step = self.event_inner(dlg, ev, text, forms.fonts.size_px, size, metrics);
        if dlg.hold_list_keys() && matches!(step, Step::None) {
            step = Step::Redraw;
        }
        match step {
            Step::Closed => self.end_search(dlg),
            _ => self.follow_search(dlg),
        }
        if self.complete(dlg) && matches!(step, Step::None) {
            step = Step::Redraw;
        }
        if relaid && matches!(step, Step::None | Step::Redraw) {
            step = Step::Refit;
        }
        self.remember(dlg);
        self.ask_thumbs(dlg);
        step
    }

    fn event_inner(
        &mut self,
        dlg: &mut FileDlg,
        ev: &Event,
        text: &TextRenderer,
        px: u32,
        size: (i32, i32),
        metrics: &Metrics,
    ) -> Step {
        let (w, h) = dlg.client();
        let r = Rect::new(0, 0, w, h);
        let mods = |m: &crate::Mods| Mods {
            ctrl: m.ctrl,
            shift: m.shift,
        };
        let out = match ev {
            Event::CloseRequest => return Step::Closed,
            Event::Focus(has) => {
                return match dlg.set_keyboard(*has) {
                    true => Step::Redraw,
                    false => Step::None,
                };
            }
            Event::Resized => {
                dlg.set_size(size);
                return Step::Redraw;
            }
            Event::Key(k) => {
                let m = &k.mods;
                if let Some(ev) = dlg.shortcut(r, k.sym, m.ctrl, m.shift, m.alt) {
                    return self.outcome(dlg, ev);
                }
                // Ctrl makes no key text, so it has no edit key: read it off the keysym.
                let key = if k.mods.ctrl && k.sym == keysym::SPACE {
                    Some(form::Key::Space)
                } else {
                    crate::keys::dialog_key(k)
                };
                let Some(key) = key else {
                    return Step::None;
                };
                let ch = k.utf8.as_deref().and_then(|s| s.chars().next());
                dlg.key(r, key, ch, mods(&k.mods))
            }
            Event::Pointer(PointerInput::Press {
                x,
                y,
                button: crate::BTN_LEFT,
                mods: m,
                time,
            }) => {
                let hit = dlg.hit(text, px, r, *x, *y);
                let click = metrics.click(*x, *y, *time);
                let double = self.clicks.press(hit, click);
                match dlg.press_with(text, px, r, hit, click, m.shift) {
                    Some(ev) => ev,
                    None if double => dlg.double_click(text, px, r, hit, (*x, *y)),
                    None => dlg.click_at(r, hit, mods(m), (*x, *y)),
                }
            }
            // File name and the rename box take it for the edit menu the host opens over them; the
            // list opens its context menu.
            Event::Pointer(PointerInput::Press {
                x,
                y,
                button: crate::BTN_RIGHT,
                ..
            }) => {
                let hit = dlg.hit(text, px, r, *x, *y);
                dlg.right_click(text, px, r, hit, (*x, *y))
            }
            Event::Pointer(PointerInput::Press {
                x,
                y,
                button: crate::BTN_MIDDLE,
                ..
            }) => {
                let hit = dlg.hit(text, px, r, *x, *y);
                if !dlg.middle_press(text, px, r, hit, *x) {
                    return Step::None;
                }
                crate::keys::note_paste_primary();
                return Step::Redraw;
            }
            Event::Pointer(PointerInput::Press { button, .. }) => {
                match reprisekit::pointer::nav_button(*button) {
                    Some(nav) => dlg.nav(nav),
                    None => return Step::None,
                }
            }
            Event::Pointer(PointerInput::Release {
                x,
                y,
                button: crate::BTN_LEFT,
                ..
            }) => {
                let out = dlg.release_with(text, px, r, *x, *y);
                crate::keys::note_pick(dlg.settle_pick());
                out
            }
            Event::KeyUp(k) => {
                if keysym::is_shift(k.sym) {
                    crate::keys::note_pick(dlg.settle_pick());
                }
                return Step::None;
            }
            Event::Pointer(PointerInput::Motion { x, y }) => {
                crate::keys::note_pointer(dlg.shape(dlg.hit(text, px, r, *x, *y)));
                dlg.motion(text, px, r, *x, *y)
            }
            Event::Pointer(PointerInput::Leave) => dlg.leave(),
            Event::Pointer(PointerInput::Scroll { x, y, rows }) => {
                let hit = dlg.hit(text, px, r, *x, *y);
                dlg.wheel(r, hit, *rows)
            }
            Event::Pointer(PointerInput::ScrollAcross { x, y, cols }) => {
                let hit = dlg.hit(text, px, r, *x, *y);
                dlg.wheel_across(r, hit, *cols)
            }
            _ => return Step::None,
        };
        self.outcome(dlg, out)
    }

    /// What the dialog asked for: a place's folder, a typed pattern's, or work on the folder
    /// shown are the host's own; the rest go to the program.
    fn outcome(&mut self, dlg: &mut FileDlg, out: reprisekit::controls::filedlg::Event) -> Step {
        use reprisekit::controls::filedlg::Event as E;
        match out {
            E::Refresh => {
                // Hidden Items moved: a read under way lists the entries it no longer wants.
                if let Some((key, ..)) = &mut self.again
                    && key.hidden != dlg.show_hidden()
                {
                    key.hidden = dlg.show_hidden();
                    self.reading = None;
                }
                self.refresh();
                Step::None
            }
            E::CreateFolder(_) | E::Rename { .. } | E::Delete { .. } => {
                self.change(dlg, out);
                Step::Redraw
            }
            E::PinEntry { .. } | E::UnpinPlace(_) | E::ShiftPlace { .. } => {
                self.pin(out);
                Step::None
            }
            E::NeedChevron(id) => {
                self.list_chevron(id, dlg.show_hidden());
                Step::Redraw
            }
            E::GoTo(typed) => self.go_to(dlg, &typed),
            E::NeedPlace(i) => match self.place(i) {
                Some(id) => Step::Out(E::NeedListing(id)),
                None => Step::None,
            },
            E::Wildcard { dir, name } => match self.wildcard_folder(&dir) {
                Some(id) => {
                    dlg.apply_wildcard(&name);
                    Step::Out(E::NeedListing(id))
                }
                None => Step::Out(E::Accept(vec![name])),
            },
            E::None => Step::None,
            E::Redraw => Step::Redraw,
            E::Resize => Step::Resize,
            out => Step::Out(out),
        }
    }

    /// Lists folder `id`'s subfolders for its chevron, off the loop; the answer lands through
    /// [`Host::take_thumbs`]. Only the last chevron's read is kept.
    fn list_chevron(&mut self, id: FolderId, hidden: bool) {
        let Some(path) = self.folders.path(id).map(Path::to_path_buf) else {
            self.chevron = None;
            return;
        };
        let job = Job::spawn(self.wake.as_ref(), move || subfolders(&path, hidden));
        self.chevron = Some((id, job));
    }

    /// The chevron's read answered: the dialog takes its folders if that chevron is still open.
    fn land_chevron(&mut self, dlg: &mut FileDlg) -> bool {
        let Some(found) = self.chevron.as_ref().and_then(|(_, job)| job.take()) else {
            return false;
        };
        let Some((id, _)) = self.chevron.take() else {
            return false;
        };
        let rows = (found.into_iter())
            .map(|(name, path)| (name, self.folders.id(&path)))
            .collect();
        dlg.set_chevron(id, rows)
    }

    /// A path typed into the address: a folder opens; a file's folder opens with the file
    /// selected; one that leads nowhere says why in a box over the dialog.
    fn go_to(&mut self, dlg: &mut FileDlg, typed: &str) -> Step {
        use reprisekit::controls::filedlg::Event as E;
        match self.resolve(typed) {
            Ok(Resolved::Folder(id, _)) => Step::Out(E::NeedListing(id)),
            Ok(Resolved::File(path)) => {
                let Some(dir) = path.parent() else {
                    return Step::None;
                };
                let id = self.folders.id(dir);
                if let Some(name) = path.file_name() {
                    dlg.expect(&name.to_string_lossy(), false);
                }
                Step::Out(E::NeedListing(id))
            }
            Err(msg) => {
                log::warn!("file dialog: {msg}");
                self.tell(dlg.title(), msg);
                Step::Redraw
            }
        }
    }

    /// Reads the folder shown again, unless a read is under way.
    fn refresh(&mut self) {
        if let Some((_, path, _)) = &self.again {
            let due = BTreeSet::from([path.clone()]);
            self.read_again(&due, &BTreeSet::new());
        }
    }

    /// New Folder or a rename in the folder shown, waited on for [`RESOLVE_WAIT`]: a folder that
    /// does not answer by then is left to its watch. The folder is read again, and a new folder
    /// opens in the rename box once listed; a refused name opens the box again under a box
    /// saying why. Delete runs off the loop ([`Host::delete`]).
    fn change(&mut self, dlg: &mut FileDlg, ev: reprisekit::controls::filedlg::Event) {
        use reprisekit::controls::filedlg::Event as E;
        let Some(dir) = self
            .folder
            .and_then(|id| self.folders.path(id))
            .map(Path::to_path_buf)
        else {
            return;
        };
        if reprisefs::places::is_recent(&dir) {
            return;
        }
        let taken: Vec<String> = dlg.entries().iter().map(|e| e.name.clone()).collect();
        let path_of = |name: &str| match self.aliases.get(name) {
            Some(raw) => dir.join(raw),
            None => dir.join(name),
        };
        match ev {
            E::CreateFolder(base) => {
                let at = dir.clone();
                let job = Job::spawn(None, move || dialogops::new_folder(&at, &base, &taken));
                match waited(&dir, job) {
                    Some(Ok(name)) => dlg.expect(&name, true),
                    Some(Err(e)) => {
                        log::warn!("file dialog: no new folder in {}: {e}", dir.display())
                    }
                    None => {}
                }
            }
            E::Rename { from, to } => {
                let (path, old, typed) = (path_of(&from), from.clone(), to.clone());
                let job = Job::spawn(None, move || dialogops::rename(&path, &old, &typed, &taken));
                match waited(&dir, job) {
                    Some(Ok(name)) => dlg.expect(&name, false),
                    Some(Err(why)) => {
                        dlg.resume_rename(&from, &to);
                        self.tell("Rename", why);
                    }
                    None => {}
                }
            }
            E::Delete { names, erase } => {
                let paths: Vec<PathBuf> = names.iter().map(|n| path_of(n)).collect();
                let name = names.into_iter().next().unwrap_or_default();
                return self.delete(paths, name, erase);
            }
            _ => return,
        }
        self.refresh();
    }

    /// Delete on `paths` (for good with `shift`), the first of them listed as `name`: asked
    /// first as Explorer's Delete asks ([`dialogops::delete_mode`]). One Delete at a time.
    fn delete(&mut self, paths: Vec<PathBuf>, name: String, shift: bool) {
        if self.deleting.is_some() || !self.ask.is_empty() || paths.is_empty() {
            return;
        }
        self.spawn_delete(move || {
            let others = reprisefs::owners::others(&paths);
            let mut mode = dialogops::delete_mode(&paths, shift);
            mode.ask |= others.ask();
            let is_dir = matches!(paths.as_slice(), [one] if one.is_dir() && !one.is_symlink());
            Deleting::Mode {
                paths,
                name,
                mode,
                others,
                is_dir,
            }
        });
    }

    fn spawn_delete(&mut self, work: impl FnOnce() -> Deleting + Send + 'static) {
        self.deleting = Some(Job::spawn(self.wake.as_ref(), work));
    }

    /// Delete's next step, back from off the loop.
    fn deleted(&mut self, step: Deleting) {
        match step {
            Deleting::Mode { paths, .. } if paths.is_empty() => {}
            Deleting::Mode {
                paths,
                name,
                mode,
                others,
                is_dir,
            } => {
                if !mode.ask {
                    return self.delete_now(paths, mode.erase);
                }
                let kind = ConfirmKind::of(paths.len(), is_dir);
                let erases = mode.erases();
                let (title, text) =
                    bincap::delete_prompt(kind, &name, paths.len(), erases, mode.no_bin);
                let text = mode.lead(others.lead(kind, text));
                let template = match kind {
                    ConfirmKind::Multiple => Template::MultiDelete,
                    ConfirmKind::File | ConfirmKind::Folder => Template::MessageBox,
                };
                let buttons = [dlgtemplate::yes(), dlgtemplate::no()];
                let fields = msgbox::Fields {
                    min_text_h: (kind == ConfirmKind::Folder).then_some(FOLDER_TEXT_H),
                    default: dlgtemplate::delete_default_index(&buttons, erases),
                    ..box_fields(text, &buttons)
                };
                let icon = match erases {
                    true => ERASE_ICON,
                    false => "user-trash-full",
                };
                let then = Then::Delete {
                    paths,
                    erase: mode.erase,
                };
                let msg = MsgBox::on_template(title, template, fields);
                self.ask.ask(msg, Pending::new(icon, then));
            }
            Deleting::Measured(asker, dirs) => self.too_big_step(asker, dirs),
            Deleting::Done(done) => {
                if let Err((path, e)) = done {
                    log::warn!("file dialog: could not delete {}: {e}", path.display());
                    let text = dialogops::delete_failed_text(&path, &e);
                    self.tell("Error Deleting File or Folder", text);
                }
                self.refresh();
            }
        }
    }

    /// Deletes each of `paths` for good where `erase` marks it, else to its Recycle Bin once it
    /// is measured against its bin's cap.
    fn delete_now(&mut self, paths: Vec<PathBuf>, erase: Vec<bool>) {
        if erase.iter().all(|e| *e) {
            let plan = paths.into_iter().map(|p| (p, Plan::Erase)).collect();
            return self.spawn_delete(move || Deleting::Done(dialogops::delete(plan)));
        }
        self.spawn_delete(move || {
            let dirs = (paths.iter())
                .filter(|p| p.is_dir() && !p.is_symlink())
                .cloned()
                .collect();
            Deleting::Measured(dialogops::measure(paths, &erase), dirs)
        });
    }

    /// Asks about the next item too big for its Recycle Bin, or deletes the batch as answered.
    /// The batch waits on the question, so it comes up ahead of a box that is only waiting.
    fn too_big_step(&mut self, asker: TooBig, dirs: Vec<PathBuf>) {
        let path = match asker.step() {
            TooBigStep::Ask(path) => path.to_path_buf(),
            TooBigStep::Done(plan) => {
                return self.spawn_delete(move || Deleting::Done(dialogops::delete(plan)));
            }
            TooBigStep::Cancelled => return,
        };
        let title = match dirs.contains(&path) {
            true => "Confirm Folder Delete",
            false => "Confirm File Delete",
        };
        let buttons: Vec<String> = match asker.many() {
            true => vec![
                dlgtemplate::yes(),
                "Yes to &All".to_string(),
                dlgtemplate::no(),
                "Cancel".to_string(),
            ],
            false => vec![dlgtemplate::yes(), dlgtemplate::no()],
        };
        let text = bincap::too_big_text(&bincap::label(&path));
        let fields = msgbox::Fields {
            default: dlgtemplate::delete_default_index(&buttons, true),
            ..box_fields(text, &buttons)
        };
        let msg = MsgBox::on_template(title, Template::MessageBox, fields);
        (self.ask).ask_held(msg, Pending::new(ERASE_ICON, Then::TooBig(asker, dirs)));
    }

    /// An OK box titled `title` saying `text`, behind any box up.
    fn tell(&mut self, title: &str, text: String) {
        let msg = MsgBox::new(title, box_fields(text, &["OK"]));
        let msg = msg.sounding(crate::sound::Event::of_box_icon(ERROR_ICON));
        self.ask.ask(msg, Pending::new(ERROR_ICON, Then::Nothing));
    }

    /// The box up over the dialog, asking before Delete or saying why a rename or a delete
    /// failed. The repriseapp host shows it as a child window of the dialog's
    /// ([`crate::filebox`]).
    pub fn asking(&self) -> Option<&MsgBox> {
        self.ask.up().map(|(m, _)| m)
    }

    /// The window of the box up.
    pub(crate) fn box_child(&self, text: &TextRenderer, theme: &Theme) -> Option<crate::Child> {
        self.ask.child(text, theme)
    }

    /// Gives the box up its icon from `icons`, a blank stand-in while it decodes off the loop
    /// ([`crate::iconjobs`]) and the icon once it landed: true when the icon changed.
    pub(crate) fn prime_box(&mut self, icons: &mut IconCache) -> bool {
        let Some((msg, p)) = self.ask.iter_mut().next() else {
            return false;
        };
        if p.primed.as_ref().is_some_and(|w| !w.landed(icons)) {
            return false;
        }
        let mut waits = IconWaits::default();
        let icon = waits.first(icons, &[p.icon], 32);
        p.primed = Some(waits);
        let changed = msg.fields.icon != icon;
        msg.fields.icon = icon;
        changed
    }

    /// Whether the icon of the box up landed since [`Host::prime_box`] gave it a stand-in.
    fn box_landed(&self, icons: &mut IconCache) -> bool {
        (self.ask.up())
            .and_then(|(_, p)| p.primed.as_ref())
            .is_some_and(|w| w.landed(icons))
    }

    /// An event on box window `win`. Closing the box up carries out its answer (Yes deletes, an
    /// answer about an item too big for its bin goes on to the next), and the next box is up.
    pub(crate) fn box_event(
        &mut self,
        win: crate::WinId,
        ev: &Event,
        text: &TextRenderer,
        theme: &Theme,
    ) -> Outcome {
        match self.ask.event(win, ev, text, theme) {
            asks::Answer::None => Outcome::None,
            asks::Answer::Redraw => Outcome::Redraw,
            asks::Answer::Closed(p, button) => {
                self.answered(p.then, button);
                Outcome::Closed(button)
            }
        }
    }

    /// Button `button` pressed on the box, None for Escape or the close box.
    fn answered(&mut self, then: Then, button: Option<usize>) {
        use reprisefs::bincap::Answer;
        match then {
            Then::Nothing => {}
            Then::Delete { paths, erase } => {
                if button == Some(0) {
                    self.delete_now(paths, erase);
                }
            }
            Then::TooBig(mut asker, dirs) => {
                let answers: &[Answer] = match asker.many() {
                    true => &[Answer::Yes, Answer::YesToAll, Answer::No, Answer::Cancel],
                    false => &[Answer::Yes, Answer::No],
                };
                let a = button.and_then(|i| answers.get(i).copied());
                asker.answer(a.unwrap_or(Answer::Cancel));
                self.too_big_step(asker, dirs);
            }
        }
    }

    pub fn place(&mut self, i: usize) -> Option<FolderId> {
        let dir = self.tiles().into_iter().nth(i)?.dir?;
        Some(self.folders.id(&dir))
    }

    fn wildcard_folder(&mut self, dir: &str) -> Option<FolderId> {
        if dir.is_empty() {
            return self.folder;
        }
        match self.resolve(dir) {
            Ok(Resolved::Folder(id, _)) => Some(id),
            _ => None,
        }
    }

    /// Lists folder `id` in `dlg`, keeping the folders and the entries `keep` (or a typed
    /// pattern) accepts; `keep` follows the dialog's filter. The folder is read on a thread; one
    /// that takes longer than [`LIST_WAIT`] lands later through [`Host::take_thumbs`], the dialog
    /// showing the folder before until then.
    pub fn list<K>(&mut self, dlg: &mut FileDlg, id: FolderId, icons: &mut IconCache, keep: &K)
    where
        K: Fn(&Item) -> bool + Clone + Send + 'static,
    {
        let Some(path) = self.folders.path(id).map(Path::to_path_buf) else {
            return;
        };
        self.dropped_names.take_if(|(folder, _)| *folder != id);
        if (self.again.as_ref()).is_none_or(|(last, ..)| last.id != id) {
            self.went = None;
        }
        let key = ReadKey::of(dlg, id, icons.scale());
        let start = {
            let (keep, scale, sizes) = (keep.clone(), key.scale, key.sizes);
            let (folders_only, typed) = (key.folders_only, key.typed.clone());
            let wake = self.wake.clone();
            move |path: &Path, hidden: bool| {
                let (path, keep) = (
                    path.to_path_buf(),
                    picks(folders_only, typed.clone(), keep.clone()),
                );
                Job::spawn(wake.as_ref(), move || {
                    read(path, hidden, keep, scale, sizes)
                })
            }
        };
        let job = match self.reading.take() {
            Some((k, job)) if k == key => job,
            _ => start(&path, key.hidden),
        };
        let wait = match self.unanswered.take() {
            Some(dead) if dead == path => std::time::Duration::ZERO,
            _ => LIST_WAIT,
        };
        self.again = Some((key.clone(), path, Box::new(start)));
        match job.wait(wait) {
            Some(r) => self.show_read(dlg, id, r, icons),
            None => self.reading = Some((key, job)),
        }
    }

    /// Reads the last listed folder again once a link it listed unfollowed has answered, gvfs
    /// metadata changed for a file in it, or the watch saw an entry in it change.
    fn read_due(&mut self) {
        let mut due = self.relist.as_ref().map(|r| r.take()).unwrap_or_default();
        let changed = self.gvfs.as_ref().map(|g| g.take()).unwrap_or_default();
        if self.watch.as_mut().is_some_and(|w| w.take_changed())
            && let Some(dir) = &self.watched
        {
            due.insert(dir.clone());
        }
        self.read_again(&due, &changed);
    }

    /// Reads the last listed folder again when it is one of `due` or holds one of `changed`,
    /// unless a read is under way already.
    fn read_again(&mut self, due: &BTreeSet<PathBuf>, changed: &BTreeSet<PathBuf>) {
        if self.reading.is_none()
            && let Some((key, path, start)) = &self.again
            && (due.contains(path) || changed.iter().any(|f| f.parent() == Some(path)))
        {
            self.reading = Some((key.clone(), start(path, key.hidden)));
        }
    }

    /// Once the folder shown, or one above it, was renamed, moved or deleted: lists it where it
    /// went, else the nearest folder above its old path that is still there. Which folders are
    /// still there is asked on a listing thread, since a stat blocks on a mount that stopped
    /// answering; an answer the dialog moved on from meanwhile is dropped.
    fn follow_gone(&mut self) {
        if let Some(gone) = self.watch.as_mut().and_then(|w| w.take_gone())
            && let Some((_, shown, _)) = &self.again
        {
            let climb = Job::spawn(self.wake.as_ref(), move || {
                gone.ancestors().find(|p| p.is_dir()).map(Path::to_path_buf)
            });
            self.climbing = Some((shown.clone(), climb));
        }
        let Some(nearest) = self.climbing.as_ref().and_then(|(_, j)| j.take()) else {
            return;
        };
        let Some((from, _)) = self.climbing.take() else {
            return;
        };
        let Some(dir) = nearest else {
            return;
        };
        if (self.again.as_ref()).is_some_and(|(_, shown, _)| *shown == from) {
            self.read_instead(dir);
        }
    }

    /// Reads `dir` as the folder last listed was read, to show in its place.
    fn read_instead(&mut self, dir: PathBuf) {
        let Some((key, _, start)) = self.again.take() else {
            return;
        };
        let key = ReadKey {
            id: self.folders.id(&dir),
            ..key
        };
        self.reading = Some((key.clone(), start(&dir, key.hidden)));
        self.again = Some((key, dir, start));
    }

    fn show_read(&mut self, dlg: &mut FileDlg, id: FolderId, read: Read, icons: &mut IconCache) {
        let dropped = self.dropped_names.take_if(|(folder, _)| *folder == id);
        if let Some(e) = &read.unread {
            log::info!("file dialog: listing {}: {e}", read.path.display());
            let shown = dlg.folder();
            // A failed relist of the folder shown keeps its rows; a folder gone is
            // `follow_gone`'s to move off.
            if shown != Some(id) {
                self.tell(
                    dlg.title(),
                    reprisefs::dialogops::unreadable_text(&read.path, e),
                );
            }
            // The folder shown before stays, and a relist reads it again. With none shown yet
            // the folder lists empty, so the dialog does not read it again on every event.
            if let Some(shown) = shown {
                dlg.listing_failed(id);
                if let (Some(dir), Some((key, path, _))) =
                    (self.folders.path(shown), &mut self.again)
                {
                    (key.id, *path) = (shown, dir.to_path_buf());
                }
                return;
            }
        }
        // The first press of a pair names a row of the listing before.
        self.clicks.reset();
        let path = read.path.clone();
        let read_path = path.clone();
        let device = read.device.clone();
        let specials = self.user_dirs.special_folders();
        let mut l = listing(
            &mut self.folders,
            id,
            read,
            icons,
            drawn_sizes(dlg.view()),
            self.exec_icon,
            &specials,
        );
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let mut chain =
            reprisefs::places::dialog_chain(&path, home.as_deref(), &self.computer_drives());
        if self.asked.as_ref() != device.as_ref().map(|(folder, _)| folder) {
            self.asked = None;
        }
        if let Some((folder, own)) = device
            && let Some(link) = chain.iter_mut().find(|link| link.dir == folder)
        {
            link.label = match self.device_names.get(&folder) {
                Some(name) => name.clone(),
                None => {
                    self.name_device(folder);
                    own
                }
            };
        }
        self.chain = chain.iter().map(|link| link.kind).collect();
        l.folder.crumbs = (chain.into_iter())
            .map(|link| Crumb {
                id: if link.dir == path {
                    id
                } else {
                    self.folders.id(&link.dir)
                },
                label: link.label,
                depth: link.depth,
                icon: self.icons.link(link.kind),
            })
            .collect();
        self.folder = Some(id);
        if let Some(w) = &mut self.watch
            && self.watched.as_ref() != Some(&path)
        {
            let add = w.watch(&path);
            drop(Job::spawn(None, move || add.run()));
            self.watched = Some(path);
        }
        // The kit stashes a relist behind results shown, and asks for the folder again once
        // they end, so the results' aliases and icons stay until then.
        if !(dlg.found_shown() && dlg.folder() == Some(id)) {
            self.aliases.clear();
            self.list_icons.listed(l.icons, icons.scale());
        }
        self.aliases.extend(l.aliases);
        self.listed_theme = Some(icons.theme());
        self.restyling = None;
        let p = &mut self.pictures;
        p.generation += 1;
        p.answered.clear();
        p.scale = icons.scale();
        p.ids = (1..)
            .zip(&l.pictures)
            .map(|(id, path)| (path.clone(), id))
            .collect();
        p.paths = l.pictures;
        p.worn.clear();
        p.wears.clear();
        for (id, picture) in l.worn {
            p.worn.entry(picture.clone()).or_default().push(id);
            p.wears.insert(id, picture);
        }
        if let Some(t) = &mut self.thumbs {
            t.cancel_all(p.generation);
        }
        match reprisefs::places::is_recent(&read_path) {
            true => dlg.set_listing_by_use(l.folder),
            false => dlg.set_listing(l.folder),
        }
        // A relist carries unchanged pictures' size lines over: Tiles asks for those no more.
        let p = &mut self.pictures;
        let sized: Vec<PathBuf> = (dlg.entries().iter())
            .filter(|e| !e.is_dir && e.detail != shellview::tile_detail(e))
            .filter_map(|e| p.file(e).cloned())
            .collect();
        p.answered.extend(sized);
        let text = match reprisefs::places::is_recent(&read_path) {
            true => reprisefs::places::recent_label(),
            // A share by its address, which typed takes back.
            false => (reprisefs::netshare::address_of(&read_path))
                .filter(|a| reprisefs::netshare::folder_of(a, &self.shares).is_some())
                .unwrap_or_else(|| read_path.to_string_lossy().into_owned()),
        };
        dlg.set_place_text(&text);
        self.wear_drives(dlg);
        self.mark_pinned(dlg);
        self.ask_thumbs(dlg);
        if let Some((_, names)) = dropped {
            dlg.set_dropped_names(&names);
        }
    }

    /// The shown folder's `read` for a new icon theme: each entry still listed wears the icon
    /// the theme gives it, named again since the theme may lack the old name; the view, its
    /// selection and scroll stay.
    fn restyle(&mut self, dlg: &mut FileDlg, read: Read, icons: &mut IconCache) {
        let Some(id) = dlg.folder() else {
            return;
        };
        if self.folders.path(id) != Some(read.path.as_path()) {
            return;
        }
        let specials = self.user_dirs.special_folders();
        let l = listing(
            &mut self.folders,
            id,
            read,
            icons,
            drawn_sizes(dlg.view()),
            self.exec_icon,
            &specials,
        );
        let fresh: HashMap<&str, &Entry> = l
            .folder
            .entries
            .iter()
            .map(|e| (e.name.as_str(), e))
            .collect();
        for e in dlg.entries_mut() {
            if let Some(f) = fresh.get(e.name.as_str()) {
                e.icon = f.icon.clone();
                e.icon32 = f.icon32.clone();
                e.icon48 = f.icon48.clone();
                e.thumb_icon = f.thumb_icon.clone();
            }
        }
        self.list_icons.listed(l.icons, icons.scale());
    }

    /// Lists the dialog's folder once, unless it is still being read, and again when
    /// [`Host::type_moved`].
    pub fn ensure_listed<K>(&mut self, dlg: &mut FileDlg, icons: &mut IconCache, keep: &K)
    where
        K: Fn(&Item) -> bool + Clone + Send + 'static,
    {
        let Some(id) = self.folder else {
            return;
        };
        if (dlg.folder().is_none() && self.reading.is_none()) || self.type_moved(dlg) {
            self.list(dlg, id, icons, keep);
        }
    }

    /// Files of type moved off the type the open folder was listed for without an event saying
    /// so: a pasted, dropped or completed File name. The App host then sends the program
    /// `Event::FieldDropped` for File name, whose drive lists the folder again before it draws.
    pub fn type_moved(&self, dlg: &FileDlg) -> bool {
        (self.folder.zip(self.again.as_ref()))
            .is_some_and(|(id, (k, ..))| k.id == id && k.filter != dlg.filter())
    }

    pub fn alias(&mut self, shown: String, raw: OsString) {
        self.aliases.insert(shown, raw);
    }

    /// Runs `ev` through `dlg`: lists its folder, lists again for a filter change, a typed
    /// pattern or a typed folder name, and leaves the program a picked file (a folder in folder
    /// mode) or a cancel. Listings keep what [`type_keep`] keeps.
    pub fn drive(
        &mut self,
        dlg: &mut FileDlg,
        ev: &Event,
        text: &TextRenderer,
        forms: &Theme,
        ctx: &mut crate::Ctx,
    ) -> Driven {
        self.drive_keeping(dlg, ev, text, forms, ctx, type_keep)
    }

    /// [`Host::drive`] with listings that keep what `keep`, made from the dialog as it is at
    /// each listing, keeps.
    pub fn drive_keeping<K>(
        &mut self,
        dlg: &mut FileDlg,
        ev: &Event,
        text: &TextRenderer,
        forms: &Theme,
        ctx: &mut crate::Ctx,
        keep: impl Fn(&FileDlg) -> K,
    ) -> Driven
    where
        K: Fn(&Item) -> bool + Clone + Send + 'static,
    {
        self.ensure_listed(dlg, &mut ctx.icons, &keep(dlg));
        let step = self.event(dlg, ev, text, forms, ctx.size, &ctx.theme.metrics);
        self.follow_view(dlg, &mut ctx.icons);
        let driven = match step {
            Step::Closed => Driven::Cancelled,
            Step::Redraw => Driven::Reply(Box::new(crate::Reply::redraw())),
            Step::Resize => Driven::Reply(Box::new(crate::Reply::resize())),
            Step::Refit => Driven::Reply(Box::new(crate::Reply::refit())),
            Step::None => Driven::Reply(Box::new(crate::Reply::none())),
            Step::Out(out) => self.handle_keeping(dlg, out, &mut ctx.icons, &keep),
        };
        // A completion that landed during the event moved Files of type: the reply draws the
        // rows the next event is hit-tested against.
        if let Driven::Reply(_) = driven
            && self.type_moved(dlg)
        {
            self.ensure_listed(dlg, &mut ctx.icons, &keep(dlg));
        }
        driven
    }

    /// The part of [`Host::drive`] after the dialog gave out `out`.
    pub fn handle(
        &mut self,
        dlg: &mut FileDlg,
        out: reprisekit::controls::filedlg::Event,
        icons: &mut IconCache,
    ) -> Driven {
        self.handle_keeping(dlg, out, icons, type_keep)
    }

    fn handle_keeping<K>(
        &mut self,
        dlg: &mut FileDlg,
        out: reprisekit::controls::filedlg::Event,
        icons: &mut IconCache,
        keep: impl Fn(&FileDlg) -> K,
    ) -> Driven
    where
        K: Fn(&Item) -> bool + Clone + Send + 'static,
    {
        use reprisekit::controls::filedlg::Event as E;
        let driven = match out {
            E::NeedListing(id) => {
                self.list(dlg, id, icons, &keep(dlg));
                Driven::Reply(Box::new(crate::Reply::redraw()))
            }
            E::Search { serial, text } => {
                self.search(dlg, serial, &text, icons.scale(), keep(dlg));
                Driven::Reply(Box::new(crate::Reply::redraw()))
            }
            E::FilterChanged(_) => {
                if let Some(id) = self.folder {
                    self.list(dlg, id, icons, &keep(dlg));
                }
                Driven::Reply(Box::new(crate::Reply::redraw()))
            }
            E::Accept(names) => match names.first() {
                Some(name) => self.accept(dlg, name, icons, &keep(dlg)),
                None => Driven::Reply(Box::new(crate::Reply::none())),
            },
            E::Cancel => Driven::Cancelled,
            E::Redraw => Driven::Reply(Box::new(crate::Reply::redraw())),
            _ => Driven::Reply(Box::new(crate::Reply::none())),
        };
        match driven {
            Driven::Cancelled | Driven::Picked(_) => self.end_search(dlg),
            Driven::Reply(_) => self.follow_search(dlg),
        }
        driven
    }

    /// Enter in the search: what [`reprisefs::search`] finds below the folder shown, as Explorer's
    /// Search finds it, read on a listing thread with icons at `scale` and kept as a listing keeps
    /// entries; the answer lands through [`Host::take_thumbs`]. A search under way stops. Recent
    /// Items has no folder to search, so the dialog stops waiting at once. A host that routes the
    /// dialog's events itself calls it for [`Event::Search`](reprisekit::controls::filedlg::Event).
    pub fn search<K>(&mut self, dlg: &mut FileDlg, serial: u64, text: &str, scale: i32, keep: K)
    where
        K: Fn(&Item) -> bool + Clone + Send + 'static,
    {
        self.searching = None;
        let root = (self.folder.and_then(|id| self.folders.path(id)))
            .filter(|p| !reprisefs::places::is_recent(p))
            .map(Path::to_path_buf);
        let Some(root) = root else {
            dlg.stop_search();
            return;
        };
        let again = keep.clone();
        self.rerun = Some(Box::new(move |host, dlg, serial, text| {
            host.search(dlg, serial, text, scale, again.clone());
        }));
        let mut query = Query::folder(text, &root);
        query.filter.hidden = dlg.show_hidden();
        let folders_only = dlg.mode() == DlgMode::Folder;
        let keep = picks(folders_only, dlg.wildcard().map(str::to_string), keep);
        let sizes = shellview::listing_px(dlg.view(), dlg.text());
        let cancel = Arc::new(AtomicBool::new(false));
        let (stop, run) = (cancel.clone(), self.search_run.clone());
        let job = Job::spawn(self.wake.as_ref(), move || {
            let paths = match run {
                Some(run) => run(&query, &stop),
                None => reprisefs::search::try_run(&query, &stop),
            };
            let globs = reprisefs::apps::mime_globs();
            let live = (paths.iter().flatten())
                .take_while(|_| !stop.load(Ordering::Relaxed))
                .map(PathBuf::as_path);
            let rows = reprisefs::listing::found_rows(live, &globs, query.filter.hidden, keep);
            let icons = ReadIcons::read(rows.iter().map(|r| &r.item), sizes, scale);
            let read = Read {
                path: query.root,
                rows,
                unread: None,
                icons,
                sizes,
                device: None,
            };
            Found { serial, read }
        });
        self.searching = Some(Searching {
            serial,
            cancel,
            job,
        });
    }

    /// [`FileDlg::follow_look`], then Enter's search a look switch brought back runs again as
    /// [`Host::search`] last ran it.
    pub fn follow_look(&mut self, dlg: &mut FileDlg, p: &Paint) -> bool {
        let relaid = dlg.follow_look(p);
        if let Some((serial, text)) = dlg.take_rerun() {
            match self.rerun.take() {
                Some(run) => run(self, dlg, serial, &text),
                None => dlg.stop_search(),
            }
        }
        relaid
    }

    /// The search's answer: the dialog shows it when it still waits for that search.
    fn land_found(&mut self, dlg: &mut FileDlg, icons: &mut IconCache) -> bool {
        self.follow_search(dlg);
        let Some(found) = self.searching.as_ref().and_then(|s| s.job.take()) else {
            return false;
        };
        self.searching = None;
        let Some(id) = dlg.folder() else {
            return false;
        };
        let specials = self.user_dirs.special_folders();
        let (entries, aliases, worn) = found_listing(
            &mut self.folders,
            id,
            found.read,
            icons,
            drawn_sizes(Mode::Details),
            self.exec_icon,
            &specials,
        );
        if !dlg.set_found(found.serial, entries) {
            return false;
        }
        // As in `show_read`: the rows are others now.
        self.clicks.reset();
        self.aliases.extend(aliases);
        self.list_icons.listed(worn, icons.scale());
        self.follow_view(dlg, icons);
        true
    }

    /// The dialog's entries wear their icons at the sizes its view draws ([`drawn_sizes`]) before
    /// the next frame. A host that routes the dialog's events itself calls it after
    /// [`Host::event`].
    pub fn follow_view(&mut self, dlg: &mut FileDlg, icons: &mut IconCache) {
        (self.list_icons).draw(drawn_sizes(dlg.view()), icons, dlg.entries_mut());
    }

    /// Stops the search under way once the dialog no longer waits for it.
    fn follow_search(&mut self, dlg: &FileDlg) {
        if (self.searching.as_ref()).is_some_and(|s| Some(s.serial) != dlg.searching()) {
            self.searching = None;
        }
    }

    /// The dialog closed or picked: the search under way stops.
    fn end_search(&mut self, dlg: &mut FileDlg) {
        self.searching = None;
        dlg.stop_search();
    }

    /// Accept on `name`: a file is picked (in Save, as [`save_file`] has it), a folder opens in
    /// `dlg` with the name field emptied,
    /// and a name that leads nowhere (in Open, a file that is not there) says why in a box over
    /// the dialog, titled like it. In folder mode a folder is picked and a typed file's name
    /// closes the dialog as Cancel does.
    fn accept<K>(
        &mut self,
        dlg: &mut FileDlg,
        name: &str,
        icons: &mut IconCache,
        keep: &K,
    ) -> Driven
    where
        K: Fn(&Item) -> bool + Clone + Send + 'static,
    {
        match self.resolve_accepted(dlg, name) {
            Ok((Resolved::Folder(_, path), _)) if dlg.mode() == DlgMode::Folder => {
                Driven::Picked(path)
            }
            Ok((Resolved::Folder(id, _), _)) => {
                self.list(dlg, id, icons, keep);
                dlg.clear_file_name();
                Driven::Reply(Box::new(crate::Reply::redraw()))
            }
            Ok((Resolved::File(_), _)) if dlg.mode() == DlgMode::Folder => Driven::Cancelled,
            Ok((Resolved::File(path), Some(false))) if dlg.mode() == DlgMode::Open => {
                self.tell(dlg.title(), reprisefs::dialogops::not_found_text(&path));
                Driven::Reply(Box::new(crate::Reply::redraw()))
            }
            Ok((Resolved::File(path), _)) if dlg.mode() == DlgMode::Save => {
                match save_file(dlg, path) {
                    Ok(path) => Driven::Picked(path),
                    Err(why) => {
                        self.tell(dlg.title(), why);
                        Driven::Reply(Box::new(crate::Reply::redraw()))
                    }
                }
            }
            Ok((Resolved::File(path), _)) => Driven::Picked(path),
            Err(msg) => {
                log::warn!("file dialog: {msg}");
                self.tell(dlg.title(), msg);
                Driven::Reply(Box::new(crate::Reply::redraw()))
            }
        }
    }

    pub fn resolve(&mut self, name: &str) -> Result<Resolved, String> {
        self.resolve_probed(name).map(|(r, _)| r)
    }

    /// Where `name`, out of `dlg`'s Accept, leads, with whether a file is at the path: `None` for a
    /// folder or when the stat failed (no access, a loop), so only a definite answer refuses an
    /// open. Only a name the person typed is looked up as a path or an address
    /// ([`FileDlg::one_name`]).
    pub fn resolve_accepted(
        &mut self,
        dlg: &FileDlg,
        name: &str,
    ) -> Result<(Resolved, Option<bool>), String> {
        if !dlg.one_name(name) {
            return self.resolve_probed(name);
        }
        let base = self.folder.and_then(|id| self.folders.path(id));
        let path = reprisefs::dialogops::named_path(base, name, &self.aliases)?;
        self.probe(path)
    }

    fn resolve_probed(&mut self, name: &str) -> Result<(Resolved, Option<bool>), String> {
        let base = self.folder.and_then(|id| self.folders.path(id));
        let home = std::env::var_os("HOME").map(PathBuf::from);
        // A listed file may have a name that reads as an address: it is picked, not looked up.
        let address = Address::parse(name).filter(|_| !self.aliases.contains_key(name));
        let path = match address {
            Some(address) => reprisefs::netshare::folder_of(name, &self.shares)
                .ok_or_else(|| reprisefs::dialogops::not_connected_text(&address))?,
            None => reprisefs::dialogops::typed_path(base, name, home.as_deref(), &self.aliases)?,
        };
        self.probe(path)
    }

    fn probe(&mut self, path: PathBuf) -> Result<(Resolved, Option<bool>), String> {
        let job = match self.probing.take() {
            Some((p, job)) if p == path => job,
            _ => probe_folders(&path),
        };
        let Some(found) = job.wait(RESOLVE_WAIT) else {
            let err = reprisefs::dialogops::not_responding_text(&path);
            self.probing = Some((path, job));
            return Err(err);
        };
        match found {
            Probed { folder: true, .. } => {
                Ok((Resolved::Folder(self.folders.id(&path), path), None))
            }
            Probed {
                parent: true, file, ..
            } => {
                if let Some(dir) = path.parent() {
                    self.keep_folder(dir);
                }
                Ok((Resolved::File(path), file))
            }
            Probed { .. } => Err(reprisefs::dialogops::no_folder_text(
                path.parent().unwrap_or(&path),
            )),
        }
    }
}

/// The icon of a question whose Yes deletes for good.
const ERASE_ICON: &str = "dialog-warning";
const ERROR_ICON: &str = "dialog-error";

/// A box's fields: `text` over `buttons`, the first the default; its icon comes later
/// ([`Host::prime_box`]).
fn box_fields(text: String, buttons: &[impl AsRef<str>]) -> msgbox::Fields {
    msgbox::Fields {
        text,
        icon: None,
        buttons: buttons.iter().map(|b| b.as_ref().to_string()).collect(),
        default: 0,
        max_w: crate::dialog_max_w(),
        ..Default::default()
    }
}

/// `job`'s answer within [`RESOLVE_WAIT`], else none, logged against folder `dir`.
fn waited<T: Send + 'static>(dir: &Path, job: Job<T>) -> Option<T> {
    let done = job.wait(RESOLVE_WAIT);
    if done.is_none() {
        log::warn!("file dialog: {} is not responding", dir.display());
    }
    done
}

/// How long [`Host::resolve`] waits on a typed path's folders before it calls them dead.
const RESOLVE_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// A folder's subfolders: name and path.
type Subfolders = Vec<(String, PathBuf)>;

/// The folders in `path`, dot names left out unless `hidden`, by name as Look in sorts them, named
/// as the view names them. Links are left out, as the last crumb's chevron leaves them, so no
/// entry is stated. Runs on a listing's thread: the folder may sit on a mount that never answers.
fn subfolders(path: &Path, hidden: bool) -> Subfolders {
    let Ok(dir) = std::fs::read_dir(path) else {
        return Vec::new();
    };
    let mut out: Subfolders = dir
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .filter(|(name, _)| hidden || !name.starts_with('.'))
        .collect();
    out.sort_by_cached_key(|(name, _)| reprisekit::names::natural_key(name));
    out
}

/// What [`probe_folders`] saw at a typed path.
#[derive(Clone, Copy, Debug)]
struct Probed {
    folder: bool,
    parent: bool,
    /// Whether anything is at the path; `None` when the stat failed.
    file: Option<bool>,
}

/// Whether `path` is a folder, whether its parent is and whether anything is there, read on a
/// listing thread so a mount that stopped answering hangs the thread and not the loop.
fn probe_folders(path: &Path) -> Job<Probed> {
    let path = path.to_path_buf();
    Job::spawn(None, move || Probed {
        folder: path.is_dir(),
        parent: path.parent().is_some_and(Path::is_dir),
        file: path.try_exists().ok(),
    })
}

/// `path` while it is a folder, read on a listing thread.
fn folder_or(
    last: Option<PathBuf>,
    fallback: impl FnOnce() -> PathBuf + Send + 'static,
) -> Job<PathBuf> {
    Job::spawn(None, move || {
        last.filter(|p| p.is_dir()).unwrap_or_else(fallback)
    })
}

/// The file a Save dialog writes for `path`, the file a typed name resolved to: with the picked
/// type's extension ([`FileDlg::with_type_ext`]), or the error box's text when a name in it is
/// longer than a file system takes.
pub fn save_file(dlg: &FileDlg, path: PathBuf) -> Result<PathBuf, String> {
    let path = dlg.with_type_ext(path);
    match reprisefs::dialogops::too_long_text(&path) {
        Some(why) => Err(why),
        None => Ok(path),
    }
}

pub fn taken(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

#[cfg(test)]
mod tests;
