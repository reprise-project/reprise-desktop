//! Explorer: the file manager. The window is glue: the chrome is
//! reprisekit's controls, the file system is reprisefs, and every input
//! resolves to a [`commands::Command`] before anything changes.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("explorer");
use reprisekit::tr;

mod acting;
mod appimage;
mod appswatch;
mod bin_props;
mod browse;
mod checksums;
mod choosedetails;
mod chrome;
mod cli;
mod commands;
mod copydlg;
mod departures;
mod details;
mod dialogs;
mod drag;
mod extracting;
mod favorites;
mod filemanager;
mod fileops;
mod folder_opts;
mod foldertree;
pub mod gio_mount;
mod groups;
#[cfg(test)]
mod i18n_tests;
mod icons;
mod intozip;
mod keys;
mod listing;
mod live;
mod mediaprobe;
mod menus;
mod navrow;
mod newshortcut;
mod open;
mod openmany;
mod openwith;
mod pane;
mod panereader;
mod place;
mod pointer;
mod preview;
mod previewpane;
mod print;
mod props_dialog;
mod props_host;
mod props_picture;
mod removing;
mod rename;
mod replacelook;
mod search;
mod sendreads;
mod settings;
mod shares;
mod shown;
mod sortphotos;
mod space;
mod tabs;
mod tree;
mod volumes;
mod window;
mod zipkey;

use appswatch::AppIndex;
#[cfg(test)]
use appswatch::{AppsWatch, WineLookup};
pub use cli::main;
#[cfg(test)]
use cli::parse_args;
use cli::{Alone, NEW_WINDOW, Start, reopen_arg};
#[cfg(test)]
use dialogs::DIALOG;
use dialogs::{Dialog, PROGRAM_BROWSE, is_dialog};
use menus::MenuState;
use place::{Found, Listed, Place, sort_order_grouped};
use props_dialog::{PROPS, Props};
use repriseapp::keys::AltArm;
use repriseapp::listicons::{ListIcons, ReadIcons};
use repriseapp::listjob::Job;
use repriseapp::oneshot;
use repriseapp::print::Printing;
use repriseapp::thumbs::Thumbs;
use repriseapp::{
    App, BTN_LEFT, BTN_RIGHT, Child, Ctx, DropForm, Event, FileDrop, HeldKey, MAIN, PointerInput,
    Reply, WinId,
};
use reprisefs::folderwatch::Watch;
use reprisefs::itemmenu::{Facts, Kind};
use reprisefs::listing::Item;
use reprisefs::program::{Confirm, ScriptOpen};
use reprisekit::controls::addressbar::AddressBar;
use reprisekit::controls::combo::{self, ListItem};
use reprisekit::controls::explorerbar::ExplorerBar;
use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::menubar::{self, Bar, Key};
use reprisekit::controls::pathcomplete;
use reprisekit::controls::scrollbar::ThumbDrag;
use reprisekit::controls::shellview::{self, Field, Group, LayoutCache, ShellView};
use reprisekit::controls::statusbar::{self, StatusBar};
use reprisekit::controls::taskpane::TaskPane;
use reprisekit::controls::toolbar::ToolBar;
use reprisekit::controls::treeview::{Style, TreeView};
use reprisekit::history::History;
use reprisekit::pointer::DoubleClick;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::textedit::{FieldPress, keysym};
use reprisekit::theme::{TextUnits, Theme};
use settings::Settings;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use window::Popup;

/// Index of the Folders button in [`Explorer::toolbar`]'s items, for the latched state.
const FOLDERS_ITEM: usize = 4;
/// How far the pointer must travel from a press before it is a drag, not a click.
const DRAG_SLOP: i32 = 4;

/// What the buttons of the view's note do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum NoteAct {
    #[default]
    None,
    /// The compressed folder's password box comes up again.
    Password,
    /// A search miss searches again elsewhere ([`search::again_labels`]).
    SearchAgain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Address,
    Search,
    Tree,
    /// The task pane, on [`TaskPane::focus`]'s stop.
    Tasks,
    /// The shell layout's command bar, on its `focus` stop.
    Commands,
    View,
}

pub type Hover = repriseapp::tip::Rest<HoverOn>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoverOn {
    Entry(usize),
    Pane(usize, usize),
    Chrome(navrow::ChromeTip),
}

/// Where its top-left goes and what it says. An entry's is the infotip's box; a pane row's and a chrome button's the plain tooltip's.
pub struct Tip {
    pub at: (i32, i32),
    pub lines: Vec<String>,
    pub plain: bool,
}

/// A start that waits on its token, asked for with [`Reply::handoffs`].
pub(crate) enum Launch {
    /// The configured terminal's command line, in this folder and its program's app scope, and
    /// the name its error box shows.
    Terminal(Vec<std::ffi::OsString>, PathBuf, Option<reprisefs::apps::AppId>, String),
    /// The program file at this path, run as this command line in its folder and app scope, while
    /// the [`Confirm`] holds.
    Run(PathBuf, Vec<std::ffi::OsString>, Option<reprisefs::apps::AppId>, Confirm),
    /// A program's command line in its app scope and in the folder its entry, named `name`, starts
    /// it in ([`Explorer::start_app`]), handed to its running instance first when `bus`, its entry
    /// and the terminal, says how ([`reprisefs::apps::bus_start`]).
    App {
        argv: Vec<std::ffi::OsString>,
        dir: Option<PathBuf>,
        scope: Option<reprisefs::apps::AppId>,
        name: String,
        bus: Option<std::sync::Arc<(reprisefs::apps::AppEntry, String)>>,
        /// The file a question was about and its answer, which must still hold.
        answered: Option<(PathBuf, Confirm)>,
    },
    /// Save as PDF's file dialog, which takes the focus with the token ([`Printing::handoff`]).
    Print,
}

/// Where [`Explorer::open_folder`] opens a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Follow {
    Here,
    NewTab,
    /// The folder's own window (`[folders] new_window`): one that shows it already comes forward.
    /// A place with no folder opens here.
    OwnWindow,
    /// One more window, also when one shows the folder already.
    NewWindow,
}

/// What an unmounted drive's Folders node stands for ([`Explorer::unmounted_at`]), which mounts
/// on opening.
pub(crate) enum Unmounted {
    Volume(Box<reprisefs::udisks::Volume>),
    Device(reprisefs::portable::Device),
}

/// Starts `argv` as its own process in app `app`'s scope, its window taking the focus.
pub(crate) fn spawn_in(argv: &[&std::ffi::OsStr], app: &'static str) -> Reply {
    Reply {
        spawn: vec![argv.iter().map(|a| a.to_os_string()).collect()],
        spawn_app: Some(reprisefs::apps::AppId::from_static(app)),
        ..Reply::none()
    }
}

/// What opening a file came to: a program run, or the opening of a file in its program.
pub(crate) enum Opened {
    /// A program file to run as this command line in this app scope, once its token is in
    /// ([`Launch::Run`]).
    Run(Vec<std::ffi::OsString>, Option<reprisefs::apps::AppId>, Confirm),
    Ran(std::io::Result<()>),
    /// The program of the entry named this, which did not start.
    NotStarted(String, std::io::Error),
    /// A file that raises this question first; a script runs as the [`ScriptOpen`] says once Run is
    /// picked.
    Ask(ScriptOpen, reprisefs::program::Question),
    /// A document whose program is this AppImage of the Start menu, and how it asks.
    InImage(PathBuf, Confirm),
    /// The question before an AppImage opens these documents.
    AskIn(Vec<PathBuf>, reprisefs::program::Question),
    Open(Result<reprisefs::props::Opening, reprisefs::apps::ExecRefused>),
    /// A file to open in the program that runs it, once its token is in and while the answer to
    /// its question holds.
    OpenAnswered(reprisefs::props::Opening, Confirm),
    /// A file whose type has no program: Open With asks for one.
    Choose,
    /// An archive that opens as a compressed folder ([`reprisefs::archive::opens_as_folder`]).
    Browse(Follow),
    /// A file of a compressed folder copied out to `.0`, and what opening the copy came to.
    Copied(PathBuf, Box<Opened>),
    /// The regular file a document shortcut opens, and what opening it came to.
    Target(PathBuf, Box<Opened>),
    /// A file of a compressed folder that could not be copied out, and why.
    NotCopied(String),
    /// A file of a compressed folder that would run as a program and holds no text to read
    /// ([`reprisefs::program::Asked::Zipped`]), which is not opened.
    Runs,
    /// A `.desktop` file not allowed to launch yet, as read: a box asks first
    /// ([`Explorer::ask_launcher`]).
    Launcher(Box<reprisefs::program::LauncherAsk>),
    /// A program `.desktop` file Allow Launching refuses ([`reprisefs::apps::Launchable::Refused`]).
    Refused,
    /// Allow Launching failed, for this reason.
    NotAllowed(String),
}

impl Opened {
    /// `how` opening `docs` in the AppImage `image` came out.
    fn in_image(
        image: &Path,
        docs: Vec<PathBuf>,
        how: std::io::Result<reprisefs::appimage::OpenIn>,
    ) -> Opened {
        use reprisefs::appimage::OpenIn;
        match how {
            Ok(OpenIn::Ask(question)) => Opened::AskIn(docs, question),
            Ok(OpenIn::Run(argv, how)) => {
                let name = image.file_name().unwrap_or_default().to_string_lossy();
                Opened::Run(argv, reprisefs::apps::AppId::new(&name), how)
            }
            Err(e) => Opened::Ran(Err(e)),
        }
    }
}

/// How long a settings change waits to be written, gathering the changes made meanwhile.
pub(crate) const SETTINGS_SAVE_AFTER: std::time::Duration = std::time::Duration::from_secs(1);

/// How long a listing is waited for before the window goes on. Tests wait as long as it takes.
pub(crate) const LIST_WAIT: std::time::Duration =
    if cfg!(test) { std::time::Duration::from_secs(60) } else { repriseapp::listjob::WAIT };

/// A listing read still in flight. A relist with the same key waits on it instead of starting
/// another, so relists of a folder on a dead mount hold one listing thread.
pub(crate) struct Reading {
    /// The place, hidden-files setting and icon scale the read was started with.
    key: (Place, bool, i32),
    job: Job<Read>,
    /// The listing's number ([`departures::Departures::begin`]).
    begun: u64,
    /// A relist joined the read after it started: the folder is read once more when it lands.
    again: bool,
    /// What waits on this read, run once it lands and is shown; leaving the place drops it
    /// ([`Explorer::once_listed`]).
    after: Vec<AfterRead>,
    /// The read started after its work was set: the work runs when it lands, whatever relist
    /// joined it, so a run of relists defers it at most once.
    fresh: bool,
    /// Not only a watch wants it ([`Explorer::unasked`]).
    asked: bool,
    /// When the window says that the place does not answer; None once it did.
    tells: Option<std::time::Instant>,
}

impl Reading {
    pub(crate) fn new(key: (Place, bool, i32), begun: u64, job: Job<Read>) -> Reading {
        let (after, tells) = (Vec::new(), None);
        Reading { key, job, begun, again: false, after, fresh: false, asked: true, tells }
    }
}

/// An opened file whose opening ([`Explorer::open_file`]) has not answered.
struct Opening {
    at: PathBuf,
    job: Job<Opened>,
    /// As [`Reading::tells`].
    tells: Option<std::time::Instant>,
    /// For a file that a compressed folder's copy opens.
    progress: Option<copydlg::Progress>,
}

/// [`Explorer::touches`] as something was asked for: its end moves the selection or the keyboard
/// only while no more came, so that what the person picked since stays. None never does.
pub(crate) type Since = Option<u64>;

/// The selection and scroll a tab that opened gets back once its folder is listed.
struct TabView {
    place: Place,
    selected: Vec<PathBuf>,
    scroll: (usize, i32),
    since: Since,
}

/// Work that waits on a place's listing ([`Explorer::once_listed`]).
#[derive(Debug)]
pub(crate) enum AfterRead {
    /// The `--select` entries, a rename's or a put's result, or the folder Up and Back leave.
    Select(Vec<PathBuf>, Since),
    /// What New made ([`Explorer::pick_made`]).
    Made(PathBuf, bool, Since),
    /// The no-match note's search in another place ([`Explorer::search_again_in`]).
    Search(String),
    /// A New over search results ([`Explorer::new_out_of_search`]); a listing that failed drops it.
    New(crate::commands::Command),
    /// The keyboard goes from the Address to the list, for a server's address typed there.
    LeaveAddress(Since),
}

/// Typed address text ([`Explorer::navigate`]) or the command line's place waiting on whether its
/// folder exists.
pub(crate) struct Checking {
    /// None for the command line's place ([`Explorer::open`]).
    typed: Option<String>,
    place: Place,
    /// The place shown at Enter: an answer landing after the window moved on is dropped.
    from: Place,
    /// What the text names once checked.
    job: Job<Found>,
    /// As [`Reading::tells`].
    tells: Option<std::time::Instant>,
}

/// A place as a listing's thread read it ([`Explorer::show`]).
pub(crate) struct Read {
    place: Place,
    listed: Listed,
    icons: ReadIcons,
    /// The sizes the icon files were decoded at ([`shellview::listing_px`]).
    sizes: [i32; 4],
    /// The Templates folder's files, read with a folder's listing; None for search results.
    templates: Option<Vec<reprisefs::templates::Template>>,
}

pub struct Explorer {
    pub place: Place,
    pub history: History<Place>,
    pub sv: ShellView,
    /// What `sv.note`'s buttons do, set with it ([`Explorer::show_note`]).
    note_act: NoteAct,
    sv_layout: LayoutCache,
    pub items: Vec<Item>,
    /// `sv.groups` are the listing's own (Computer's device groups), not Show in Groups'.
    listed_groups: bool,
    /// By path, for the thumbnails the worker hands back. Rebuilt by [`Explorer::resort`].
    item_index: HashMap<PathBuf, usize>,
    pub tree: TreeView,
    pub tree_places: foldertree::Places,
    /// The Folders nodes whose children wear their own or special-folder icons, read again at a
    /// new scale.
    tree_art: Vec<Place>,
    /// The drives Computer lists. The scan stats every mount (a hung network
    /// mount blocks it), so it runs on a listing thread in [`Explorer::scan_drives`].
    pub drives: Vec<reprisefs::places::Drive>,
    /// Tells a drive's root apart from a plain folder in the tree.
    pub drive_mounts: Vec<PathBuf>,
    /// Where gvfs mounts shares and phones ([`reprisefs::netshare::mounts_dir`]).
    pub(crate) gvfs_dir: PathBuf,
    /// Computer's drives' space, read at each listing ([`space`]).
    pub(crate) spaces: space::Spaces,
    pub(crate) statvfs: space::Statvfs,
    pub(crate) folder_free: space::FolderFree,
    pub(crate) scanning: Option<Job<Vec<reprisefs::places::Drive>>>,
    /// The mounts changed while [`Explorer::scanning`] was read.
    scan_again: bool,
    pub(crate) udisks: Option<reprisefs::udisks::Udisks>,
    /// Whether the user is an administrator to polkit, read on first use ([`Explorer::is_admin`]).
    pub(crate) admin: std::cell::OnceCell<bool>,
    /// The drive the Rename box is up on, as it was when it opened.
    pub(crate) relabeling: Option<reprisefs::udisks::Volume>,
    /// The balloon under the Rename box after a key the drive's name had no room for.
    pub(crate) rename_balloon: Option<String>,
    /// Read with every drive scan and every Computer listing, and taken from
    /// `volume_changes`: a stick plugged in without being mounted doesn't change `/proc/mounts`.
    pub(crate) volumes: reprisefs::udisks::Snapshot,
    /// [`reprisefs::udisks::follow`]'s snapshots, each with a wake.
    volume_changes: Option<std::sync::mpsc::Receiver<reprisefs::udisks::Snapshot>>,
    /// The network shares gvfs has mounted, Computer's Network Locations.
    pub(crate) shares: reprisefs::netshare::Snapshot,
    /// [`reprisefs::netshare::follow`]'s snapshots, each with a wake.
    share_changes: Option<std::sync::mpsc::Receiver<reprisefs::netshare::Snapshot>>,
    /// The phones and cameras gvfs's volume monitors list, without their mounts.
    pub(crate) portable: Vec<reprisefs::portable::Device>,
    /// [`reprisefs::portable::follow`]'s lists, each with a wake.
    portable_changes: Option<std::sync::mpsc::Receiver<Vec<reprisefs::portable::Device>>>,
    /// A mount holding the place arrived after the tree followed it there: the tree follows the
    /// place again once Computer's node is read, unless a walk to the place got there first.
    pub(crate) refollow: bool,
    /// A place the Folders tree stopped short of, as a folder on its way was read before the next
    /// one was made, and that folder while its read again is out. The tree follows the place
    /// when that read lands, and not again while the window stays there.
    pub(crate) chasing: Option<(Place, Option<Place>)>,
    /// A connection to a server under way ([`shares`]).
    pub(crate) connection: Option<shares::Connection>,
    /// The address last typed into Connect to Server, offered again.
    pub(crate) last_server: String,
    /// Read once ([`place::globs`]): they change on a package install, not between listings.
    pub(crate) globs: Arc<reprisefs::apps::MimeDb>,
    /// Whether `globs` came from the read rather than its fallback.
    globs_landed: bool,
    /// The home and document folders a listing gives their own icon, read once.
    specials: Vec<(PathBuf, &'static str)>,
    /// Whether `specials` came from the `user-dirs.dirs` read rather than its fallback.
    specials_landed: bool,
    /// [`place::roots`], taken with `specials`.
    pub(crate) roots: pane::Roots,
    pub bar: Bar,
    pub toolbar: ToolBar,
    /// Glass's command bar, and what each of its commands does ([`chrome::commands_for`]).
    pub cmdbar: reprisekit::controls::commandbar::Commandbar,
    pub(crate) cmdbar_acts: Vec<chrome::BarAct>,
    pub address: AddressBar,
    /// The shell layout's nav row. Its crumbs show while the address is not edited, the edit
    /// being `address`'s field; its search field is the toolbar's Search field too ([`search`]).
    pub navrow: reprisekit::controls::navrow::NavRow,
    /// The crumb a drag over the window would drop into, its segment lit.
    pub(crate) crumb_drop: Option<usize>,
    /// The place each crumb names, which a drop on it resolves from.
    pub(crate) crumb_places: Vec<Place>,
    /// The place whose search the crumbs name ([`Explorer::sync_search_crumb`]).
    pub(crate) search_crumb: Option<Place>,
    /// The shell layout's details pane, its facts set with the status bar's panels.
    pub details: reprisekit::controls::detailspane::DetailsPane,
    /// The details pane wears a stand-in for an icon still decoding.
    details_wait: bool,
    /// The look took the shell layout when the window last looked ([`Explorer::follow_look`]).
    shell_on: bool,
    /// The narrowest client the shell layout keeps its nav row whole in, at the last look.
    shell_min_w: i32,
    /// The narrowest client the rebar layout's menu bar shows every title in, at the last look.
    menu_min_w: i32,
    /// The folder read the address bar's completion asked for.
    address_job: repriseapp::pathjob::PathJob,
    pub address_places: Vec<Place>,
    /// The place the address drop's rows were built for ([`Explorer::sync_address_rows`]).
    address_rows_for: Option<Place>,
    /// A breadcrumb chevron menu's subfolder read still out ([`Explorer::open_crumb_menu`]).
    pub(crate) crumb_menu: Option<chrome::CrumbMenu>,
    pub(crate) search: search::Search,
    /// The window opened to search the place shown (`--search`), which its title says until
    /// it shows another place.
    pub(crate) opened_to_search: bool,
    /// The folder's own view while search results show in theirs ([`Explorer::search_view`]).
    pub(crate) folder_mode: Option<shellview::Mode>,
    pub(crate) narrow: search::Narrow,
    /// The Search field's terms list ([`Explorer::follow_terms`]).
    pub(crate) terms: reprisekit::controls::searchterms::SearchTerms,
    /// The whole listing of the place shown while the Search field narrows it in memory
    /// ([`Explorer::renarrow`]); None otherwise, when `items` is the whole listing.
    pub(crate) whole: Option<Read>,
    /// Why the last read of the place shown did not list.
    unread: Option<place::Unread>,
    /// The icons read for `items`, row by row, kept in step by [`Explorer::resort`].
    looks: ReadIcons,
    /// A search still running after [`LIST_WAIT`] ([`Explorer::take_search`]).
    pub(crate) search_job: Option<Job<search::Found>>,
    /// The items renamed over search results, to select once they are searched again.
    pub(crate) renamed: Option<(Vec<PathBuf>, Since)>,
    /// The tool behind a search: [`reprisefs::search::try_run`], or a test's own.
    pub(crate) search_run: search::Runner,
    /// The number of the last search's listing ([`departures::Departures::begin`]).
    search_begun: u64,
    pub explorer_bar: ExplorerBar,
    pub taskpane: TaskPane,
    pub pane_cmds: Vec<Vec<commands::Command>>,
    pub pane_tips: Vec<Vec<Option<String>>>,
    /// The size of the task pane's icons when it was built; 0 before.
    pane_px: i32,
    /// The menu bar's state from when it opened ([`Explorer::fill_bar`]), until it closes.
    bar_state: Option<MenuState>,
    /// The icons the toolbar, address bar, status bar and task pane wear stand-ins for
    /// ([`Explorer::rewear_chrome`]).
    chrome_waits: repriseapp::iconjobs::IconWaits,
    /// The first of [`Explorer::place_icon_names`] the icon theme has, for the main window.
    place_icon: &'static str,
    /// The Favorites menu's folder and server icons, at the menu's icon size.
    favorite_icons: [Option<Canvas>; 2],
    /// The special folders' icons by name, for their Favorites rows.
    special_icons: Vec<(&'static str, Option<Canvas>)>,
    /// New's rows' icons at the menu's icon size, row by row ([`Explorer::wear_new_icons`]).
    new_icons: Vec<Option<Canvas>>,
    pub status: StatusBar,
    pub settings: Settings,
    /// `settings` changed since the last write. A resize or a divider drag delivers a burst of
    /// changes; the file is written at `settings_due`, on losing focus or on closing.
    settings_dirty: bool,
    /// As [`Settings::save`] last wrote it, or as the window read it.
    settings_saved: Arc<Mutex<Settings>>,
    /// When the changes in `settings` are written ([`Explorer::save_settings_due`]).
    settings_due: Option<std::time::Instant>,
    /// The main window's client size at its last unmaximized resize when the user sized it, kept
    /// in 100% px at the next save. `None` while it is at its opening size, held or not, and once
    /// saved: the saved size stands.
    window_px: Option<(i32, i32)>,
    pub popup: Option<Popup>,
    pub focus: Focus,
    /// What the Undo rows undo, None while greyed.
    pub undo: Option<reprisefs::undo::Label>,
    /// The entry the Undo rows name, which they and Ctrl+Z take.
    pub(crate) undo_entry: Option<reprisefs::undo::EntryId>,
    /// What in some window holds Undo off ([`reprisefs::undo::SharedUndo::held`]).
    pub(crate) undo_held: Option<reprisefs::undo::Hold>,
    /// What the Redo rows redo and the entry they name, which they and Ctrl+Y take; None while
    /// greyed.
    pub redo: Option<reprisefs::undo::Label>,
    pub(crate) redo_entry: Option<reprisefs::undo::EntryId>,
    pub undos: reprisefs::undo::SharedUndo,
    /// [`Explorer::edit_undos`]'s thread, and its edits whose results have yet to run.
    undo_edits: reprisexdg::worker::Queue<fileops::UndoEdit>,
    pub(crate) undo_edits_pending: usize,
    /// New's template rows, as the last folder listing read them.
    templates: Vec<reprisefs::templates::Template>,
    /// Where an asked-for paste goes, captured then: the answer arrives an
    /// event later, when the window may have moved somewhere that takes no writes.
    pub paste: Option<fileops::PasteTo>,
    /// The folder or launcher the item menu was opened on, for its Paste.
    pub menu_paste: Option<fileops::PasteTo>,
    /// The Folders tree node the tree menu opened on, or a file key was pressed on: a refill can
    /// move the selection to its parent before the row is picked ([`Explorer::subject_node`]).
    pub node_subject: Option<foldertree::NodeRef>,
    /// The volume at that node as it was noted, which Eject there takes off and no other.
    pub(crate) node_volume: Option<reprisefs::udisks::Volume>,
    /// Where an asked-for text paste goes ([`Explorer::paste_text`]).
    paste_field: Option<rename::PasteField>,
    /// Rename boxes opened so far.
    renames: u64,
    /// Times the Address field went back to the place's text ([`Explorer::reset_address`]).
    address_resets: u64,
    /// The place's text the Address field last went back to ([`Explorer::address_edited`]).
    address_placed: String,
    /// Scanned once; Open, Open With and the chooser read it.
    pub app_index: AppIndex,
    pub open_with_path: Option<PathBuf>,
    /// The mime-apps lists and type tree as last read ([`Explorer::defaults`]), whether a read
    /// landed, and a read of them that has not answered.
    defaults: Arc<reprisefs::props::Defaults>,
    defaults_landed: bool,
    defaults_read: Option<repriseapp::listjob::Job<reprisefs::props::Defaults>>,
    pub send_to: Vec<reprisefs::sendto::SendToRow>,
    /// What the Send To rows are read from, off the loop.
    pub(crate) send: sendreads::SendReads,
    /// The boxes: the one up and those waiting for it ([`Explorer::raise`]).
    pub(crate) dialogs: repriseapp::asks::Queue<Dialog>,
    pub(crate) browse_errors: browse::Errors,
    /// The form the text box up drew last, and that box's number ([`Explorer::box_shown`]).
    box_shown: std::cell::RefCell<(Option<u64>, repriseapp::oneshot::Shown)>,
    /// The wait of the box up, and that box's number ([`Explorer::box_holds_back`]).
    box_arm: (Option<u64>, reprisekit::controls::form::Arm),
    /// The handler running took the box up to answer it, and nothing has taken its place yet
    /// ([`Explorer::take_up`]).
    answered: bool,
    /// The window of the last box taken while `answered`, which a different box raised in its
    /// place does not reuse.
    answered_in: Option<WinId>,
    /// Swaps the box windows [`repriseapp::asks::Queue::turn`] picks ([`Explorer::dialog_win`]).
    flip: bool,
    /// The Properties sheet, in its own modeless window: it and a box can be up at once.
    pub props: Option<Props>,
    /// Recycle Bin Properties, in its own modeless window.
    pub(crate) bin_props: Option<bin_props::BinProps>,
    bin_saves: bin_props::Saves,
    /// Folder Options, in its own modal window.
    pub(crate) folder_opts: Option<folder_opts::FolderOpts>,
    folder_saves: bin_props::Saves,
    /// What `config.toml` asks of every window, read again when the file changes.
    pub(crate) folders: reprisekit::controls::folderopts::Settings,
    config_watch: Option<repriseconf::ConfigWatch>,
    /// The `config.toml` Folder Options and Hidden Items write; None writes nothing (tests).
    pub(crate) config_file: Option<PathBuf>,
    /// A single-click press on this item opens it once the button comes up without a drag.
    pub(crate) click_open: Option<PathBuf>,
    /// The `Node::id` of the tree row under a finger, whose folder opens once it lifts.
    finger_row: Option<u64>,
    /// The `ScrollAcross` and `Scroll` still due from a Ctrl+wheel turn over the view, which
    /// are dropped.
    wheel_eats: (bool, bool),
    /// Ctrl+wheel turned short of a whole notch; a pointer event other than the wheel's drops it.
    wheel_size: reprisekit::pointer::WheelCarry,
    /// A sheet read and waiting for its icons to land before it goes up; for the open sheet read
    /// again after its Apply, that sheet.
    props_due:
        Option<(props_host::SheetRead, repriseapp::iconjobs::IconWaits, Option<dialogs::SheetId>)>,
    /// How many sheets have opened ([`Explorer::next_sheet`]).
    sheets_opened: u64,
    /// Space's preview of the selected item, in its own modeless window.
    pub(crate) preview: Option<preview::Preview>,
    /// The main window's client size at its last draw: the preview's arrows lay the view out by it.
    main_size: (i32, i32),
    /// The message boxes' error and warning icons, each worn once it lands.
    error_icon: Option<icons::IconSlot>,
    warning_icon: Option<icons::IconSlot>,
    /// `children(&self)` has no `Ctx` to borrow a renderer from.
    dialog_text: Rc<TextRenderer>,
    /// The forms theme with the dialog font at the text size, which the boxes draw with and
    /// size their windows by ([`Explorer::follow_forms`]).
    forms: Theme,
    /// For the double click that opens an item, by its path: a listing that lands between the
    /// presses gives the rows other numbers.
    clicks: DoubleClick<PathBuf>,
    rename_press: FieldPress,
    /// For the double click that takes a list row as the default button, keyed by the form item.
    dialog_clicks: DoubleClick<Option<usize>>,
    /// For the double click on a Details column divider that fits the column.
    divider_clicks: DoubleClick<usize>,
    alt_arm: AltArm,
    held_key: HeldKey,
    /// The main window holds the keyboard, so a focused field's caret shows and blinks.
    keyboard: bool,
    /// The main window has held the keyboard once ([`Explorer::keyboard_entered`]).
    entered: bool,
    /// The zip whose password box waits for the window's first hold of the keyboard.
    key_wait: Option<PathBuf>,
    /// The last input was a key, not a pointer press: a dialog opened now shows keyboard cues from the start.
    keyed: bool,
    /// The main window opened from the keyboard or a key came since: its focus rectangles show
    /// ([`reprisekit::cues`]).
    focus_cue: bool,
    /// The held splitter's grab: the press's x less the bar's right edge.
    dragging: Option<i32>,
    /// The preview pane's held divider: the press's x less the divider's.
    pane_drag: Option<i32>,
    /// Glass's preview pane while it shows ([`Explorer::sync_pane`]).
    pub(crate) pane: Option<previewpane::Pane>,
    /// The layout and text size the details and preview panes were last drawn for; a switch of
    /// either draws them afresh.
    panes_drawn: Option<(bool, reprisekit::theme::TextUnits)>,
    /// A marquee drag in the view; its rectangle lives in `sv.marquee`.
    marquee_from: Option<shellview::MarqueeDrag>,
    /// The view's `top` and `left` when thumbnails and columns were last asked for.
    asked_at: Option<(usize, i32)>,
    /// A Details column divider drag: the column, the press position and the column's 100% width then.
    resizing: Option<(usize, i32, i32)>,
    thumb: ThumbDrag,
    tree_thumb: ThumbDrag,
    pub drag: Option<drag::Drag>,
    pub incoming: Option<drag::Incoming>,
    /// Drops waiting for their data, which may come long after, by the folder each landed on.
    pub landed: HashMap<repriseapp::DropId, drag::Landed>,
    pub pending_drop: Option<drag::PendingDrop>,
    /// When the drop menu up opened, asking for the keyboard ([`drag::DROP_MENU_GRACE`]).
    pub(crate) drop_asked: Option<std::time::Instant>,
    /// The pointer left the window and its menu while the drop menu had no keyboard.
    pub(crate) drop_left: bool,
    /// When a drop's put started, until it asks nothing more: a box it raises within
    /// [`dialogs::DROP_RAISE`] asks for the keyboard, which the compositor grants a drop target.
    pub(crate) dropped_at: Option<std::time::Instant>,
    pub(crate) departures: departures::Departures,
    /// What the last drag took from the list, until a key or a press on the window: once it is
    /// gone nothing takes its selection ([`Explorer::hand_on`]).
    pub(crate) dragged: Vec<PathBuf>,
    /// What the drag's files are to each folder it rested on ([`drag::Facts`]).
    pub(crate) drop_facts: Vec<drag::FactsRead>,
    /// The status bar's text for a selected shortcut, read late or still being read.
    pub(crate) link_status: Option<chrome::LinkStatus>,
    pub(crate) put: Option<fileops::Put>,
    /// Puts that finished, kept until their thread returned ([`reprisefs::jobs::PutJob::settled`]):
    /// one that gave up may still land an item ([`fileops::Unsettled`]).
    pub(crate) unsettled: Vec<fileops::Unsettled>,
    pub(crate) put_queue: std::collections::VecDeque<fileops::PendingPut>,
    /// Batches being checked on a listing thread ([`fileops::Checked`]: a folder merge walks the
    /// folder), oldest first.
    pub(crate) clashing: std::collections::VecDeque<fileops::Clashing>,
    /// Removals that ended, kept as `unsettled` is.
    pub(crate) given_up: Vec<removing::Removing>,
    pub(crate) removing: Option<removing::Removing>,
    pub(crate) remove_queue: std::collections::VecDeque<removing::PendingRemoval>,
    /// An Undo, or a Redo when true, asked for while [`Explorer::undo_waits`], which reverses what
    /// the job left on top once it ends.
    pub(crate) waiting_undo: Option<bool>,
    pub(crate) extracting: Option<extracting::Extracting>,
    /// Extractions and compressions asked for while one runs, oldest first.
    pub(crate) extract_queue: std::collections::VecDeque<(extracting::Batch, Since)>,
    /// The whole percent and paused state last put on the task button.
    pub(crate) task_progress: Option<(u32, bool)>,
    /// The reason to hold off log off with, `None` until the first job: before it the portal is
    /// not started for this process ([`Explorer::hold_logout`]).
    pub(crate) logout_held: Option<std::sync::Arc<std::sync::Mutex<Option<String>>>>,
    /// Finished background jobs (deletes, the bin's Empty) waiting for a wake.
    jobs_tx: std::sync::mpsc::Sender<fileops::JobDone>,
    jobs_rx: std::sync::mpsc::Receiver<fileops::JobDone>,
    pub(crate) jobs_pending: usize,
    pub(crate) drive_jobs: Vec<volumes::DriveJob>,
    /// What the status bar says of the AppImage last added to the Start menu, until another item
    /// is selected.
    pub(crate) start_menu_said: Option<(PathBuf, String)>,
    /// [`Explorer::spawn_read_job`]'s reads still out.
    reads: Vec<Job<fileops::JobDone>>,
    /// Actions still out after the listing wait ([`Explorer::act`]).
    pub(crate) acting: Vec<acting::Acting>,
    /// How long an action waits on the file system: [`acting::ACTION_DEADLINE`], shorter in tests.
    pub(crate) action_deadline: std::time::Duration,
    /// Counts the person's keys and presses in the window and the entries a resting pointer picks.
    pub(crate) touches: u64,
    /// While what follows an action that gave up runs: it leaves the selection, the keyboard and
    /// an open sheet as they are.
    pub(crate) late: bool,
    /// Close came while a put or job was out: the program quits at the wake that finds them all done.
    pub(crate) closing: bool,
    /// Started for one job or box from the command line ([`Start::alone`]): the folder window never shows.
    pub(crate) alone: bool,
    /// The window of the box that a running job put up, until another box is raised.
    pub(crate) job_box: Option<WinId>,
    /// Started for the desktop's Delete or Empty Recycle Bin: its boxes ask for the desktop.
    pub(crate) for_desktop: bool,
    /// The thumbnail worker. Every listing bumps the generation, which drops
    /// work for a folder the user has left.
    thumbs: Thumbs,
    /// The replace prompt's two pictures ([`Explorer::look_at`]), made apart from the view's, whose
    /// requests end with each listing. None before the first prompt with one.
    look_thumbs: Option<Thumbs>,
    /// Counts the prompts, so a picture asked for by an earlier one is dropped.
    look_generation: u64,
    generation: u64,
    /// The file whose thumbnail the details pane asked for alone ([`Explorer::sync_details`]).
    selected_thumb: Option<PathBuf>,
    /// The compressed folders' listings, kept while their archives stay unchanged.
    pub(crate) archives: reprisefs::archive::Listings,
    /// The compressed folder shown is a zip that takes files, as its listing read
    /// ([`place::Listed::zip_writes`]).
    pub(crate) zip_writes: bool,
    /// Where the compressed folder shown extracts to, as its listing read it
    /// ([`place::Listed::extract_to`]).
    pub(crate) extract_to: Option<PathBuf>,
    /// How many hidden items the folder shown leaves out ([`place::Listed::hidden`]).
    hidden_count: usize,
    /// The drags out of compressed folders whose copies are coming out or not yet taken.
    pub(crate) drag_copies: Vec<drag::DragCopy>,
    /// The most bytes a drag out of a compressed folder copies out ([`drag::DRAG_MOST`]).
    pub(crate) drag_most: u64,
    /// The copies out of compressed folders the puts read, held until no put runs
    /// ([`Explorer::release_put_holds`]), and whether each came out unwatched.
    pub(crate) put_holds: Vec<(reprisefs::archive::Scratch, bool)>,
    /// The copies a compressed folder's Copy put on the clipboard, held while they are on it and
    /// handed over when the window closes, as the clipboard history may paste them later.
    pub(crate) clip_scratch: extracting::ClipCopies,
    /// Set by the thread of [`Explorer::follow_volumes`] as the mount table changes.
    pub(crate) mounts_moved: Arc<std::sync::atomic::AtomicBool>,
    /// What this window cut, faded while the clipboard holds it. An item of the Recycle Bin has
    /// its record as it was listed: a paste restores only an item still holding that.
    pub(crate) cut_here: HashMap<PathBuf, Option<reprisefs::trash::Trashed>>,
    /// The clipboard held this window's files at the last event.
    own_clip: bool,
    /// What a Delete still looks through, its rows dimmed meanwhile ([`Explorer::dim`]).
    looked_through: HashSet<PathBuf>,
    /// The scale the main window last drew at ([`Explorer::follow_scale`]).
    drawn_scale: i32,
    /// The size the toolbar's icons were last fetched at
    /// ([`reprisekit::controls::toolbar::big_icon`]).
    toolbar_px: i32,
    /// The icon theme the main window last drew from: a new one (a switch, or a reload after
    /// an icon install) fetches the chrome and re-lists.
    drawn_theme: Option<std::sync::Weak<reprisekit::icontheme::IconTheme>>,
    /// The listing's icons, fetched again when the main window draws at a new scale.
    list_icons: ListIcons,
    /// When the wait for the window's reads ends ([`Explorer::waiting_until`]).
    wait_end: Option<std::time::Instant>,
    /// A place still being read after [`LIST_WAIT`]; the listing before stays until it lands
    /// ([`Explorer::take_read`]).
    reading: Option<Reading>,
    /// Reads of places left before they landed, one per key: a visit back joins its read
    /// instead of starting another, so visits to a dead folder hold one listing thread.
    left: Vec<Reading>,
    /// Folders nodes still being read after [`LIST_WAIT`] ([`Explorer::fill_node`]).
    filling: Vec<foldertree::Fill>,
    /// Holds every [`Explorer::read_job`] read until the test drops its write lock; while set, no
    /// read is waited for ([`Explorer::list_wait`]).
    #[cfg(test)]
    pub(crate) held: Option<Arc<std::sync::RwLock<()>>>,
    /// [`Explorer::held`] for the listing reads of the place shown ([`Explorer::spawn_listing`]).
    #[cfg(test)]
    pub(crate) held_listings: Option<Arc<std::sync::RwLock<()>>>,
    /// How often the window waited on a read ([`Explorer::list_wait`]), for a test of an action
    /// that waits on none.
    #[cfg(test)]
    pub(crate) waits: std::cell::Cell<usize>,
    /// Image sizes by path, from the thumbnail worker or a header read
    /// ([`Explorer::read_dims`]). They survive a sort and a refresh and feed the
    /// Tiles detail line, the infotip and the Details pane.
    image_dims: HashMap<PathBuf, (u32, u32)>,
    /// The listed folders' pictures ([`reprisefs::meta::folder_look`]), by folder: Thumbnails
    /// view draws each one's thumbnail on its folder.
    pub(crate) pictures: HashMap<PathBuf, PathBuf>,
    /// [`Explorer::pictures`] the other way: the folders that wear each picture.
    picture_folders: HashMap<PathBuf, Vec<PathBuf>>,
    /// Files sent to [`Explorer::read_dims`]'s job in this listing, each with whether its picture
    /// was to be read.
    dims_asked: HashSet<(PathBuf, bool)>,
    /// The Title typed on Properties' Summary page, of the files asked for ([`Explorer::read_dims`]).
    titles: HashMap<PathBuf, String>,
    /// Sound and video files' details for the details panes ([`Explorer::read_media`]).
    media: mediaprobe::MediaProbes,
    /// Files whose thumbnail arrived without the picture's size in this listing: Tiles, which
    /// asks only for the size, asks for them no more.
    no_size: HashSet<PathBuf>,
    /// The AppImages, as last modified, whose thumbnail landed for their row's icon.
    icons_made: HashSet<(PathBuf, Option<i64>)>,
    /// Typed address text or the command line's place whose folder is still being checked.
    checking: Option<Checking>,
    /// The place shown when its folder went and the check of what is left
    /// ([`Explorer::follow_gone`]), still unanswered.
    going: Option<(Place, Job<live::Gone>)>,
    /// The mount point the shown folder was listed from, None off a drive. An unmount still writing
    /// leaves an empty folder there, which no listing tells from the drive's own.
    on_drive: Option<PathBuf>,
    opening: Vec<Opening>,
    picks: Vec<openmany::Pick>,
    /// Starts waiting on their tokens, in the order asked ([`Explorer::launch`]).
    launches: std::collections::VecDeque<Launch>,
    /// Print on pictures ([`Explorer::print_pictures`]).
    pub(crate) printing: Printing,
    watch: Option<Watch>,
    /// The watch on the Folders tree's expanded folders, made once one is expanded, and the
    /// folders it was last set to ([`Explorer::sync_tree_watch`]).
    tree_watch: Option<reprisefs::subfolderwatch::SubfolderWatch>,
    tree_watched: Vec<PathBuf>,
    /// The bookmarks: the pinned folders, for the task pane's Pinned group and the item menu, and
    /// Favorites; None in tests that read none.
    pub(crate) pins: Option<reprisefs::pins::Pins>,
    /// Lists the place again once a link it listed unfollowed answers, or gvfs metadata (a folder
    /// icon Nautilus sets) changes in it.
    relist: reprisefs::listing::Relist,
    /// Told of another person's home folder that answers after Computer was listed.
    late_homes: Arc<reprisefs::opened::Late>,
    pub hover: Option<Hover>,
    /// The start of the rest that [`Explorer::tip_tick`] last counted as a pick.
    pointed: Option<std::time::Instant>,
    pub tip: Option<Tip>,
    pub folder_tip: Option<(PathBuf, Vec<String>)>,
    pub tip_walk: Option<live::TipWalk>,
    /// The window's tabs; the open one's state is the window's own.
    pub(crate) tabs: reprisekit::controls::doctabs::Tabs<tabs::TabState>,
    pub(crate) tab_press: Option<tabs::TabPress>,
    /// What a drag rests on, and since when ([`drag::TAB_OPENS_AFTER`]).
    pub(crate) resting: Option<(drag::Rest, std::time::Instant)>,
    /// The end the drag rests near, and when its next row scrolls ([`Explorer::edge_tick`]).
    pub(crate) drop_edge: Option<(drag::DropEdge, std::time::Instant)>,
    tab_view: Option<TabView>,
}

impl Explorer {
    fn new(start: Place, alone: bool, ctx: &mut Ctx) -> Explorer {
        let settings = Settings::load();
        let udisks = reprisefs::udisks::Udisks::system();
        let apps = AppIndex::installed(&ctx.wake);
        let mut ex = Explorer::unopened(start.clone(), settings, apps, udisks, ctx);
        ex.follow_volumes(ctx.wake.clone());
        ex.follow_shares(ctx.wake.clone());
        ex.follow_portable(ctx.wake.clone());
        ex.alone = alone;
        ex.first_show(start, ctx);
        ex
    }

    /// The window on `settings`, `app_index` and `udisks` as given, for tests that read nothing of the developer's own.
    #[cfg(test)]
    fn with_settings(
        start: Place,
        settings: Settings,
        app_index: AppIndex,
        udisks: Option<reprisefs::udisks::Udisks>,
        ctx: &mut Ctx,
    ) -> Explorer {
        let mut ex = Explorer::unopened(start.clone(), settings, app_index, udisks, ctx);
        ex.first_show(start, ctx);
        ex
    }

    /// Takes the special folders again once a `user-dirs.dirs` read that missed its wait lands,
    /// and with them whether the place shown is in Music, Videos or Pictures, which brings or takes
    /// its song or picture columns.
    pub(crate) fn land_specials(&mut self) -> bool {
        if self.specials_landed || !place::user_dirs_landed() {
            return false;
        }
        self.specials = place::user_dirs().special_folders();
        self.roots = place::roots();
        self.specials_landed = true;
        self.settings.plays = pane::Plays::of(&self.roots, &self.place);
        self.settings.pictures = pane::is_pictures(&self.roots, &self.place);
        if self.set_columns(&self.place.clone()) {
            self.resort();
        }
        true
    }

    /// Takes the mime globs once a read that missed its wait lands, and lists the place again
    /// to type its items by them: a read in flight is read once more as it lands, and a search
    /// or a closing window is left as it is.
    pub(crate) fn land_globs(&mut self, ctx: &mut Ctx) -> bool {
        if self.globs_landed || !place::globs_landed() {
            return false;
        }
        self.globs_landed = true;
        let read = place::globs();
        if std::sync::Arc::ptr_eq(&read, &self.globs) {
            return false;
        }
        self.globs = read;
        if !self.views() || self.search.asked().is_some() {
            return false;
        }
        match &mut self.reading {
            Some(r) => r.again = true,
            None => {
                let here = self.place.clone();
                let _ = self.keeping_view(ctx, |ex, ctx| ex.show(here, ctx));
            }
        }
        true
    }

    /// The window's state before [`Explorer::first_show`] scans the drives and lists `start`.
    fn unopened(
        start: Place,
        mut settings: Settings,
        app_index: AppIndex,
        udisks: Option<reprisefs::udisks::Udisks>,
        ctx: &mut Ctx,
    ) -> Explorer {
        let (jobs_tx, jobs_rx) = std::sync::mpsc::channel();
        let thumb_setting = repriseconf::current().thumbnail_cache;
        place::wake_on_home_reads(&ctx.wake);
        // Asked before the reads are taken, so a read landing between them is taken again.
        let (specials_landed, globs_landed) = (place::user_dirs_landed(), place::globs_landed());
        let specials = place::user_dirs().special_folders();
        settings.follow_folder(start.sort_key().as_deref());
        let roots = place::roots();
        settings.plays = pane::Plays::of(&roots, &start);
        settings.pictures = pane::is_pictures(&roots, &start);
        let sv = ShellView {
            mode: settings.folder_view(pane::kind_view(&roots, &start)),
            sort: Some(settings.folder_sort()),
            columns: settings.folder_columns(),
            fields: settings.folder_fields(),
            reorder: true,
            ..Default::default()
        };
        Explorer {
            place: start.clone(),
            history: History::new(start.clone()),
            sv,
            note_act: NoteAct::None,
            sv_layout: LayoutCache::default(),
            items: Vec::new(),
            listed_groups: false,
            item_index: HashMap::new(),
            tree: TreeView::new(Vec::new(), Style::Explorer),
            tree_places: Default::default(),
            tree_art: Vec::new(),
            drive_mounts: Vec::new(),
            gvfs_dir: reprisefs::netshare::mounts_dir(),
            drives: Vec::new(),
            spaces: Default::default(),
            // A test's numbers are its own: the host's disks would land at any moment.
            statvfs: if cfg!(test) { |_| None } else { reprisefs::places::statvfs_totals },
            folder_free: Default::default(),
            scanning: None,
            scan_again: false,
            volumes: reprisefs::udisks::Snapshot::default(),
            admin: Default::default(),
            volume_changes: None,
            shares: Default::default(),
            share_changes: None,
            portable: Vec::new(),
            portable_changes: None,
            refollow: false,
            chasing: None,
            connection: None,
            last_server: String::new(),
            udisks,
            relabeling: None,
            rename_balloon: None,
            globs: place::globs(),
            globs_landed,
            roots,
            specials,
            specials_landed,
            bar: menus::menu_bar(&MenuState::default()),
            toolbar: ToolBar { big: true, ..ToolBar::default() },
            cmdbar: chrome::command_bar(),
            cmdbar_acts: Vec::new(),
            address: AddressBar::new(vec![ListItem::new("")], 0, None),
            navrow: {
                let mut row = reprisekit::controls::navrow::NavRow::default();
                row.crumbs.drops = true;
                row
            },
            crumb_drop: None,
            crumb_places: Vec::new(),
            search_crumb: None,
            details: Default::default(),
            details_wait: false,
            shell_on: false,
            shell_min_w: 0,
            menu_min_w: 0,
            address_job: Default::default(),
            address_places: Vec::new(),
            address_rows_for: None,
            crumb_menu: None,
            search: search::Search::default(),
            opened_to_search: false,
            folder_mode: None,
            narrow: search::Narrow::default(),
            terms: reprisekit::controls::searchterms::SearchTerms::new(search::term_keys()),
            whole: None,
            unread: None,
            looks: ReadIcons::default(),
            search_job: None,
            renamed: None,
            search_run: reprisefs::search::try_run,
            search_begun: 0,
            explorer_bar: ExplorerBar {
                title: tr!("folders"),
                width: settings.bar_width,
                hot_close: false,
                greyed: false,
            },
            taskpane: TaskPane::default(),
            pane_cmds: Vec::new(),
            pane_tips: Vec::new(),
            pane_px: 0,
            bar_state: None,
            chrome_waits: Default::default(),
            place_icon: Place::Computer.icon_name(),
            favorite_icons: [None, None],
            special_icons: Vec::new(),
            new_icons: Vec::new(),
            status: StatusBar { panels: Vec::new(), grip: true, slider: None },
            settings_saved: Arc::new(Mutex::new(settings.clone())),
            settings,
            settings_dirty: false,
            settings_due: None,
            window_px: None,
            popup: None,
            focus: Focus::View,
            undo: None,
            undo_entry: None,
            undo_held: None,
            redo: None,
            redo_entry: None,
            undos: match cfg!(test) {
                true => reprisefs::undo::SharedUndo::default(),
                false => reprisefs::undo::SharedUndo::session(),
            },
            undo_edits: reprisexdg::worker::Queue::new(
                "reprise-explorer-undo",
                |edit: fileops::UndoEdit| edit(),
            ),
            undo_edits_pending: 0,
            templates: Vec::new(),
            paste: None,
            menu_paste: None,
            node_subject: None,
            node_volume: None,
            paste_field: None,
            renames: 0,
            address_resets: 0,
            address_placed: String::new(),
            app_index,
            open_with_path: None,
            defaults: Default::default(),
            defaults_landed: false,
            defaults_read: None,
            send_to: Vec::new(),
            send: sendreads::SendReads::default(),
            dialogs: Default::default(),
            browse_errors: browse::Errors::new(WinId::named("browse error")),
            box_shown: Default::default(),
            box_arm: Default::default(),
            answered: false,
            answered_in: None,
            flip: false,
            props: None,
            bin_props: None,
            bin_saves: Default::default(),
            folder_opts: None,
            folder_saves: Default::default(),
            folders: settings::folders(&repriseconf::current()),
            config_watch: (!cfg!(test)).then(|| repriseconf::watch(ctx.wake.waking())).flatten(),
            click_open: None,
            finger_row: None,
            wheel_eats: (false, false),
            wheel_size: Default::default(),
            config_file: (!cfg!(test)).then(repriseconf::config_path),
            props_due: None,
            sheets_opened: 0,
            preview: None,
            main_size: ctx.size,
            error_icon: None,
            warning_icon: None,
            dialog_text: ctx.text.clone(),
            forms: Theme::default(),
            clicks: DoubleClick::default(),
            rename_press: FieldPress::default(),
            dialog_clicks: DoubleClick::default(),
            divider_clicks: DoubleClick::default(),
            alt_arm: AltArm::default(),
            held_key: HeldKey::default(),
            keyboard: false,
            entered: false,
            drop_asked: None,
            drop_left: false,
            key_wait: None,
            keyed: false,
            focus_cue: false,
            dragging: None,
            pane_drag: None,
            pane: None,
            panes_drawn: None,
            marquee_from: None,
            asked_at: None,
            resizing: None,
            thumb: ThumbDrag::default(),
            tree_thumb: ThumbDrag::default(),
            drag: None,
            incoming: None,
            landed: HashMap::new(),
            pending_drop: None,
            dropped_at: None,
            dragged: Vec::new(),
            drop_facts: Vec::new(),
            link_status: None,
            put: None,
            unsettled: Vec::new(),
            given_up: Vec::new(),
            put_queue: std::collections::VecDeque::new(),
            clashing: std::collections::VecDeque::new(),
            removing: None,
            remove_queue: std::collections::VecDeque::new(),
            waiting_undo: None,
            extracting: None,
            extract_queue: std::collections::VecDeque::new(),
            task_progress: None,
            logout_held: None,
            jobs_tx,
            jobs_rx,
            jobs_pending: 0,
            drive_jobs: Vec::new(),
            start_menu_said: None,
            reads: Vec::new(),
            acting: Vec::new(),
            action_deadline: acting::ACTION_DEADLINE,
            touches: 0,
            late: false,
            closing: false,
            wait_end: None,
            alone: false,
            job_box: None,
            for_desktop: false,
            thumbs: Thumbs::with_setting(thumb_setting, ctx.wake.clone()),
            look_thumbs: None,
            look_generation: 0,
            generation: 0,
            selected_thumb: None,
            archives: Default::default(),
            zip_writes: false,
            extract_to: None,
            hidden_count: 0,
            drag_copies: Vec::new(),
            drag_most: drag::DRAG_MOST,
            put_holds: Vec::new(),
            clip_scratch: Default::default(),
            mounts_moved: Default::default(),
            cut_here: HashMap::new(),
            own_clip: false,
            looked_through: HashSet::new(),
            departures: Default::default(),
            drawn_scale: 0,
            toolbar_px: 0,
            drawn_theme: None,
            list_icons: ListIcons::default(),
            reading: None,
            left: Vec::new(),
            filling: Vec::new(),
            #[cfg(test)]
            held: None,
            #[cfg(test)]
            held_listings: None,
            #[cfg(test)]
            #[cfg(test)]
            waits: Default::default(),
            image_dims: HashMap::new(),
            pictures: HashMap::new(),
            picture_folders: HashMap::new(),
            dims_asked: HashSet::new(),
            titles: HashMap::new(),
            media: mediaprobe::MediaProbes::new(thumb_setting.enabled),
            no_size: HashSet::new(),
            icons_made: HashSet::new(),
            checking: None,
            going: None,
            on_drive: None,
            opening: Vec::new(),
            picks: Vec::new(),
            launches: Default::default(),
            printing: Printing::new(&tr!("explorer")),
            pins: (!cfg!(test)).then(|| reprisefs::pins::Pins::start(ctx.wake.waking())),
            watch: match Watch::new(ctx.wake.waking()) {
                Ok(w) => Some(w),
                Err(e) => {
                    log::warn!("no folder watch: {e}");
                    None
                }
            },
            tree_watch: None,
            tree_watched: Vec::new(),
            relist: reprisefs::listing::Relist::new(ctx.wake.waking()),
            late_homes: reprisefs::opened::Late::new(ctx.wake.waking()),
            hover: None,
            pointed: None,
            tip: None,
            folder_tip: None,
            tip_walk: None,
            tabs: {
                let mut tabs = reprisekit::controls::doctabs::Tabs::new();
                tabs.strip.adder_menu = false;
                let label = start.title();
                tabs.open(tabs::TabState::at(start, shellview::Mode::Details, None), label);
                tabs
            },
            tab_press: None,
            resting: None,
            drop_edge: None,
            tab_view: None,
        }
    }

    /// Builds the chrome and lists `start`. The drives are scanned first, on a listing thread
    /// ([`Explorer::scan_drives`]): the address drop and a start under a drive need them.
    fn first_show(&mut self, start: Place, ctx: &mut Ctx) {
        self.follow_forms(ctx);
        self.follow_look(ctx);
        self.scan_drives(ctx);
        self.build_toolbar(ctx);
        self.build_address(ctx, false);
        self.build_tree(ctx);
        self.sync_bar();
        self.show(start, ctx);
    }

    /// The keyboard leaves a task pane folded away by a narrow window for the view.
    fn leave_folded_pane(&mut self, ctx: &Ctx) {
        if self.focus == Focus::Tasks && self.layout(ctx).tasks.is_none() {
            self.focus = Focus::View;
        }
    }

    /// The keyboard cannot be left in a tree that is gone.
    pub fn sync_bar(&mut self) {
        let gone = match self.focus {
            Focus::Tree if self.shell_on => !self.settings.nav_pane,
            Focus::Tree => !self.settings.folders,
            Focus::Tasks => self.settings.folders,
            Focus::Commands => !self.shell_on,
            _ => false,
        };
        if gone {
            self.focus = Focus::View;
        }
    }

    fn strip_h(&self, ctx: &Ctx) -> i32 {
        match self.tabs.list.len() {
            0 | 1 => 0,
            _ => reprisekit::controls::tabstrip::doc_height(ctx.theme.text),
        }
    }

    /// The shell layout's rects, under a look that takes it ([`window::is_shell`]).
    pub fn shell_layout(&self, ctx: &Ctx) -> Option<window::ShellLayout> {
        window::is_shell(&ctx.theme).then(|| {
            let cm = ctx.theme.controls();
            let active = self.bar.stands();
            let strip = self.strip_h(ctx);
            window::shell_layout(ctx.size, &self.settings, active, strip, &cm)
        })
    }

    /// The menu bar shows: always under the rebar layout, under the shell layout while Alt or
    /// the Layout setting shows it.
    pub fn bar_shown(&self, ctx: &Ctx) -> bool {
        self.shell_layout(ctx).is_none_or(|sl| sl.menu.is_some())
    }

    /// A menu goes with what it opened on: its rows act on the selection, by then another or none.
    pub(crate) fn close_menus(&mut self) {
        self.popup = None;
        self.bar.close();
    }

    /// A new look: one that swaps the layout closes every menu and list and takes the edit out
    /// of the fields, so nothing from the old layout's rects stays up, and puts the keyboard in
    /// the view.
    pub(crate) fn follow_look(&mut self, ctx: &Ctx) {
        let shell = window::is_shell(&ctx.theme);
        self.shell_min_w = reprisekit::controls::navrow::min_width(&ctx.theme.controls());
        self.bar.banded = !shell;
        if !shell {
            let px = ctx.theme.fonts.size_px;
            let cm = self.forms.controls();
            self.menu_min_w = window::menu_min_w(&self.settings, &self.bar, &ctx.text, px, &cm);
        }
        if shell == self.shell_on {
            return;
        }
        self.shell_on = shell;
        self.close_menus();
        self.close_drop_menu();
        self.address.combo.close_completion();
        self.address.combo.open = None;
        self.navrow.crumbs.cancel_edit();
        self.navrow.crumbs.menu_closed();
        self.navrow.buttons.menu_closed();
        self.navrow.buttons.pressed = None;
        self.focus = Focus::View;
    }

    /// The nav row's held states follow the window's: the recent places drop is up while its menu
    /// is, and the address is edited while it holds the keyboard.
    pub(crate) fn sync_nav_row(&mut self) {
        if self.popup.is_none() {
            self.navrow.buttons.menu_closed();
            self.navrow.crumbs.menu_closed();
        }
        match (self.focus == Focus::Address, self.navrow.crumbs.editing()) {
            (true, false) => self.navrow.crumbs.start_edit(),
            (false, true) => {
                self.navrow.crumbs.focus_lost();
            }
            _ => {}
        }
    }

    pub fn layout(&self, ctx: &Ctx) -> window::Layout {
        if let Some(sl) = self.shell_layout(ctx) {
            return sl.common;
        }
        let strip = self.strip_h(ctx);
        window::layout(
            ctx.size,
            &self.settings,
            self.explorer_bar.width,
            statusbar::height(&ctx.theme.controls()),
            strip,
            &ctx.theme.controls(),
        )
    }

    /// Rebuilt only when the view's geometry, the look's control sizes or List's names changed.
    pub fn view_layout(&self, frame: Rect, ctx: &Ctx) -> Rc<shellview::Layout> {
        let px = ctx.theme.fonts.size_px;
        self.sv_layout.measure(&self.sv, &ctx.text, px);
        self.sv_layout.get(&self.sv, frame, &ctx.theme.controls())
    }

    pub fn bar_layout(&self, ctx: &Ctx) -> menubar::Layout {
        let menu = self.layout(ctx).menu;
        let mut lay = self
            .bar
            .layout(&ctx.text, ctx.theme.fonts.size_px, menu, &ctx.theme.controls())
            .reaching(ctx.menu_within());
        // The shell layout's bar strip fills its row, line and all.
        if window::is_shell(&ctx.theme) {
            lay.bar.height = menu.height;
        }
        lay
    }

    /// The column each of Arrange Icons By's rows sorts, wherever a drag has moved it, None for
    /// a folder's (or its search's) hidden column; empty for another listing without each row's
    /// column. A Music or Videos folder's rows end in its [`Settings::sort_songs`], a picture
    /// folder's in its [`settings::PICTURE_FIELDS`].
    fn sort_cols(&self) -> Vec<Option<usize>> {
        let mut rows = match self.place == Place::RecycleBin {
            true => shellview::bin_fields(),
            false => [&shellview::details_fields()[..], &self.settings.sort_songs()].concat(),
        };
        if self.offers_picture_columns() {
            rows.extend(settings::PICTURE_FIELDS);
        }
        let at = |f: &shellview::Field| self.sv.fields.iter().position(|g| g == f);
        let cols: Vec<Option<usize>> = rows.iter().map(at).collect();
        let folder = self.folder_columns() || self.search.shown().is_some();
        match folder || cols.iter().all(Option::is_some) {
            true => cols,
            false => Vec::new(),
        }
    }

    fn offers_picture_columns(&self) -> bool {
        self.place != Place::RecycleBin && self.settings.pictures
    }

    fn menu_state(&self) -> MenuState {
        let single = self.sv.selection.single();
        MenuState {
            sort_photos_here: self.offers_sort_photos_here(),
            sort_files_here: self.offers_sort_files_here(),
            mode: self.sv.mode,
            sort: (self.sv.sort).unwrap_or_else(|| self.settings.folder_sort()),
            sort_cols: self.sort_cols(),
            songs: self.settings.sort_songs(),
            pictures: self.offers_picture_columns(),
            groups: match self.listed_groups {
                true => (true, false),
                false => (self.shows_groups(), true),
            },
            selection: self.sv.selection.len(),
            shell_rows: (self.sv.selection.set.iter())
                .filter(|&&i| self.shell_row(i).is_some())
                .count(),
            sheetless: self.sheetless(),
            no_copy: self.picked().any(|(_, it)| !place::on_disk(it)),
            no_usage: self.selected_folder().is_some()
                && self.selected_target().is_none_or(|t| t.is_server()),
            can_paste: repriseapp::clipboard().files,
            can_paste_image: repriseapp::clipboard().image,
            can_undo: self.undo,
            can_redo: self.redo,
            folders: self.settings.folders,
            status_bar: self.settings.status_bar,
            layout: [
                self.settings.menu_bar,
                self.settings.details_pane,
                self.settings.preview_pane,
                self.settings.nav_pane,
            ],
            shell: self.shell_on,
            hidden: self.folders.show_hidden,
            toolbars: [self.settings.toolbars, self.settings.address_bar, false],
            read_only: self.place.read_only(),
            bin: (self.place == Place::RecycleBin).then_some(self.items.len()),
            can_back: self.can_back(),
            can_forward: self.history.can_forward(),
            archive: matches!(self.place, Place::Archive(..)),
            extract_entries: self.extract_entries_label(),
            customize: !self.place.read_only()
                && (self.place.path()).is_some_and(|p| !self.drive_mounts.contains(&p)),
            local_paths: self.selected_local().is_some(),
            facts: Facts::new(Kind::File),
            paste_into_zip: false,
            choose_details: self.folder_columns(),
            into_zip: self.zip_view().is_some(),
            relabel: (self.sv.selection.single()).is_some_and(|i| self.relabel_target(i).is_some()),
            eject: single.is_some_and(|i| self.ejectable(i) || self.share_selected(i)),
            share: single.is_some_and(|i| self.share_selected(i)),
            can_connect: self.shares.gio,
            templates: self.templates.clone(),
            can_add_favorite: self.favorite_dir().is_some(),
            favorites: favorites::menu_rows(&self.favorites(), &self.specials),
            favorite_icons: self.favorite_icons.clone(),
            special_icons: self.special_icons.clone(),
            new_icons: self.new_icons.clone(),
            item: None,
            node: None,
        }
    }

    /// [`Explorer::menu_state`] for the menu bar and Organize, whose file rows act on the focused
    /// node while the Folders tree has the keyboard.
    pub(crate) fn bar_menu_state(&self) -> MenuState {
        let state = self.menu_state();
        if self.focus != Focus::Tree {
            return state;
        }
        let path = self.tree.selected.clone().unwrap_or_default();
        let on_view = !self.tree_off_view();
        MenuState {
            selection: 0,
            shell_rows: 0,
            sheetless: false,
            relabel: false,
            eject: false,
            can_paste: state.can_paste && on_view,
            can_paste_image: state.can_paste_image && on_view,
            node: Some(menus::NodeRows {
                folder: self.folder_at(&path).is_some(),
                renames: self.node_renames(&path),
                sheet: self.place_of(&path).is_some_and(|p| {
                    p == Place::RecycleBin || self.drive_node(&p).is_some() || p.path().is_some()
                }),
                on_view,
            }),
            ..state
        }
    }

    /// Whether [`Explorer::properties`] has no sheet for the selection: Desktop rows, several or
    /// one whose place has none, several items of a place with no combined sheet
    /// ([`Explorer::no_set_sheet`]), and rows with nothing on disk but an unmounted drive's.
    fn sheetless(&self) -> bool {
        if self.no_set_sheet() {
            return true;
        }
        let row = self.sv.selection.single().and_then(|i| self.shell_row(i));
        !self.sv.selection.is_empty()
            && !self.picked().any(|(_, it)| place::on_disk(it))
            && !row.is_some_and(|p| menus::row_has_sheet(&p))
            && self.selected_unmounted().is_none()
    }

    /// The pinned folders as last read.
    pub(crate) fn pinned(&self) -> std::sync::Arc<Vec<reprisefs::pins::Pin>> {
        self.pins.as_ref().map(|p| p.current()).unwrap_or_default()
    }

    /// Pins `dir` to the places bar, or unpins it, on the pins thread that writes Favorites too, so
    /// neither edit undoes the other; a failure comes back as Favorites' does. A share is pinned
    /// under the name its title shows.
    pub(crate) fn set_pinned(&mut self, dir: impl Into<reprisefs::pins::Target>, pin: bool) {
        let target = dir.into();
        let share = (self.shares.shares.iter())
            .find(|s| target.leads_to(&(&s.path).into()))
            .map(|s| s.name.clone());
        self.edit_favorites(move |b| match (pin, share) {
            (false, _) => b.unpin(&target),
            (true, Some(name)) => !b.has(&target) && b.add(&target, &name),
            (true, None) => b.pin(&target),
        });
    }

    /// Writes changed settings [`SETTINGS_SAVE_AFTER`] after the first change since the last
    /// write, so a killed process keeps them and a divider drag writes about once a second. The
    /// first change asks for a wake at that time.
    pub(crate) fn save_settings_due(&mut self, now: std::time::Instant, ctx: &Ctx) {
        match self.settings_due {
            _ if !self.settings_dirty => self.settings_due = None,
            Some(due) if now >= due => self.flush_settings(ctx),
            Some(_) => {}
            None => {
                self.settings_due = Some(now + SETTINGS_SAVE_AFTER);
                ctx.wake.wake_after(SETTINGS_SAVE_AFTER);
            }
        }
    }

    /// Queues the write of the changed settings ([`Settings::save`]) and waits for it off the loop,
    /// 30 s at most, which holds a close. While an earlier write is out past its wait it waits for
    /// none, and [`Explorer::close`] waits on the newest. A write that failed leaves its keys for
    /// the next write to carry.
    pub(crate) fn flush_settings(&mut self, ctx: &Ctx) {
        self.settings_due = None;
        if std::mem::take(&mut self.settings_dirty) {
            if let Some(px) = self.window_px.take() {
                self.settings.keep_window(px, self.forms.text);
            }
            let written = self.settings.save(&self.settings_saved);
            let wait = match settings::writes_stuck() {
                true => std::time::Duration::ZERO,
                false => repriseapp::CLOSE_WAIT,
            };
            self.spawn_job(ctx, move || {
                let _ = written.wait(wait);
                Box::new(|_: &mut Explorer, _: &mut Ctx| Reply::none())
            });
        }
    }

    fn sync_menus(&mut self) {
        if self.bar.open.is_some() {
            return;
        }
        self.bar_state = None;
        self.sync_undo();
        let fresh = menus::menu_bar(&self.bar_menu_state());
        self.bar.titles = fresh.titles;
        self.bar.menus = fresh.menus;
    }

    /// The menu bar about to open: File takes the selection's own rows, with Open With and Send
    /// To read now, as the item menu reads them when it opens. Kept until the bar closes, for
    /// [`Explorer::bar_command`]. With the Folders tree focused the rows are its node's.
    pub(crate) fn fill_bar(&mut self, ctx: &mut Ctx) {
        if self.bar.open.is_some() || self.bar_state.is_some() {
            return;
        }
        if self.focus == Focus::Tree {
            self.note_node_subject();
            return;
        }
        let sel = &self.sv.selection;
        let at =
            (sel.focus.filter(|f| sel.set.contains(f))).or_else(|| sel.set.iter().min().copied());
        let listed = |i: &usize| *i < self.items.len() && self.shell_row(*i).is_none();
        let Some(i) = at.filter(listed) else {
            return;
        };
        if matches!(self.place, Place::RecycleBin | Place::Archive(..)) {
            return;
        }
        // The bar's open menu is laid out as it opens: an icon still decoding shows next time.
        let state = self.item_menu_state(i, &mut Default::default(), ctx);
        let fresh = menus::menu_bar(&state);
        self.bar.menus = fresh.menus;
        self.bar_state = Some(state);
    }

    /// The command of the menu bar's row `path` under title `title`, from the menus it opened with.
    pub(crate) fn bar_command(&self, title: usize, path: &[usize]) -> commands::Command {
        match &self.bar_state {
            Some(state) => menus::command_for(title, path, state),
            None => menus::command_for(title, path, &self.bar_menu_state()),
        }
    }

    /// The unmounted volume whose device `place` is, or the phone or camera not mounted that
    /// `place` is: what such a drive's Folders node stands for.
    pub(crate) fn unmounted_at(&self, place: &Place) -> Option<Unmounted> {
        match place {
            Place::Folder(dir) => (self.volumes.unmounted().into_iter())
                .find(|v| Path::new(&v.device) == dir)
                .map(|v| Unmounted::Volume(Box::new(v.clone()))),
            Place::Device { uri, .. } => {
                (self.device(uri)).filter(|d| d.mount.is_none()).map(Unmounted::Device)
            }
            _ => None,
        }
    }

    /// The phone or camera at gio address `uri`, mounted or not.
    fn device(&self, uri: &str) -> Option<reprisefs::portable::Device> {
        (reprisefs::portable::with_mounts(&self.portable, &self.shares.shares).into_iter())
            .find(|d| d.uri == uri)
    }

    /// The view the folder shown keeps: its own while search results show in theirs.
    pub(crate) fn own_mode(&self) -> shellview::Mode {
        self.folder_mode.unwrap_or(self.sv.mode)
    }

    /// Details' columns for the Recycle Bin (with Original Location and Date
    /// Deleted) or for a folder (the user's order and widths), switched only when the kind
    /// of listing changes, which returns `true` and drops a held title; a column moved by a drag
    /// stays until then. The bin keeps the mode and sorts by name without touching the saved sort.
    fn set_columns(&mut self, place: &Place) -> bool {
        let bin = *place == Place::RecycleBin;
        let computer = *place == Place::Computer;
        let searched = self.search.shown().is_some();
        let want = if bin {
            shellview::bin_fields()
        } else if computer {
            shellview::computer_fields()
        } else if searched {
            let mut fields = self.settings.folder_fields();
            fields.insert(1, shellview::Field::Folder);
            fields
        } else {
            self.settings.folder_fields()
        };
        if settings::same_fields(&self.sv.fields, &want) {
            return false;
        }
        shellview::cancel_move(&mut self.sv);
        if bin {
            self.sv.columns = shellview::bin_columns();
            self.sv.sort = Some((0, true));
        } else if computer {
            self.sv.columns = shellview::columns(&want);
            self.sv.sort = Some((0, true));
        } else if searched {
            self.sv.columns = shellview::columns(&want);
            let field = self.settings.sort_field();
            let col = want.iter().position(|f| Some(*f) == field).unwrap_or(0);
            self.sv.sort = Some((col, self.settings.sort.1));
        } else {
            self.sv.columns = self.settings.folder_columns();
            self.sv.sort = Some(self.settings.folder_sort());
        }
        self.sv.fields = want;
        true
    }

    /// Column widths, their order, which show and the sort are saved only for a folder's own
    /// columns, never the bin's or a search's.
    pub(crate) fn folder_columns(&self) -> bool {
        settings::same_fields(&self.sv.fields, &self.settings.folder_fields())
    }

    /// A Details title dragged to move column `from` to `to`; a folder keeps the order.
    pub(crate) fn move_column(&mut self, from: usize, to: usize) {
        let folder = self.folder_columns();
        shellview::move_column(&mut self.sv, from, to);
        if folder {
            self.settings.keep_order(&self.sv.fields);
            self.settings_dirty = true;
        }
    }

    /// The header menu's rows: a folder's every column in its order, each but Name showing or
    /// hiding; any other listing's columns, fixed.
    pub(crate) fn header_rows(&self) -> Vec<repriseapp::headermenu::HeaderRow<Field>> {
        let row = |title: String, shown, toggles| repriseapp::headermenu::HeaderRow {
            title,
            shown,
            toggles,
        };
        if !self.folder_columns() {
            return (self.sv.columns.iter()).map(|c| row(c.title.clone(), true, None)).collect();
        }
        let order = self.settings.folder_order();
        (shellview::columns(&order).into_iter().zip(order))
            .map(|(c, f)| {
                row(c.title, !self.settings.is_hidden(f), (f != Field::Name).then_some(f))
            })
            .collect()
    }

    /// Shows or hides a folder's Details column `field`, one the folder offers; Name stays. True
    /// when it changed.
    pub(crate) fn toggle_column(&mut self, field: Field) -> bool {
        let offered = self.settings.folder_order().contains(&field);
        if field == Field::Name || !offered || !self.folder_columns() {
            return false;
        }
        let hide = !self.settings.is_hidden(field);
        self.settings.set_hidden(field, hide);
        self.relay_folder_columns(&[]);
        true
    }

    /// Lays a folder's Details out again from the settings after its shown columns or their
    /// order changed: a column in `widths` takes that width, any other still shown keeps its
    /// own, and the sort follows its column.
    pub(crate) fn relay_folder_columns(&mut self, widths: &[(Field, i32)]) {
        let now: Vec<(Field, i32)> =
            (self.sv.fields.iter().copied()).zip(self.sv.columns.iter().map(|c| c.width)).collect();
        let fields = self.settings.folder_fields();
        let mut cols = self.settings.folder_columns();
        for (c, f) in cols.iter_mut().zip(&fields) {
            let width = |of: &[(Field, i32)]| of.iter().find(|(g, _)| g == f).map(|&(_, w)| w);
            if let Some(w) = width(widths).or_else(|| width(&now)) {
                c.width = w.max(reprisekit::controls::listview::MIN_COL_W);
            }
        }
        shellview::cancel_move(&mut self.sv);
        self.sv.columns = cols;
        self.sv.fields = fields;
        self.sv.sort = Some(self.settings.folder_sort());
        if !widths.is_empty() {
            (self.settings).keep_widths(&self.sv.fields, &self.sv.columns);
        }
        self.settings_dirty = true;
        self.resort();
    }

    /// A newly opened listing's Name starts at its saved width and grows to its longest name
    /// where the window has the room.
    fn fit_name(&mut self, ctx: &Ctx) {
        let default = Field::Name.column().width;
        let base = match self.folder_columns() {
            true => self.settings.width(Field::Name).unwrap_or(default),
            false => default,
        };
        let frame = self.layout(ctx).view;
        let (cm, px) = (ctx.theme.controls(), ctx.theme.fonts.size_px);
        shellview::fit_name(&mut self.sv, base, frame, &cm, &ctx.text, px);
    }

    /// Fits Details' column `col` to its title and cells, keeping the width for a folder's own
    /// columns.
    pub(crate) fn fit_column(&mut self, col: usize, ctx: &Ctx) -> bool {
        let (p, px, u) = (ctx.theme.paint(), ctx.theme.fonts.size_px, ctx.theme.controls().text);
        if !shellview::fit_column(&mut self.sv, col, &ctx.text, &p, px, u) {
            return false;
        }
        if self.folder_columns() {
            (self.settings).keep_widths(&self.sv.fields, &self.sv.columns);
            self.settings_dirty = true;
        }
        true
    }

    /// False when the scan lands later ([`Explorer::take_drives`]): it stats every mount on a
    /// listing thread, and a dead one does not answer.
    pub(crate) fn scan_drives(&mut self, ctx: &mut Ctx) -> bool {
        self.scan_again = self.scanning.is_some();
        if self.scan_again {
            return false;
        }
        self.bin_drives_changed(ctx);
        match self.read_job(ctx, reprisefs::places::drives) {
            Ok(drives) => {
                self.drives_read(drives, ctx);
                true
            }
            Err(job) => {
                self.scanning = Some(job);
                false
            }
        }
    }

    fn drives_read(&mut self, drives: Vec<reprisefs::places::Drive>, ctx: &mut Ctx) {
        let before = std::mem::take(&mut self.drive_mounts);
        self.drives = drives;
        self.drive_mounts = place::drive_mounts(&self.drives, &self.shares.shares);
        self.mark_volumes();
        if self.drive_mounts != before {
            _ = self.rewalk(&before);
            self.refill_tree_node(&Place::Computer, ctx);
        }
        self.build_address(ctx, true);
        self.wear_tab_icons(ctx);
    }

    /// The place's own mount arrived with this scan (a drive opened as it mounted), so the Folders
    /// tree walked to it through Local Disk: that walk folds up where it leaves the new one, and
    /// the tree follows the drive under Computer once Computer lists it. `true` when it did.
    pub(crate) fn rewalk(&mut self, before: &[PathBuf]) -> bool {
        let new = self.place.chain_in(&self.drive_mounts);
        let arrived = (new.get(2).and_then(Place::path))
            .is_some_and(|m| !before.contains(&m) && self.drive_mounts.contains(&m));
        if !arrived {
            return false;
        }
        let old = self.place.chain_in(before);
        if let Some(off) = (0..old.len()).find(|&k| new.get(k) != Some(&old[k]))
            && let Some(path) =
                foldertree::path_of(&self.tree, &self.tree_places, &old[off], before)
            && let Some(node) = self.tree.node_mut(&path)
        {
            node.expanded = false;
            if self.tree.selected.as_ref().is_some_and(|s| s.starts_with(&path)) {
                self.tree.selected = Some(path);
            }
        }
        self.refollow = true;
        true
    }

    /// Takes a drive scan ([`Explorer::scan_drives`]) that answered late; Computer re-lists on it.
    pub(crate) fn take_drives(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let drives = self.scanning.as_ref()?.take()?;
        self.scanning = None;
        self.drives_read(drives, ctx);
        if self.scan_again {
            self.scan_drives(ctx);
        }
        if self.place == Place::Computer {
            return Some(self.refresh(ctx));
        }
        Some(self.relist_links(ctx))
    }

    /// Lists the place again after the mounts changed when it shows a link, whose target may lie
    /// on a drive mounted or gone since. A search's results wait as for any change.
    pub(crate) fn relist_links(&mut self, ctx: &mut Ctx) -> Reply {
        if self.items.iter().any(|it| it.is_link) && !self.search.hold_change() {
            return self.refresh(ctx);
        }
        Reply::redraw()
    }

    /// [`Explorer::shown_name`] with its control characters marked. A rename box keeps them.
    pub(crate) fn row_name(&self, it: &Item) -> String {
        reprisekit::controls::iconview::label_text(&self.shown_name(it))
    }

    /// The name `it` shows under: its [`Item::label`], a file's known extension hidden when
    /// `[folders] hide_extensions` asks ([`reprisefs::names::label_for`]).
    pub(crate) fn shown_name(&self, it: &Item) -> String {
        if it.is_dir || it.shortcut.is_some() {
            return it.label().to_string();
        }
        let shown = reprisefs::names::Extensions::hidden(self.folders.hide_extensions);
        reprisefs::names::label_for(it.label(), &self.globs, shown)
    }

    /// Re-order by the current sort column. Every mode shows the same order, so
    /// this runs on every listing and header click. A grouped listing sorts
    /// within each group; Show in Groups heads the items by the sort column
    /// ([`groups::grouped`]). The selection is kept by path, and a rename box moves with its item.
    pub fn resort(&mut self) {
        if !self.listed_groups {
            self.sv.groups.clear();
        }
        let Some((col, asc)) = self.sv.sort else {
            self.index_items();
            return;
        };
        let (chosen, focused) = (self.selection_paths(), self.kept_focus());
        let anchor =
            (self.sv.selection.anchor).and_then(|i| self.items.get(i)).map(|it| it.path.clone());
        let field = self.sv.fields.get(col).copied().unwrap_or(Field::Name);
        let shown = self.shows_groups().then(|| {
            let ages = groups::Ages::now();
            groups::grouped(&self.items, field, asc, &self.spaces, &self.media, &ages)
        });
        let (order, heads) = match shown.flatten() {
            Some((order, heads)) => (order, heads),
            None => {
                let firsts: Vec<usize> = self.sv.groups.iter().map(|g| g.first).collect();
                let order =
                    sort_order_grouped(&self.items, &firsts, field, asc, &self.spaces, &self.media);
                (order, Vec::new())
            }
        };
        permute(&mut self.items, &order);
        permute(&mut self.sv.entries, &order);
        self.sv.names_changed();
        self.sv.hot = None;
        if self.looks.own.len() == order.len() {
            permute(&mut self.looks.own, &order);
            permute(&mut self.looks.pictures, &order);
        }
        if let Some((i, _)) = self.sv.edit.as_mut()
            && let Some(j) = order.iter().position(|&o| o == *i)
        {
            *i = j;
        }
        if self.marquee_from.is_some() || self.drag.is_some() {
            let mut now = vec![None; order.len()];
            for (j, &i) in order.iter().enumerate() {
                now[i] = Some(j);
            }
            self.renumber_held(&now);
        }
        if !heads.is_empty() {
            self.sv.groups =
                (heads.into_iter()).map(|(title, first)| Group { title, first }).collect();
        }
        self.index_items();
        self.reselect(&chosen, focused);
        if let Some(i) = anchor.and_then(|p| self.index_of(&p)) {
            self.sv.selection.anchor = Some(i);
        }
    }

    /// Keeps the sort, Show in Groups and view as the folder on view's own; search results keep
    /// none.
    pub(crate) fn keep_folder_sort(&mut self) {
        if self.search.shown().is_none()
            && let Some(key) = self.place.sort_key()
        {
            self.settings.keep_folder(&key);
        }
        self.settings_dirty = true;
    }

    /// Show in Groups is on and applies: the listing brings no groups of its own.
    fn shows_groups(&self) -> bool {
        self.settings.groups && !self.listed_groups
    }

    fn index_items(&mut self) {
        self.media.rows_moved();
        self.item_index =
            self.items.iter().enumerate().map(|(i, it)| (it.path.clone(), i)).collect();
    }

    pub(crate) fn index_of(&self, path: &Path) -> Option<usize> {
        self.item_index.get(path).copied()
    }

    /// The entries `--select` names, the first focused and scrolled into view. One the listing
    /// doesn't show (a hidden file) stays unselected.
    pub(crate) fn select_shown(&mut self, paths: &[PathBuf], ctx: &mut Ctx) {
        let shown: Vec<PathBuf> =
            paths.iter().filter(|p| self.index_of(p).is_some()).cloned().collect();
        if shown.is_empty() {
            return;
        }
        self.select_paths(&shown);
        self.sv.selection.focus = self.index_of(&shown[0]);
        self.sv.selection.anchor = self.sv.selection.focus;
        let lay = self.layout(ctx);
        let sl = self.view_layout(lay.view, ctx);
        shellview::follow(&mut self.sv, &sl);
        self.refresh_chrome(ctx);
    }

    /// The path of the entry the keyboard is on.
    fn focused_path(&self) -> Option<PathBuf> {
        let i = self.sv.selection.focus?;
        self.items.get(i).map(|it| it.path.clone())
    }

    /// The focused entry's path and whether the list placed the focus there, for
    /// [`Explorer::reselect`].
    fn kept_focus(&self) -> Option<(PathBuf, bool)> {
        Some((self.focused_path()?, self.sv.selection.placed))
    }

    /// [`Explorer::select_paths`] after a re-listing or sort, with the keyboard back on the
    /// entry at `focused`, selected or not, and placed by the list or not as before.
    fn reselect(&mut self, chosen: &[PathBuf], focused: Option<(PathBuf, bool)>) {
        self.select_paths(chosen);
        if let Some((i, placed)) =
            focused.and_then(|(p, placed)| Some((self.index_of(&p)?, placed)))
        {
            self.sv.selection.focus = Some(i);
            self.sv.selection.placed = placed;
        }
    }

    /// Select exactly `paths`, focusing the first; what a re-listing or sort keeps selected. Keyed
    /// by path, not shown name: two non-UTF-8 names can show as the same text.
    pub(crate) fn select_paths(&mut self, paths: &[PathBuf]) {
        self.sv.selection.clear();
        for p in paths {
            if let Some(i) = self.index_of(p) {
                self.sv.selection.set.insert(i);
            }
        }
        self.sv.selection.focus = self.sv.selection.set.iter().next().copied();
        self.sv.selection.anchor = self.sv.selection.focus;
    }
}

/// Explorer needs the icon cache to build itself, which arrives with the first event.
struct Lazy {
    start: Start,
    inner: Option<Explorer>,
    /// How the text grows as the program starts, for the window's opening size.
    units: TextUnits,
}

impl Explorer {
    /// While the file list holds the window's keyboard, the keyboard is on an entry (the first
    /// when none is focused, left unselected) and the focus rectangle shows on it once a key has
    /// come; the Folders tree shows its rectangle the same way. Whether any of them changed.
    fn sync_view_keyboard(&mut self) -> bool {
        let held = self.focus == Focus::View && self.keyboard;
        let before = (self.sv.selection.focus, self.sv.focus_ring, self.tree.focus_ring);
        if held {
            self.sv.selection.enter(self.sv.entries.len());
        }
        self.sv.focus_ring = held && self.focus_cue;
        self.tree.focus_ring = self.focus == Focus::Tree && self.keyboard && self.focus_cue;
        before != (self.sv.selection.focus, self.sv.focus_ring, self.tree.focus_ring)
    }

    /// An event on window `win`. After every event the preview window follows the selection, a
    /// paste whose turn came asks its clash, and a progress window held still on a box takes a
    /// tick once its job moved.
    pub(crate) fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        let touch = match &ev {
            Event::Key(k) => !repriseapp::keys::is_modifier(k.sym),
            Event::Pointer(PointerInput::Press { .. }) => true,
            _ => false,
        };
        if win == MAIN && touch {
            self.dragged.clear();
        }
        self.touches += u64::from(touch && matches!(win, MAIN | preview::PREVIEW));
        if let (MAIN, Event::Suspended(on), Some(w)) = (win, &ev, &mut self.watch) {
            w.hide(*on);
        }
        let blink = ev == Event::Blink;
        let typed = matches!(ev, Event::Key(_));
        let passing = matches!(ev, Event::Tick | Event::Pointer(PointerInput::Motion { .. }));
        let uncut = self.follow_clipboard();
        let mut reply = route(self, win, ev, ctx);
        reply.redraw |= uncut;
        if !self.sv.selection.set.is_empty() || !self.sv.selection.placed {
            self.departures.settle();
        }
        reply = reply.and(self.sync_preview(ctx));
        self.sync_tree_watch(ctx);
        if self.node_subject.is_some() && self.subject_node().is_none() {
            self.node_subject = None;
            if self.focus == Focus::Tree {
                self.close_menus();
                reply.redraw = true;
            }
        }
        reply.redraw |= self.sync_search_crumb();
        reply.redraw |= self.sync_address_rows(ctx);
        reply.redraw |= self.sync_view_keyboard();
        // The task pane draws its focus rectangle only while it holds the keyboard.
        if self.focus != Focus::Tasks {
            self.taskpane.focus = None;
        }
        // So does the command bar its keyboard command.
        if self.focus != Focus::Commands {
            reply.redraw |= self.cmdbar.focus.take().is_some();
        }
        // The pointer or the keyboard came to or left the navigation pane, or its fade ticked.
        // The Search field's text narrows the folder once it holds still. Ticks time them all: a
        // blink draws the caret alone and would show what they changed late.
        if win == MAIN && !blink {
            let (faded, fading) = self.nav_fade();
            reply.redraw |= faded && !passing;
            if faded {
                reply.changed.extend(self.layout(ctx).tree);
            }
            reply.tick |= fading || self.arrow_held();
            let (narrowed, typing) = self.follow_search_text(std::time::Instant::now(), ctx);
            reply = reply.and(narrowed);
            reply.tick |= typing;
        }
        if win == MAIN {
            let list =
                |ex: &Explorer| keys::list_rect(&ex.terms.list, ex.terms_layout(ctx)?.list, ctx);
            let was = list(self);
            if self.follow_terms(ctx) {
                reply.redraw |= !typed;
                reply.changed.extend(was.into_iter().chain(list(self)));
            }
        }
        let reply = reply.and(self.open_held(ctx));
        let mut reply = self.raise_waiting(reply, ctx);
        reply.tick_wins.extend(self.held_progress_moved());
        self.save_settings_due(std::time::Instant::now(), ctx);
        reply
    }
}

/// Reorders `v` so its `k`th element is the one at `order[k]`.
fn permute<T>(v: &mut Vec<T>, order: &[usize]) {
    let mut taken: Vec<Option<T>> = std::mem::take(v).into_iter().map(Some).collect();
    *v = (order.iter()).map(|&i| taken[i].take().expect("each index once")).collect();
}

fn route(ex: &mut Explorer, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
    ex.follow_forms(ctx);
    ex.follow_look(ctx);
    // A wheel turn's scrolls follow its Wheel with nothing between.
    let wheel = |p: &PointerInput| {
        matches!(
            p,
            PointerInput::Wheel { .. }
                | PointerInput::Scroll { .. }
                | PointerInput::ScrollAcross { .. }
        )
    };
    match &ev {
        Event::Pointer(p) if wheel(p) => {}
        Event::Pointer(_) => {
            ex.wheel_eats = (false, false);
            ex.wheel_size = Default::default();
        }
        _ => ex.wheel_eats = (false, false),
    }
    match ev {
        Event::Key(_) => {
            ex.keyed = true;
            ex.focus_cue = true;
        }
        Event::Pointer(PointerInput::Press { .. }) => ex.keyed = false,
        _ => {}
    }
    ex.focus_cue |= win == MAIN && repriseapp::focus_cues();
    if ex.printing.owns(win) {
        return ex.print_event(win, ev, ctx);
    }
    if is_dialog(win) {
        // An event for a box that closed, such as a held Enter's repeat, is not the next box's.
        if win != ex.dialog_win() {
            return Reply::none();
        }
        return ex.dialog_event(ev, ctx);
    }
    if win == PROGRAM_BROWSE {
        return ex.program_browse_event(ev, ctx);
    }
    if win == props_picture::PICTURE_BROWSE {
        return ex.picture_browse_event(ev, ctx);
    }
    if ex.browse_errors.owns(win) {
        return ex.browse_error_event(win, ev);
    }
    if win == PROPS {
        return ex.props_event(ev, ctx);
    }
    if win == bin_props::BIN_PROPS {
        return ex.bin_props_event(ev, ctx);
    }
    if win == folder_opts::FOLDER_OPTS {
        return ex.folder_opts_event(ev, ctx);
    }
    if win == preview::PREVIEW {
        return ex.preview_event(ev, ctx);
    }
    if copydlg::WINDOWS.contains(&win) {
        return ex.progress_event(win, ev, ctx);
    }
    // A repeat would open what the first press gave the keyboard to, or delete the file that is
    // selected once the first one's is gone.
    let repeats = (ex.held_key.repeated(&ev))
        .is_some_and(|k| k.is_enter() || k.is_delete() && ex.text_field().is_none());
    let reply = match ev {
        Event::Key(_) if repeats => Reply::none(),
        Event::Key(k) => ex.key(k, ctx),
        Event::KeyUp(k) => {
            // A release whose press never arrived is a key the compositor grabbed
            // (Alt+space opens its window menu): this Alt means nothing here.
            if k.sym != keysym::ALT_L && k.sym != keysym::ALT_R {
                ex.alt_arm.interrupt();
                let pick = keysym::is_shift(k.sym).then(|| ex.text_field_mut()?.settle_pick());
                return Reply { copy_primary: pick.flatten(), ..Reply::none() };
            }
            // Only a bare Alt press and release with the window's own keyboard activates
            // the bar; a popup or modal child owns the keys while up.
            if ex.alt_arm.release_alt()
                && ex.popup.is_none()
                && ex.dialog().is_none()
                && ex.props.is_none()
                && ex.bin_props.is_none()
            {
                // As F10 does ([`Explorer::key_inner`]).
                if ex.renaming() {
                    return ex.commit_rename(ctx);
                }
                let lay = ex.bar_layout(ctx);
                ex.bar.key(Key::Activate, &lay, &ctx.text, &ctx.theme);
                return Reply::redraw();
            }
            Reply::none()
        }
        Event::Pointer(p) => {
            let r = ex.pointer(p, ctx);
            repriseapp::cmdbar::settle_menus(&mut ex.bar, &p, r)
        }
        Event::PastedFiles(clip, read) => ex.pasted_read(clip, read, ctx),
        Event::PastedImage(bytes) => ex.pasted_image(bytes, ctx),
        Event::Pasted(text) | Event::PastedPrimary(text) => ex.paste_text(&text),
        Event::Wake => {
            let printed = ex.printing.wake();
            let woke = ex.wake(ctx);
            Reply { redraw_all: woke.redraw_all || printed, ..woke }
        }
        Event::Handoff(handoff) => ex.launch(handoff, ctx),
        Event::StartFailed { title, text } => ex.message_box(&title, text, ctx),
        Event::Blink => {
            // The carets of the Address and Search fields and of a rename box are the only
            // things in the window that blink.
            let field = matches!(ex.focus, Focus::Address | Focus::Search);
            Reply { redraw: ex.keyboard && (field || ex.renaming()), ..Reply::none() }
        }
        Event::Tick => {
            let now = std::time::Instant::now();
            let field = ex.address_tick(ctx);
            let tip = ex.tip_tick(now, ctx);
            let (closed, waits) = ex.drop_left_tick(now);
            let rested = ex.rest_tick(now, ctx).and(ex.edge_tick(now, ctx));
            let banded = ex.marquee_tick(ctx).unwrap_or_else(Reply::none);
            Reply {
                redraw: field.redraw || tip.redraw || closed,
                tick: field.tick || tip.tick || waits,
                ..tip
            }
            .and(rested)
            .and(banded)
            .and(ex.bars_tick(now, ctx))
        }
        Event::Focus(false) => {
            ex.keyboard = false;
            ex.alt_arm.interrupt();
            let lit = ex.bar.is_active();
            ex.bar.close();
            let closed = ex.close_drop_menu();
            let completed = ex.address.combo.close_completion();
            let tipped = ex.hide_tip();
            ex.flush_settings(ctx);
            Reply {
                redraw: lit
                    || closed
                    || completed
                    || tipped
                    || matches!(
                        ex.focus,
                        Focus::Address
                            | Focus::Search
                            | Focus::Commands
                            | Focus::View
                            | Focus::Tree
                    ),
                ..Reply::none()
            }
        }
        Event::Focus(true) => {
            ex.keyboard = true;
            ex.keyboard_entered(ctx).and(Reply::redraw())
        }
        // A maximized window's size is the screen's: a hand size still pending is saved.
        Event::Resized if ctx.maximized => {
            ex.leave_folded_pane(ctx);
            ex.read_media(ex.sv.selection.single(), ctx);
            Reply::redraw()
        }
        // Only a size the user gives is kept: the opening configure leaves the file alone.
        Event::Resized => {
            ex.leave_folded_pane(ctx);
            ex.read_media(ex.sv.selection.single(), ctx);
            ex.window_px = (!ctx.at_pick).then_some(ctx.size);
            ex.settings_dirty |= ex.window_px.is_some();
            Reply::redraw()
        }
        Event::CloseRequest => ex.close(ctx),
        Event::DragEnter { x, y, offered, own, .. } => ex.drag_enter(x, y, offered, own, ctx),
        Event::DragFiles { paths } => ex.drag_files(paths, ctx),
        Event::DragMotion { x, y, .. } => ex.drag_over(x, y, ctx),
        Event::DragLeave { landed } => ex.drag_gone(landed, ctx),
        Event::DragLanded { x, y, drop } => ex.drag_landed(x, y, drop, ctx),
        Event::DragDrop { x, y, data, action, source, drop } => {
            ex.drag_drop((x, y), data, action, source, drop, ctx)
        }
        Event::DropCancelled => ex.drop_cancelled(),
        Event::DragEnd { .. } => ex.drag_ended(),
        _ => Reply::redraw(),
    };
    ex.settle_drop(reply)
}

impl Explorer {
    /// Opens the box or runs the job of a start with no folder window.
    fn open_alone(&mut self, alone: Option<&Alone>, ctx: &mut Ctx) -> Reply {
        match alone {
            Some(Alone::Properties(paths)) => self.open_paths_properties(paths, ctx),
            Some(Alone::OpenWith(path)) => self.choose_program_for(path, None, ctx),
            Some(Alone::NewShortcut(dir)) => self.new_shortcut_in(dir.clone(), ctx),
            Some(Alone::BinProperties) => self.open_bin_props(ctx),
            Some(Alone::FolderOptions) => self.open_folder_opts(ctx),
            Some(Alone::Put { op, target, sources }) => self.put_paths(*op, sources, target, ctx),
            Some(Alone::AddToZip { zip, sources }) => {
                self.put_in_zip(sources, (zip, Path::new("")), None, ctx)
            }
            Some(Alone::Delete { paths, erase }) => {
                self.confirm_delete_paths(paths.clone(), *erase, ctx)
            }
            Some(Alone::EmptyBin) => self.confirm_empty_bin(ctx),
            Some(Alone::Rotate { paths, cw }) => self.rotate_paths(paths.clone(), *cw, ctx),
            Some(Alone::Play { paths, enqueue }) => self.play_paths(paths.clone(), *enqueue, ctx),
            Some(Alone::Zip(paths)) => self.zip_paths(paths.clone(), ctx),
            Some(Alone::Print(paths)) => {
                // The shell sends files only; a stat here would block on a stalled mount.
                let pictures = paths.iter().all(|p| repriseapp::decode::is_image(p));
                self.print_paths(paths.clone(), pictures, ctx)
            }
            Some(Alone::Extract(at, paths)) => self.extract_alone(*at, paths.clone(), ctx),
            Some(Alone::Undo { entry, redo }) => self.start_reverse(*entry, *redo, ctx),
            Some(Alone::ZipPassword(rekey, zip)) => self.zip_password_on(zip.clone(), *rekey, ctx),
            Some(Alone::RunAppImage(path)) => {
                let conf = repriseconf::current();
                let how = Confirm::on_open(conf.confirm_scripts);
                self.open_file(path, true, conf.script_open, how, Follow::Here, ctx)
            }
            Some(Alone::AddAppImage(path)) => self.add_appimage(path.clone(), ctx),
            None => Reply::none(),
        }
    }
}

impl App for Lazy {
    fn title(&self) -> String {
        match &self.inner {
            Some(ex) => ex.view_name(),
            None if self.start.search.is_some() => search::opened_caption(self.start.place.title()),
            None => self.start.place.title(),
        }
    }

    fn app_id(&self) -> String {
        reprisefs::apps::EXPLORER_APP_ID.to_string()
    }

    fn initial_size(&self, _ctx: &Ctx) -> (i32, i32) {
        match &self.inner {
            Some(ex) => ex.settings.window_at(ex.forms.text),
            None => Settings::load().window_at(self.units),
        }
    }

    fn children(&self, ctx: &Ctx) -> Vec<Child> {
        match &self.inner {
            Some(ex) => ex.printing.children(ctx).into_iter().chain(ex.children()).collect(),
            None => Vec::new(),
        }
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        // A start with no folder window has no window to bring the first event.
        if self.start.alone.is_some() {
            waker.wake();
        }
        shown::wake_with(&waker);
        repriseapp::Start::Continue
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        let start = &self.start;
        let mut opened = Reply::none();
        let ex = match &mut self.inner {
            Some(ex) => ex,
            None => {
                let ex = self.inner.insert(Explorer::open(
                    start.clone(),
                    |d| d.is_dir(),
                    |place, ctx| Explorer::new(place, start.alone.is_some(), ctx),
                    ctx,
                ));
                opened = ex.open_alone(start.alone.as_ref(), ctx);
                ex
            }
        };
        let says_all = win == MAIN && matches!(ev, Event::KeyUp(_));
        let mut reply = opened.and(ex.event(win, ev, ctx));
        if ex.closing || reply.quit {
            shown::gone();
        } else {
            shown::moved(ex.heading());
            if let Some(handoff) = shown::asked() {
                reply.activate = Some((MAIN, handoff));
            }
        }
        ex.hold_logout();
        if start.alone.is_some() && !ex.closing && ex.sheet_closed() {
            return reply.and(ex.close(ctx));
        }
        let reply = reply.and(ex.closed_out(ctx));
        Reply {
            // What a key let go changes, the answers above say.
            unchanged: says_all && !reply.draws(),
            ..reply
        }
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        let Some(ex) = &mut self.inner else {
            c.fill_rect(c.bounds(), ctx.theme.colors.button_face);
            return;
        };
        ex.follow_forms(ctx);
        ex.follow_look(ctx);
        if ex.printing.owns(win) {
            ex.printing.draw(win, c, ctx);
            return;
        }
        if is_dialog(win) {
            ex.tall_box(ctx);
            ex.fit_chooser(ctx);
            ex.show_caps_lock(repriseapp::caps_lock());
            ex.draw_dialog(c, ctx);
            return;
        }
        if ex.browse_errors.owns(win) {
            ex.browse_errors.draw(c, &ex.forms, &ex.dialog_text);
            return;
        }
        if let Some(sheet) = ex.sheet_of(win) {
            oneshot::draw_sheet(c, sheet, ctx);
            return;
        }
        if win == preview::PREVIEW {
            ex.draw_preview(c, ctx);
            return;
        }
        if copydlg::WINDOWS.contains(&win) {
            ex.draw_progress(win, c);
            return;
        }
        ex.main_size = ctx.size;
        ex.status.grip = !ctx.maximized;
        ex.tree.inactive = ex.focus != Focus::Tree || !ex.keyboard;
        ex.sv.inactive = ex.focus != Focus::View || !ex.keyboard;
        // Thumbnails and columns follow the view's scroll and size. A new size draws a whole
        // frame, a scroll may draw what came into view alone.
        let at = (ex.sv.top, ex.sv.left);
        if !c.clipped() || ex.asked_at.is_some_and(|was| was != at) {
            ex.asked_at = Some(at);
            ex.request_thumbs(ctx);
            ex.read_song_cells(ctx);
        }
        window::draw(ex, c, ctx);
    }
}

impl repriseapp::Extended for Lazy {
    fn starts_by_reprise(&self) -> bool {
        true
    }

    fn fonts_landed(&mut self, ctx: &mut Ctx) {
        if let Some(ex) = self.inner.as_mut() {
            ex.fonts_landed(ctx);
        }
    }

    /// The folder window's tabs, or its place when it has one tab; a file job or sheet started
    /// alone has none.
    fn reopen(&self, win: WinId) -> Option<String> {
        if win != MAIN || self.start.alone.is_some() {
            return None;
        }
        match (&self.inner, &self.start.tabs) {
            (Some(ex), _) => ex.restored().arg(),
            (None, Some(tabs)) => tabs.arg(),
            (None, None) => tabs::Restored {
                list: vec![(
                    self.start.place.clone(),
                    commands::mode_from_name(&Settings::load().mode),
                )],
                open: 0,
            }
            .arg(),
        }
    }

    fn hidden(&self) -> bool {
        self.start.alone.is_some() || self.inner.as_ref().is_some_and(|ex| ex.closing)
    }

    fn parent(&self, win: WinId) -> Option<WinId> {
        match &self.inner {
            Some(ex) if ex.printing.owns(win) => ex.printing.parent(win),
            Some(ex) => Some(ex.parent_of(win)),
            None => Some(MAIN),
        }
    }

    fn takes_password(&self, win: WinId) -> bool {
        self.inner.as_ref().is_some_and(|ex| ex.takes_password(win))
    }

    fn unasked(&self, win: WinId) -> bool {
        self.inner.as_ref().is_some_and(|ex| ex.by_itself(win))
    }

    fn holds_back(&mut self, win: WinId, ev: &Event) -> bool {
        let now = std::time::Instant::now();
        self.inner.as_mut().is_some_and(|ex| ex.box_holds_back(win, ev, now))
    }

    fn caption(&self, win: WinId) -> repriseapp::Caption {
        self.inner.as_ref().map_or(repriseapp::Caption::Window, |ex| ex.caption(win))
    }

    /// The shell layout's nav row names the place, so its caption shows neither the icon nor
    /// the title.
    fn bare_caption(&self, win: WinId, theme: &reprisekit::theme::Theme) -> bool {
        win == MAIN && window::is_shell(theme)
    }

    fn min_size(&self, win: WinId, _ctx: &Ctx) -> Option<(i32, i32)> {
        self.inner.as_ref().and_then(|ex| ex.min_size(win))
    }

    /// The main window shows the icon of the place it shows, as the address bar does.
    fn window_icon(&self, win: WinId) -> Option<&'static str> {
        if win == MAIN {
            return Some(match &self.inner {
                Some(ex) => ex.place_icon,
                None => self.start.place.icon_name(),
            });
        }
        let b = self.inner.as_ref()?.bin_props.as_ref()?;
        (win == bin_props::BIN_PROPS).then(|| b.icon())
    }

    fn popup(&mut self, win: WinId, ctx: &Ctx) -> Option<Box<dyn Hosted + '_>> {
        if win != MAIN {
            return repriseapp::reader_popup(self, win, ctx);
        }
        let ex = self.inner.as_mut()?;
        if ex.bar.open.is_some() {
            return Some(Box::new(&mut ex.bar));
        }
        if ex.popup.is_some() {
            return Some(Box::new(&mut ex.popup));
        }
        if ex.terms.list.is_open()
            && let Some(field) = ex.search_rect(ctx)
        {
            return Some(Box::new(reprisekit::controls::droplist::Popped {
                owner: &mut ex.terms,
                field,
                cm: ctx.theme.controls(),
                px: ctx.theme.fonts.size_px,
            }));
        }
        if !ex.address.combo.completing() {
            ex.address.combo.open?;
        }
        let (px, cm) = (ctx.theme.fonts.size_px, ctx.theme.controls());
        let field = ex.address_layout(ctx)?.field;
        if ex.address.combo.completing() {
            return Some(Box::new(pathcomplete::Popped {
                owner: ex.address.combo.complete.as_deref_mut()?,
                field,
                cm,
                px,
            }));
        }
        Some(Box::new(combo::Popped { combo: &mut ex.address.combo, field, cm, px }))
    }

    fn drop_form(&mut self, win: WinId) -> Option<DropForm<'_>> {
        let form = match win {
            PROPS => self.inner.as_mut()?.props.as_mut()?.sheet.open_mut(),
            bin_props::BIN_PROPS => self.inner.as_mut()?.bin_props.as_mut()?.sheet.sheet.open_mut(),
            w if is_dialog(w) => match self.inner.as_mut()?.dialogs.up_mut()? {
                Dialog::NewShortcut(w) if w.browse.is_none() => &mut w.wizard.wizard.form,
                Dialog::Confirm(c) => &mut *c.form.as_mut()?.1,
                Dialog::SortPhotos(b) => &mut b.form,
                Dialog::ChooseDetails(p) => &mut p.form,
                Dialog::Organize(o) => &mut o.form,
                Dialog::Unlock(u, _) => &mut u.form,
                Dialog::Connect(b) => &mut b.form,
                Dialog::Login(b) => &mut b.form,
                Dialog::ChangeIcon { form, .. }
                | Dialog::Advanced { form, .. }
                | Dialog::About(form, _) => form,
                _ => return None,
            },
            _ => return self.inner.as_mut()?.printing.drop_form(win),
        };
        Some(DropForm { form, px: None })
    }

    fn reader(&mut self, win: WinId, act: repriseapp::Reader, ctx: &Ctx) -> bool {
        match (win, &mut self.inner) {
            (MAIN, Some(ex)) => window::reader(ex, act, ctx),
            (w, Some(ex)) if is_dialog(w) => {
                let done = ex.tall_box_reader(act, ctx) || ex.chooser_reader(act, ctx);
                done || repriseapp::reader_forms(self, win, act, ctx)
            }
            _ => repriseapp::reader_forms(self, win, act, ctx),
        }
    }

    fn hold_opens_menu(&mut self, win: WinId, at: (i32, i32), ctx: &Ctx) -> bool {
        win == MAIN && self.inner.as_ref().is_some_and(|ex| ex.hold_opens_menu(at, ctx))
    }

    fn cancel_pointer(&mut self, win: WinId) {
        match (win, &mut self.inner) {
            (MAIN, Some(ex)) => ex.cancel_pointer(),
            _ => repriseapp::reader_cancel_pointer(self, win),
        }
    }

    fn drop_file_dialog(&mut self, win: WinId) -> Option<FileDrop<'_>> {
        let ex = self.inner.as_mut()?;
        let b = match win {
            PROGRAM_BROWSE => crate::newshortcut::picker_of_mut(ex.dialogs.up_mut()?)?,
            props_picture::PICTURE_BROWSE => ex.picture_browse_mut()?,
            _ => return None,
        };
        Some(FileDrop { dlg: &mut b.dlg, host: &mut b.host })
    }

    fn follow_scale(&mut self, win: WinId, scale: i32, ctx: &mut Ctx) {
        match (win, &mut self.inner) {
            (MAIN, Some(ex)) => ex.follow_scale(scale, ctx),
            (PROPS, Some(ex)) => ex.follow_sheet_icons(ctx),
            _ => {}
        }
    }

    fn drag_image(&mut self, win: WinId, scale: i32, ctx: &mut Ctx) -> Option<Canvas> {
        let ex = self.inner.as_mut().filter(|_| win == MAIN)?;
        ex.drag_image(ctx, scale).map(|(image, _)| image)
    }

    fn access(&mut self, win: WinId, tree: &mut reprisekit::access::Tree, ctx: &Ctx) {
        let Some(ex) = &mut self.inner else {
            return;
        };
        ex.follow_forms(ctx);
        match win {
            w if ex.printing.owns(w) => ex.printing.access(w, tree, ctx),
            w if is_dialog(w) => {
                ex.tall_box(ctx);
                ex.fit_chooser(ctx);
                ex.access_dialog(tree, ctx)
            }
            _ if copydlg::WINDOWS.contains(&win) => ex.access_progress(win, tree),
            w if ex.browse_errors.owns(w) => {
                ex.browse_errors.access(tree, &ex.dialog_text, &ex.forms)
            }
            preview::PREVIEW => ex.access_preview(tree, ctx),
            _ => match ex.sheet_of(win) {
                Some(sheet) => {
                    oneshot::access_sheet(sheet, tree, &ctx.text, ex.forms.fonts.size_px);
                }
                None => window::access(ex, tree, ctx),
            },
        }
    }
}

/// A folder itself, or the folder a symlink to one points at; None for anything else.
#[cfg(test)]
#[path = "main_tests.rs"]
mod tests;
