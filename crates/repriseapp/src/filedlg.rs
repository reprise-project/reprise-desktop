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
use reprisefs::names::Extensions;
use reprisefs::netshare::{Address, Share, Snapshot};
use reprisefs::pins::{Pin, Pins};
use reprisefs::places::{ComputerDrives, DialogPlace, Drive, LinkKind, UserDirs};
use reprisefs::search::terms::{Calendar, Terms};
use reprisefs::search::{Query, Unsearchable};
use reprisekit::controls::filedlg::DlgMode;
use reprisekit::controls::form;
use reprisekit::raster::{Rect, Scrolled};
use reprisekit::selection::Mods;
use reprisekit::text::TextRenderer;
use reprisekit::textedit::keysym;
use reprisekit::tr;
use std::sync::mpsc::Receiver;

use crate::asks::{self, Asks};
use crate::iconjobs::IconWaits;
use crate::listicons::{ListIcons, ReadIcons};
use crate::listjob::Job;
use crate::oneshot::{MsgBox, Outcome};
use crate::thumbs::Thumbs;
use reprisefs::bincap::{self, ConfirmKind, Plan, TooBig, TooBigStep};
use reprisefs::dialogops::{self, Renamed};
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
use reprisexdg::worker::StopOnDrop;

mod connect;
pub use connect::connect_shares_for_tests;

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
            enabled: p.dir.is_some() || p.unconnected().is_some(),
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

/// The dialog's own icons, grown with the text.
#[derive(Default)]
struct Icons {
    places: [Option<Canvas>; 6],
    /// A pinned folder's tile icon.
    pinned: Option<Canvas>,
    toolbar: [Option<Canvas>; 4],
    /// Of the Look in field and of a pinned folder's row in the navigation pane.
    folder: Option<Canvas>,
    /// [`LINK_ICONS`].
    links: [Option<Canvas>; 11],
    /// The navigation pane's place rows.
    pane: [Option<Canvas>; 6],
    favorites: Option<Canvas>,
    scale: i32,
    theme: Option<Arc<IconTheme>>,
    text: TextUnits,
    /// How many are stand-ins until they decoded ([`crate::iconjobs`]).
    waiting: usize,
}

/// The drawn Views icon `px` logical px across on a canvas at `scale`, as the cache's are.
fn views_icon(px: i32, scale: i32) -> Canvas {
    viewsicon::draw16_near(px * scale).at_scale(scale)
}

impl Icons {
    fn fetch(icons: &mut IconCache, u: TextUnits) -> Icons {
        use reprisefs::places::DIALOG_PLACE_ICONS;
        let (scale, theme) = (icons.scale(), icons.theme());
        let mut waiting = 0;
        let mut get = |name: &str, px: i32| match icons.get_unread(name, px) {
            Some(icon) => icon.map(|c| icontheme::grown_icon(Arc::unwrap_or_clone(c), px, u)),
            None => {
                waiting += 1;
                Some(Arc::unwrap_or_clone(icons.stand_in(name, px)))
            }
        };
        let (tile, row) = (u.len(placesbar::ICON_PX), u.len(TOOLBAR_PX));
        let mut toolbar = TOOLBAR_ICONS.map(|n| get(n, row));
        toolbar[TOOLBAR_VIEWS].get_or_insert_with(|| views_icon(row, scale));
        let fetched = Icons {
            places: DIALOG_PLACE_ICONS.map(|n| get(n, tile)),
            pinned: get("folder", tile),
            toolbar,
            folder: get("folder", row),
            links: LINK_ICONS.map(|n| get(n, row)),
            pane: DIALOG_PLACE_ICONS.map(|n| get(n, row)),
            favorites: get(FAVORITES_ICON, row),
            scale,
            theme: Some(theme),
            text: u,
            waiting: 0,
        };
        Icons { waiting, ..fetched }
    }

    fn fetched_from(&self, icons: &IconCache, u: TextUnits) -> bool {
        self.scale == icons.scale()
            && self.text == u
            && self.theme.as_ref().is_some_and(|t| Arc::ptr_eq(t, &icons.theme()))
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
            Some(_) => self.folder.clone(),
            None => self.pane.get(i).cloned().flatten(),
        };
        places.iter().enumerate().map(icon).collect()
    }

    fn places_for(&self, places: &[DialogPlace]) -> Vec<Place> {
        let icons = self.place_icons(places);
        tiles(places, |i| icons[i].clone())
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
    places.iter().position(|p| p.pin.is_none() && p.dir.as_deref() == root)
}

struct Listing {
    folder: Folder,
    /// Names shown for paths they don't spell: non-UTF-8 names and Recent Items' files.
    aliases: Vec<(String, OsString)>,
    /// The paths of files with thumbnails ([`Item::thumbnailable`]); file `i`'s entry has id `i + 1`.
    pictures: Vec<PathBuf>,
    /// Each folder with a picture of its own ([`reprisefs::meta::folder_look`]): its entry's id
    /// and the picture, which Thumbnails view draws on it.
    worn: Vec<(u64, PathBuf)>,
    icons: ListingIcons,
}

/// A folder's rows and their icons as a listing's thread read them ([`read`]).
struct Read {
    path: PathBuf,
    /// Taken before the read.
    seen: reprisefs::folderwatch::Seen,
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
    shown: Extensions,
    hidden: bool,
    keep: impl FnMut(&Item) -> bool,
    scale: i32,
    sizes: [i32; 4],
) -> Read {
    let globs = reprisefs::apps::mime_globs();
    let seen = reprisefs::folderwatch::Seen::of([path.clone()]);
    let (rows, unread) = match reprisefs::listing::dialog_rows(&path, &globs, shown, hidden, keep) {
        Ok(rows) => (rows, None),
        Err(e) => (Vec::new(), Some(e)),
    };
    let icons = ReadIcons::read(rows.iter().map(|r| &r.item), sizes, scale);
    let device = reprisefs::portable::mount_holding(&path);
    Read { path, seen, rows, unread, icons, sizes, device }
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
    let Read { path, seen: _, rows, icons: read_icons, unread: _, sizes, device: _ } = read;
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
    let mut shared = (ListingIcons::default().with_sizes(sizes)).drawing(drawn).unread();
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
                hidden_ext: r.hidden_ext,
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
        folder: Folder { id, parent, crumbs: Vec::new(), entries },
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
            e.folder = (path.parent()).map_or_else(String::new, reprisefs::netshare::shown_path);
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
type Runner = Arc<
    dyn Fn(&Query, &AtomicBool) -> Result<reprisefs::search::Found, Unsearchable> + Send + Sync,
>;

/// A search Enter asked for, read on a listing thread; dropping it stops the tool.
struct Searching {
    serial: u64,
    _cancel: StopOnDrop,
    job: Job<Found>,
}

/// What search `serial` found, read as a listing is ([`read`]).
struct Found {
    serial: u64,
    /// The search stopped at its limit or its time.
    cut: bool,
    read: Read,
    refused: Option<Unsearchable>,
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
    app.drop_file_dialog(win).is_some_and(|f| f.host.type_moved(f.dlg))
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
        .filter(|&win| app.drop_file_dialog(win).is_some_and(|f| f.host.take_thumbs(f.dlg, icons)))
        .collect()
}

/// Whether the file dialog in window `win` scrolls by itself, so the window ticks ([`tick`]).
pub(crate) fn ticking(app: &mut dyn crate::App, win: crate::WinId) -> bool {
    app.drop_file_dialog(win).is_some_and(|f| {
        let (w, h) = f.dlg.client();
        f.dlg.ticking(Rect::new(0, 0, w, h))
    })
}

/// True when the file dialog in window `win` took the tick.
pub(crate) fn tick(app: &mut dyn crate::App, win: crate::WinId, ctx: &crate::Ctx) -> bool {
    app.drop_file_dialog(win).is_some_and(|f| {
        let (w, h) = f.dlg.client();
        let px = ctx.forms().fonts.size_px;
        f.dlg.tick(std::time::Instant::now(), &ctx.text, px, Rect::new(0, 0, w, h))
    })
}

pub fn type_keep(dlg: &FileDlg) -> impl Fn(&Item) -> bool + Clone + Send + 'static + use<> {
    let pattern = dlg.picked_pattern();
    move |i| {
        pattern.as_deref().is_none_or(|p| reprisekit::controls::filedlg::pattern_keeps(p, &i.name))
    }
}

#[derive(Debug)]
pub enum Step {
    Closed,
    Redraw,
    /// Only these parts changed ([`FileDlg::edited_rect`]).
    Changed(Vec<Rect>),
    /// The wheel scrolled the list ([`FileDlg::scrolled`]).
    Scrolled(Scrolled, Vec<Rect>),
    None,
    /// A press on the dialog's size grip: the window resizes from its lower-right corner.
    Resize,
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

/// [`Host::route`]'s answer.
pub enum Routed {
    /// Accept, with the names typed or picked.
    Names(Vec<String>),
    Done(Driven),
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
    MEMORY.get_or_init(|| Memory { file: repriseconf::filedialog::path(), app: app.to_string() });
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
    /// Deleted, up to the first failure, or refused unasked.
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
        Pending { icon, primed: None, then }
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
    /// Yes deletes these, each as its plan says.
    Delete {
        paths: Vec<PathBuf>,
        plans: Vec<Plan>,
    },
    /// The answer about the item too big for its bin goes to the asker; the folders are the
    /// batch's.
    TooBig(TooBig, Vec<PathBuf>),
    /// Yes renames the entry `from` at `path` to `to`, which changes its type; anything else opens
    /// the rename box on it again.
    Rename {
        path: PathBuf,
        from: String,
        to: String,
    },
    /// Any answer ends the connection.
    Connect,
    /// Goes to the server that asked.
    Choose,
}

/// Starts a read of a folder with the last [`Host::list`]'s filter and sizes, listing hidden
/// entries with the `bool`.
type StartRead = Box<dyn Fn(&Path, bool) -> Job<Read>>;

/// The folder a drop on the file list leads to, and the files dropped, the first of which is in it.
struct Dropped {
    dir: PathBuf,
    files: Vec<PathBuf>,
}

#[derive(Default)]
pub struct Host {
    pub folders: FolderTable,
    pub folder: Option<FolderId>,
    icons: Icons,
    clicks: DoubleClick<Option<Hit>>,
    aliases: HashMap<String, OsString>,
    thumbs: Option<Thumbs>,
    /// `[folders] hide_extensions` as the last dialog opened.
    extensions: Extensions,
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
    /// The icon theme the shown listing's icons came from.
    listed_theme: Option<Arc<IconTheme>>,
    /// The last [`Host::list`] and how to start it again, once `relist` or `watch` finds the folder
    /// due.
    again: Option<(ReadKey, PathBuf, StartRead)>,
    watch: Option<reprisefs::folderwatch::Watch>,
    /// The folder shown when `watch` saw it go, and the nearest folder at or above where it went
    /// that is still there ([`Host::follow_gone`]).
    climbing: Option<(PathBuf, Job<Option<PathBuf>>)>,
    /// The folder `watch` is on.
    watched: Option<PathBuf>,
    relist: Option<reprisefs::listing::Relist>,
    /// A typed path whose folders did not answer within [`RESOLVE_WAIT`]; the next resolve of the
    /// same path takes its answer instead of starting another probe.
    probing: Option<(PathBuf, Job<Probed>)>,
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
    /// This app's entry of the memory file and the user folders, as last read.
    kept: repriseconf::filedialog::Entry,
    user_dirs: UserDirs,
    /// The folder read File name's completion asked for.
    completing: crate::pathjob::PathJob,
    /// The pinned folders, read off the loop, or the owner's ([`Host::share_pins`]).
    pins: Option<Pins>,
    /// The pinned folders the dialog's tiles show.
    shown_pins: Arc<Vec<Pin>>,
    /// The bookmarks file a test reads instead of the user's; this crate's tests without one
    /// show no pinned folders.
    pins_at: Option<PathBuf>,
    /// Every file with an execute bit wears the program icon, whatever its type.
    pub exec_icon: bool,
    /// Open picks a name that is not there too: the program asks whether to make the file.
    pub picks_missing: bool,
    /// The view the dialog opens in until one is picked from Views and kept; None is List, or
    /// Details in a dialog with chrome.
    pub first_view: Option<Mode>,
    /// The drives Look in lists under Computer.
    drives: ComputerDrives,
    /// The shares gvfs has mounted, listed after the drives, and where it posts them as they
    /// change.
    shares: Vec<Share>,
    share_changes: Option<Receiver<Snapshot>>,
    connection: Option<connect::Connection>,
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
    /// The names the volume monitors gave phones and cameras, by their FUSE folder.
    device_names: HashMap<PathBuf, String>,
    /// The device folder whose name the monitors are asked for, off the listing.
    naming: Option<(PathBuf, Job<Option<String>>)>,
    /// The device folder the listings shown are in, once its name was asked for: a miss is asked
    /// again only on a later visit.
    asked: Option<PathBuf>,
}

fn not_responding() -> String {
    reprisefs::deadline::not_responding(false, false)
}

fn may_change() -> String {
    reprisefs::deadline::not_responding(true, true)
}

/// How long the dialog waits for a listing before it goes on. Tests wait as long as it takes.
const LIST_WAIT: std::time::Duration =
    if cfg!(test) { std::time::Duration::from_secs(60) } else { crate::listjob::WAIT };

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

    /// [`Host::open`] on `start`, a document's folder, or [`Host::open_last`] once a check within
    /// [`LIST_WAIT`] says that it is no folder.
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
        match Job::spawn(None, move || dir.is_dir()).wait(LIST_WAIT) {
            Some(false) => self.open_last(fallback, fields, u),
            Some(true) => self.open(start, fields, u),
            None => {
                let mut dlg = self.open(start, fields, u);
                dlg.say(not_responding());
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
            None => last_folder(kept.folder.as_ref().map(PathBuf::from), fallback, LIST_WAIT),
        };
        self.folder = Some(self.folders.id(&dir));
        self.watched = None;
        (self.went, self.dropped_names) = (None, None);
        self.ask.drain();
        self.connection = None;
        self.deleting = None;
        self.searching = None;
        self.reading = None;
        self.again = None;
        self.climbing = None;
        self.chevron = None;
        self.completing = Default::default();
        if let Some(w) = &mut self.watch {
            w.clear();
            w.take_changed();
        }
        let config = repriseconf::current();
        self.extensions = Extensions::hidden(config.folders.hide_extensions);
        self.follow_cache(config.thumbnail_cache);
        self.start_pins();
        self.start_shares();
        let tiles = self.tiles();
        let mut dlg = self.icons.dialog_with(fields, &tiles);
        dlg.set_place_folders(self.place_folders(&tiles));
        dlg.set_name_words(|text| Terms::parse(text, &Calendar::local()).name);
        self.icons_scale = 0;
        dlg.set_text(u);
        if let Some(theme) = self.forms.take().or_else(crate::look::published_theme) {
            dlg.follow_look(&Paint { text: u, s: 1, ..theme.paint() });
        }
        let words = [kept.view.as_deref(), kept.sort.as_deref()];
        self.remembered = Remembered::read(words, kept.ascending, kept.hidden);
        match self.first_view {
            _ if kept.view.is_some() => {}
            Some(mode) => self.remembered.mode = mode,
            None if dlg.has_chrome() => self.remembered.mode = Mode::Details,
            None => {}
        }
        dlg.restore(self.remembered);
        dlg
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
                let p = Pins::start_at(file, crate::waker().waking());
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
        let (poster, rx) = crate::Poster::channel(crate::waker());
        reprisefs::netshare::follow(move |snap| poster.send(snap));
        if let Ok(snap) = rx.recv_timeout(PINS_WAIT) {
            self.keep_shares(snap);
        }
        self.share_changes = Some(rx);
    }

    /// Takes the latest shares gvfs posted; true when they changed.
    fn take_shares(&mut self) -> bool {
        let snap = self.share_changes.as_ref().and_then(|c| c.try_iter().last());
        snap.is_some_and(|s| self.keep_shares(s))
    }

    fn keep_shares(&mut self, snap: Snapshot) -> bool {
        let shares: Vec<Share> = (snap.shares.into_iter()).filter(|s| !s.is_portable()).collect();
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
        (tiles.iter()).map(|p| p.dir.as_ref().map(|d| self.folders.id(d))).collect()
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
        if shares {
            // The folder shown may be on a share listed since, which names it.
            self.refresh();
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
            match files.first().and_then(|f| f.parent()).map(Path::to_path_buf) {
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

    /// This app's entry of the memory file, and the user folders, read for [`LIST_WAIT`]; past
    /// it the last read.
    fn read_home(&mut self) -> repriseconf::filedialog::Entry {
        let memory = self.memory();
        let read = self.home_files().ask(LIST_WAIT, move || {
            let kept = memory.and_then(|m| repriseconf::filedialog::load(&m.file).remove(&m.app));
            (kept.unwrap_or_default(), UserDirs::read())
        });
        match read {
            Some((kept, dirs)) => (self.kept, self.user_dirs) = (kept, dirs),
            None => log::warn!("file dialog: home is not responding"),
        }
        self.kept.clone()
    }

    /// Changes this app's entry of the memory file, waiting [`LIST_WAIT`] for it.
    fn store(&self, change: impl FnOnce(&mut repriseconf::filedialog::Entry) + Send + 'static) {
        let Some(m) = self.memory() else {
            return;
        };
        self.home_files().run(LIST_WAIT, move || {
            if let Err(e) = repriseconf::filedialog::change(&m.file, &m.app, change) {
                log::warn!("file dialog: could not write {}: {e}", m.file.display());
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
        self.store(move |e| {
            [e.view, e.sort] = now.words().map(|w| Some(w.to_string()));
            (e.ascending, e.hidden) = (Some(now.ascending), Some(now.hidden));
        });
    }

    /// The next dialog of this app opens in `dir`, where this one was confirmed. [`Host::resolve`]
    /// keeps a picked file's folder; a host that confirms a folder pick keeps it here.
    pub fn keep_folder(&self, dir: &Path) {
        if let Some(dir) = dir.to_str().map(String::from) {
            self.store(|e| e.folder = Some(dir));
        }
    }

    /// Starts the worker that decodes the listed pictures for Thumbnails and Tiles, once; `wake`
    /// fires as they arrive and [`Host::take_thumbs`] shows them.
    fn thumbs_on(&mut self, wake: &crate::Waker) {
        self.wake.get_or_insert_with(|| wake.clone());
        self.relist.get_or_insert_with(|| reprisefs::listing::Relist::new(wake.waking()));
        if self.watch.is_none() {
            match reprisefs::folderwatch::Watch::new(wake.waking()) {
                Ok(w) => self.watch = Some(w),
                Err(e) => log::warn!("file dialog: no folder watch: {e}"),
            }
        }
        if self.thumbs.is_some() {
            return;
        }
        let cache = *self.cache.get_or_insert_with(|| repriseconf::current().thumbnail_cache);
        self.thumbs = Some(Thumbs::with_setting(cache, wake.clone()));
    }

    /// Stops a worker started under another `[thumbnail_cache]` than `want`; the next event
    /// starts one under `want`.
    fn follow_cache(&mut self, want: repriseconf::ThumbnailCache) {
        if self.cache.replace(want).is_some_and(|had| had != want) {
            self.thumbs = None;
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
        worker.follow_thumbnailers();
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
            self.icons = Icons::fetch(icons, dlg.text());
            self.wear_chrome(dlg);
        }
        let theme = icons.theme();
        if let Some(had) = &self.listed_theme
            && !Arc::ptr_eq(had, &theme)
        {
            self.listed_theme = Some(theme);
            self.refresh();
        }
        let sizes = shellview::listing_px(dlg.view(), dlg.text());
        self.list_icons.follow(scale, sizes, icons, dlg.entries_mut(), wake);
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
        let base = self.folder.and_then(|id| self.folders.path(id)).map(Path::to_path_buf);
        let (pc, edit) = dlg.completion();
        let landed = self.completing.land(pc, edit, base.as_deref(), &wake);
        self.completing.start(pc, base.as_deref(), &wake);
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
        let unsaved = self.pins.as_mut().and_then(Pins::take_failed);
        if let Some(e) = &unsaved {
            self.tell(dlg.title(), reprisefs::pins::not_saved(e));
        }
        let landed = self.icons_landed(dlg, cache) | self.box_landed(cache);
        let chevron = self.land_chevron(dlg) | self.land_device_name(dlg);
        let listed = self.take_listed(dlg, cache);
        self.land_found(dlg, cache)
            || listed
            || stepped
            || pinned
            || unsaved.is_some()
            || landed
            || chevron
            || went
    }

    /// Asks the volume monitors for the name of the device at `folder`, once a visit: a monitor
    /// that never answers holds up no listing.
    fn name_device(&mut self, folder: PathBuf) {
        if self.asked.as_ref() == Some(&folder) {
            return;
        }
        self.asked = Some(folder.clone());
        let at = folder.clone();
        let job = Job::spawn(self.wake.as_ref(), move || reprisefs::portable::device_name(&at));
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
    }

    /// Theme icons that landed in `cache` ([`crate::iconjobs`]): the places, toolbar, Look in
    /// folder and entries wearing a stand-in take theirs, and a listing whose name decodes at no
    /// size is read again for the next name. True when one changed.
    fn icons_landed(&mut self, dlg: &mut FileDlg, cache: &mut IconCache) -> bool {
        let waited = self.icons.waiting;
        if waited > 0 {
            self.icons = Icons::fetch(cache, dlg.text());
        }
        let chrome = self.icons.waiting < waited;
        if chrome {
            self.wear_chrome(dlg);
        }
        let (listed, broken) = self.list_icons.landed(cache, dlg.entries_mut());
        if broken {
            self.refresh();
        }
        chrome || listed
    }

    /// [`Host::take_thumbs`]' listings, icons and thumbnails.
    fn take_listed(&mut self, dlg: &mut FileDlg, cache: &mut IconCache) -> bool {
        self.read_due();
        self.follow_gone();
        if self.thumbs.as_mut().is_some_and(Thumbs::take_let_go) {
            self.ask_thumbs(dlg);
        }
        if self.complete(dlg) {
            return true;
        }
        if let Some((id, read)) = self.reading.as_ref().and_then(|(k, j)| Some((k.id, j.take()?))) {
            self.reading = None;
            self.show_read(dlg, id, read, cache);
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
        let scroll = matches!(
            ev,
            Event::Pointer(PointerInput::Scroll { .. } | PointerInput::ScrollAcross { .. })
        );
        let was = scroll.then(|| dlg.place());
        let mut step = self.event_inner(dlg, ev, text, forms.fonts.size_px, size, metrics);
        let mut more = dlg.hold_list_keys();
        match step {
            Step::Closed => self.end_search(dlg),
            _ => self.follow_search(dlg),
        }
        more |= self.complete(dlg);
        step = match (step, was) {
            (Step::None | Step::Changed(_), _) if more => Step::Redraw,
            (Step::Redraw, Some(was)) if !more => {
                dlg.scrolled(&was).map_or(Step::Redraw, |(by, rects)| Step::Scrolled(by, rects))
            }
            (step, _) => step,
        };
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
        let mods = |m: &crate::Mods| Mods { ctrl: m.ctrl, shift: m.shift };
        let key = matches!(ev, Event::Key(_));
        let was = key.then(|| dlg.edited_rect(text, px, r)).flatten();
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
                let latin = ch.filter(|_| dlg.menu_open());
                let latin = latin.and_then(|c| reprisekit::keycap::latin_twin(k.sym, c));
                let key = latin.map_or(key, form::Key::Access);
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
            Event::Pointer(PointerInput::Press { x, y, button: crate::BTN_RIGHT, .. }) => {
                let hit = dlg.hit(text, px, r, *x, *y);
                dlg.right_click(text, px, r, hit, (*x, *y))
            }
            Event::Pointer(PointerInput::Press { x, y, button: crate::BTN_MIDDLE, .. }) => {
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
            Event::Pointer(PointerInput::Release { x, y, button: crate::BTN_LEFT, .. }) => {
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
                dlg.wheel(text, px, r, hit, *rows)
            }
            Event::Pointer(PointerInput::ScrollAcross { x, y, cols }) => {
                let hit = dlg.hit(text, px, r, *x, *y);
                dlg.wheel_across(text, px, r, hit, *cols)
            }
            _ => return Step::None,
        };
        if matches!(out, reprisekit::controls::filedlg::Event::Edited)
            && let Some(now) = dlg.edited_rect(text, px, r)
        {
            return Step::Changed(was.into_iter().chain([now]).collect());
        }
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
                None => self.connect(dlg, i),
            },
            E::Wildcard { dir, name } => match self.wildcard_folder(&dir) {
                Some(id) => {
                    dlg.apply_wildcard(&name);
                    Step::Out(E::NeedListing(id))
                }
                None => Step::Out(E::Accept(vec![name])),
            },
            E::None => Step::None,
            E::Redraw | E::Edited => Step::Redraw,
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
        let rows = (found.into_iter()).map(|(name, path)| (name, self.folders.id(&path))).collect();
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
            self.read_again(&due);
        }
    }

    /// New Folder and a rename are waited on for [`RESOLVE_WAIT`]; Delete runs off the loop
    /// ([`Host::delete`]).
    fn change(&mut self, dlg: &mut FileDlg, ev: reprisekit::controls::filedlg::Event) {
        use reprisekit::controls::filedlg::Event as E;
        let Some(dir) = self.folder.and_then(|id| self.folders.path(id)).map(Path::to_path_buf)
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
                    Some(Err(e)) => self.tell(dlg.title(), dialogops::no_new_folder_text(&e)),
                    None => self.tell(dlg.title(), may_change()),
                }
            }
            E::Rename { from, to } => return self.rename(dlg, path_of(&from), from, to, false),
            E::Delete { names, erase } => {
                let paths: Vec<PathBuf> = names.iter().map(|n| path_of(n)).collect();
                let name = names.into_iter().next().unwrap_or_default();
                return self.delete(paths, name, erase);
            }
            _ => return,
        }
        self.refresh();
    }

    /// Renames the entry `from`, which is at `path`; `sure` as [`dialogops::rename`] has it.
    fn rename(&mut self, dlg: &mut FileDlg, path: PathBuf, from: String, to: String, sure: bool) {
        let taken: Vec<String> = dlg.entries().iter().map(|e| e.name.clone()).collect();
        let (at, old, typed) = (path.clone(), from.clone(), to.clone());
        let job = Job::spawn(None, move || {
            let globs = reprisefs::apps::mime_globs();
            dialogops::rename(&at, &old, &typed, &taken, &globs, sure)
        });
        match waited(&path, job) {
            Some(Ok(Renamed::To(name))) => {
                // A press that ended the rename may have picked another entry.
                if dlg.selected().iter().map(|e| &e.name).eq([&from]) {
                    dlg.expect(&name, false);
                }
            }
            Some(Ok(Renamed::Asks(question))) => {
                let buttons = [dlgtemplate::yes(), dlgtemplate::no()];
                let fields = msgbox::Fields { default: 1, ..box_fields(question, &buttons) };
                let title = tr!("file-dialog-rename");
                let msg = MsgBox::on_template(title, Template::MessageBox, fields);
                self.ask.ask(msg, Pending::new(WARNING_ICON, Then::Rename { path, from, to }));
            }
            Some(Err(why)) => {
                dlg.resume_rename(&from, &to);
                self.tell(&tr!("file-dialog-rename"), why);
            }
            None => self.tell(&tr!("file-dialog-rename"), may_change()),
        }
        self.refresh();
    }

    /// Delete on `paths` (for good with `shift`), the first of them listed as `name`: asked
    /// first as Explorer's Delete asks ([`dialogops::deletable`]). One Delete at a time.
    fn delete(&mut self, paths: Vec<PathBuf>, name: String, shift: bool) {
        if self.deleting.is_some() || !self.ask.is_empty() || paths.is_empty() {
            return;
        }
        self.spawn_delete(move || {
            let mut mode = match dialogops::deletable(&paths, shift) {
                Ok(mode) => mode,
                Err(refused) => return Deleting::Done(Err(refused)),
            };
            let others = reprisefs::owners::others(&paths);
            mode.ask |= others.ask();
            let is_dir = matches!(paths.as_slice(), [one] if one.is_dir() && !one.is_symlink());
            Deleting::Mode { paths, name, mode, others, is_dir }
        });
    }

    fn spawn_delete(&mut self, work: impl FnOnce() -> Deleting + Send + 'static) {
        self.deleting = Some(Job::spawn(self.wake.as_ref(), work));
    }

    /// Delete's next step, back from off the loop.
    fn deleted(&mut self, step: Deleting) {
        match step {
            Deleting::Mode { paths, .. } if paths.is_empty() => {}
            Deleting::Mode { paths, name, mode, others, is_dir } => {
                if !mode.ask {
                    return self.delete_now(paths, mode.plans);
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
                    default: dlgtemplate::delete_default_index(&buttons, mode.risks()),
                    ..box_fields(text, &buttons)
                };
                let icon = match erases {
                    true => WARNING_ICON,
                    false => "user-trash-full",
                };
                let then = Then::Delete { paths, plans: mode.plans };
                let msg = MsgBox::on_template(title, template, fields);
                self.ask.ask(msg, Pending::new(icon, then));
            }
            Deleting::Measured(asker, dirs) => self.too_big_step(asker, dirs),
            Deleting::Done(done) => {
                if let Err((path, e)) = done {
                    log::warn!("file dialog: could not delete {}: {e}", path.display());
                    let text = dialogops::delete_failed_text(&path, &e);
                    self.tell(&reprisekit::kit_tr!("error-deleting"), text);
                }
                self.refresh();
            }
        }
    }

    /// Does with each of `paths` what `plans` says, once what goes to a Recycle Bin is measured
    /// against that bin's cap.
    fn delete_now(&mut self, paths: Vec<PathBuf>, plans: Vec<Plan>) {
        if plans.iter().all(Plan::erases) {
            let plan = paths.into_iter().zip(plans).collect();
            return self.spawn_delete(move || Deleting::Done(dialogops::delete(plan)));
        }
        self.spawn_delete(move || {
            let dirs = (paths.iter()).filter(|p| p.is_dir() && !p.is_symlink()).cloned().collect();
            Deleting::Measured(dialogops::measure(paths, plans), dirs)
        });
    }

    /// Asks about the next item too big for its Recycle Bin, or deletes the batch as answered.
    /// The batch waits on the question, so it comes up ahead of a box that is only waiting.
    fn too_big_step(&mut self, asker: TooBig, dirs: Vec<PathBuf>) {
        let path = match asker.step() {
            TooBigStep::Ask(path, _) => path.to_path_buf(),
            TooBigStep::Done(plan) => {
                return self.spawn_delete(move || Deleting::Done(dialogops::delete(plan)));
            }
            TooBigStep::Cancelled => return,
        };
        let title = bincap::delete_title(ConfirmKind::of(1, dirs.contains(&path)));
        let buttons: Vec<String> = match asker.many() {
            true => vec![
                dlgtemplate::yes(),
                reprisekit::kit_tr!("yes-to-all"),
                dlgtemplate::no(),
                reprisekit::kit_tr!("cancel"),
            ],
            false => vec![dlgtemplate::yes(), dlgtemplate::no()],
        };
        let text = asker.text(&path);
        let fields = msgbox::Fields {
            default: dlgtemplate::delete_default_index(&buttons, true),
            ..box_fields(text, &buttons)
        };
        let msg = MsgBox::on_template(&title, Template::MessageBox, fields);
        (self.ask).ask_held(msg, Pending::new(WARNING_ICON, Then::TooBig(asker, dirs)));
    }

    /// An OK box titled `title` saying `text`, behind any box up.
    pub fn tell(&mut self, title: &str, text: String) {
        let msg =
            MsgBox::ask(title, text, None).sounding(crate::sound::Event::of_box_icon(ERROR_ICON));
        self.ask.ask(msg, Pending::new(ERROR_ICON, Then::Nothing));
    }

    /// The box up over the dialog, asking before Delete or saying why a rename or a delete
    /// failed. The repriseapp host shows it as a child window of the dialog's
    /// ([`crate::filebox`]).
    pub fn asking(&self) -> Option<&MsgBox> {
        self.ask.up().map(|(m, _)| m)
    }

    /// The window of the box up.
    pub(crate) fn box_child(&self, ctx: &crate::Ctx) -> Option<crate::Child> {
        self.login_child(ctx).or_else(|| self.ask.child(ctx))
    }

    /// Gives the box up its icon from `icons`, a blank stand-in while it decodes off the loop
    /// ([`crate::iconjobs`]) and the icon once it landed: true when the icon changed.
    pub(crate) fn prime_box(&mut self, icons: &mut IconCache) -> bool {
        if let Some(b) = self.login() {
            return b.land_icon(icons);
        }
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
        (self.ask.up()).and_then(|(_, p)| p.primed.as_ref()).is_some_and(|w| w.landed(icons))
    }

    /// An event on box window `win`. Closing the box up carries out its answer (Yes deletes, an
    /// answer about an item too big for its bin goes on to the next), and the next box is up.
    pub(crate) fn box_event(
        &mut self,
        dlg: &mut FileDlg,
        win: crate::WinId,
        ev: &Event,
        text: &TextRenderer,
        theme: &Theme,
    ) -> Outcome {
        match self.ask.event(win, ev, text, theme) {
            asks::Answer::None => Outcome::None,
            asks::Answer::Redraw => Outcome::Redraw,
            asks::Answer::Closed(p, button) => {
                self.answered(dlg, p.then, button);
                Outcome::Closed(button)
            }
        }
    }

    /// Button `button` pressed on the box, None for Escape or the close box.
    fn answered(&mut self, dlg: &mut FileDlg, then: Then, button: Option<usize>) {
        use reprisefs::bincap::Answer;
        match then {
            Then::Nothing => {}
            Then::Delete { paths, plans } => {
                if button == Some(0) {
                    self.delete_now(paths, plans);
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
            Then::Rename { path, from, to } => match button {
                Some(0) => self.rename(dlg, path, from, to, true),
                _ => _ = dlg.resume_rename(&from, &to),
            },
            Then::Connect => self.end_connection(),
            Then::Choose => self.chosen(button),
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
            let (wake, shown) = (self.wake.clone(), self.extensions);
            move |path: &Path, hidden: bool| {
                let (path, keep) =
                    (path.to_path_buf(), picks(folders_only, typed.clone(), keep.clone()));
                Job::spawn(wake.as_ref(), move || read(path, shown, hidden, keep, scale, sizes))
            }
        };
        let job = match self.reading.take() {
            Some((k, job)) if k == key => job,
            _ => start(&path, key.hidden),
        };
        self.again = Some((key.clone(), path, Box::new(start)));
        let first = dlg.folder().is_none();
        // The open that said so has waited for this folder already.
        let told = first && self.folder == Some(id) && dlg.said().is_some();
        match job.wait(if told { std::time::Duration::ZERO } else { LIST_WAIT }) {
            Some(r) => self.show_read(dlg, id, r, icons),
            None => {
                if first {
                    dlg.say(not_responding());
                }
                self.reading = Some((key, job));
            }
        }
    }

    /// Reads the last listed folder again once a link it listed unfollowed has answered, gvfs
    /// metadata changed for a file in it, or the watch saw an entry in it change.
    fn read_due(&mut self) {
        let mut due = self.relist.as_ref().map(|r| r.take()).unwrap_or_default();
        if self.watch.as_mut().is_some_and(|w| w.take_changed())
            && let Some(dir) = &self.watched
        {
            due.insert(dir.clone());
        }
        self.read_again(&due);
    }

    /// Reads the last listed folder again when it is one of `due`, unless a read is under way
    /// already.
    fn read_again(&mut self, due: &BTreeSet<PathBuf>) {
        if self.reading.is_none()
            && let Some((key, path, start)) = &self.again
            && due.contains(path)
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
        let key = ReadKey { id: self.folders.id(&dir), ..key };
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
                self.tell(dlg.title(), reprisefs::dialogops::unreadable_text(&read.path, e));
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
        let seen = read.seen.clone();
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
                id: if link.dir == path { id } else { self.folders.id(&link.dir) },
                label: link.label,
                depth: link.depth,
                icon: self.icons.link(link.kind),
            })
            .collect();
        self.folder = Some(id);
        if let Some(w) = &mut self.watch
            && self.watched.as_ref() != Some(&path)
        {
            let add = w.watch(&path).since(seen);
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
        let p = &mut self.pictures;
        p.generation += 1;
        p.answered.clear();
        p.scale = icons.scale();
        p.ids = (1..).zip(&l.pictures).map(|(id, path)| (path.clone(), id)).collect();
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

    /// Lists the dialog's folder once, unless it is still being read, and again when
    /// [`Host::type_moved`].
    fn ensure_listed<K>(&mut self, dlg: &mut FileDlg, icons: &mut IconCache, keep: &K)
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

    /// A pasted or dropped File name moved Files of type off the one the folder was listed for. The
    /// App host then sends `Event::FieldDropped`, whose drive lists the folder again.
    pub(crate) fn type_moved(&self, dlg: &FileDlg) -> bool {
        (self.folder.zip(self.again.as_ref()))
            .is_some_and(|(id, (k, ..))| k.id == id && k.filter != dlg.filter())
    }

    pub fn alias(&mut self, shown: String, raw: OsString) {
        self.aliases.insert(shown, raw);
    }

    /// Runs `ev` through `dlg`: lists its folder, lists again for a filter change, a typed
    /// pattern or a typed folder name, and leaves the program a picked file (a folder in folder
    /// mode) or a cancel. Listings keep what [`type_keep`] keeps.
    pub fn drive(&mut self, dlg: &mut FileDlg, ev: &Event, ctx: &mut crate::Ctx) -> Driven {
        let (text, forms) = (ctx.text.clone(), ctx.forms());
        self.drive_keeping(dlg, ev, &text, &forms, ctx, type_keep)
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
        match self.route(dlg, ev, text, forms, ctx, &keep) {
            Routed::Names(names) => {
                let out = reprisekit::controls::filedlg::Event::Accept(names);
                self.handle(dlg, out, &mut ctx.icons, &keep)
            }
            Routed::Done(driven) => driven,
        }
    }

    /// [`Host::drive_keeping`] for a program that takes the accepted names itself.
    pub fn route<K>(
        &mut self,
        dlg: &mut FileDlg,
        ev: &Event,
        text: &TextRenderer,
        forms: &Theme,
        ctx: &mut crate::Ctx,
        keep: impl Fn(&FileDlg) -> K,
    ) -> Routed
    where
        K: Fn(&Item) -> bool + Clone + Send + 'static,
    {
        self.ensure_listed(dlg, &mut ctx.icons, &keep(dlg));
        let step = self.event(dlg, ev, text, forms, ctx.size, &ctx.theme.metrics);
        self.follow_view(dlg, &mut ctx.icons);
        Routed::Done(match step {
            Step::Closed => Driven::Cancelled,
            Step::Redraw => Driven::Reply(Box::new(crate::Reply::redraw())),
            Step::Changed(rects) => Driven::Reply(Box::new(crate::Reply::changed(rects))),
            Step::Scrolled(by, rects) => {
                Driven::Reply(Box::new(crate::Reply::scrolled(Some((by, rects)))))
            }
            Step::Resize => Driven::Reply(Box::new(crate::Reply::resize())),
            Step::None => Driven::Reply(Box::new(crate::Reply {
                unchanged: matches!(ev, Event::Key(_) | Event::KeyUp(_)),
                ..crate::Reply::none()
            })),
            Step::Out(reprisekit::controls::filedlg::Event::Accept(names)) => {
                return Routed::Names(names);
            }
            Step::Out(out) => self.handle(dlg, out, &mut ctx.icons, &keep),
        })
    }

    /// The part of [`Host::drive`] after the dialog gave out `out`.
    pub fn handle<K>(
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

    /// The answer lands through [`Host::take_thumbs`]; a search under way stops. Recent Items has
    /// no folder to search, so the dialog stops waiting at once.
    fn search<K>(&mut self, dlg: &mut FileDlg, serial: u64, text: &str, scale: i32, keep: K)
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
        let (text, hidden) = (text.to_string(), dlg.show_hidden());
        let folders_only = dlg.mode() == DlgMode::Folder;
        let keep = picks(folders_only, dlg.wildcard().map(str::to_string), keep);
        let sizes = shellview::listing_px(dlg.view(), dlg.text());
        let cancel = StopOnDrop::default();
        let (stop, run, shown) = (cancel.flag(), self.search_run.clone(), self.extensions);
        let job = Job::spawn(self.wake.as_ref(), move || {
            let globs = Arc::new(reprisefs::apps::mime_globs());
            let mut query = Query::typed(&text, &root, &globs);
            query.filter.hidden = hidden;
            let found = match run {
                Some(run) => run(&query, &stop),
                None => reprisefs::search::try_run(&query, &stop),
            };
            let refused = found.as_ref().err().copied();
            let found = found.unwrap_or_default();
            let cut = found.cut || found.paths.len() >= query.limit;
            let live = (found.paths.iter())
                .take_while(|_| !stop.load(Ordering::Relaxed))
                .map(PathBuf::as_path);
            let rows = reprisefs::listing::found_rows(live, &globs, shown, hidden, keep);
            let icons = ReadIcons::read(rows.iter().map(|r| &r.item), sizes, scale);
            let seen = Default::default();
            let (path, unread, device) = (query.root, None, None);
            let read = Read { path, seen, rows, unread, icons, sizes, device };
            Found { serial, cut, read, refused }
        });
        self.searching = Some(Searching { serial, _cancel: cancel, job });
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
        if let Some(why) = found.refused {
            dlg.say(why.says());
        }
        if found.cut {
            dlg.found_in_part();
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
    fn follow_view(&mut self, dlg: &mut FileDlg, icons: &mut IconCache) {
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

    /// A folder opens in `dlg` with the name field emptied, but is the pick in folder mode; a name
    /// that is no pick says why in a box over the dialog, titled like it.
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
            Ok((Resolved::File(path), there)) if dlg.mode() == DlgMode::Folder => {
                self.tell(dlg.title(), dialogops::not_a_folder_text(&path, there == Some(true)));
                Driven::Reply(Box::new(crate::Reply::redraw()))
            }
            Ok((Resolved::File(path), Some(false)))
                if dlg.mode() == DlgMode::Open && !self.picks_missing =>
            {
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
        let base = self.folder.and_then(|id| self.folders.path(id));
        let recent = base.is_some_and(reprisefs::places::is_recent);
        let led = match dlg.one_name(name) {
            true => reprisefs::dialogops::named_path(base, name, &self.aliases)
                .and_then(|path| self.probe(path)),
            false => self.resolve_probed(name),
        };
        let nowhere = match &led {
            Ok((Resolved::File(_), there)) => *there == Some(false),
            Ok(_) => false,
            Err(_) => recent,
        };
        // A file listed without its extension opens by the name shown, unless two show it.
        let mut shown = dlg.entries().iter().filter(|e| e.label() == name);
        let only = shown.next().filter(|e| shown.next().is_none() && e.name != name);
        match only.filter(|_| nowhere && dlg.mode() == DlgMode::Open) {
            Some(e) => self.resolve_probed(&dlg.pick_name(e)),
            None => led,
        }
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
            Probed { parent: true, file, .. } => {
                if let Some(dir) = path.parent() {
                    self.keep_folder(dir);
                }
                Ok((Resolved::File(path), file))
            }
            Probed { .. } => {
                Err(reprisefs::dialogops::no_folder_text(path.parent().unwrap_or(&path)))
            }
        }
    }
}

/// The icon of a question whose Yes deletes for good.
const WARNING_ICON: &str = "dialog-warning";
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

/// `path` for a field or a file that holds text. Err is the sentence for a box.
pub fn path_text(path: &Path) -> Result<String, String> {
    let shown = || reprisefs::netshare::shown_path(path);
    (path.to_str().map(str::to_string)).ok_or_else(|| tr!("file-dialog-not-utf8", path = shown()))
}

/// How long a program waits on a path that a person gave it before it calls the path dead.
pub const RESOLVE_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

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
    Job::spawn(None, move || last.filter(|p| p.is_dir()).unwrap_or_else(fallback))
}

/// [`folder_or`]'s answer, or home, unchecked, past `wait`.
fn last_folder(
    last: Option<PathBuf>,
    fallback: impl FnOnce() -> PathBuf + Send + 'static,
    wait: std::time::Duration,
) -> PathBuf {
    folder_or(last, fallback).wait(wait).unwrap_or_else(|| {
        log::warn!("file dialog: the last folder or the fallback is not responding; opening home");
        std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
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
